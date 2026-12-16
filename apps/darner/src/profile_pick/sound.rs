//! Original glass tones and a slowly moving ambient chord, mixed locally.
use std::{f32::consts::TAU, sync::mpsc, time::Duration};
use windows_sys::Win32::Media::Audio::*;

pub(super) enum Cue {
    Move,
    Select,
    XboxMove,
    XboxSelect,
}
const RATE: usize = 24000;
/// Samples in each buffer handed to the device (20 ms), and buffers queued: 160 ms in all,
/// enough to ride out a late wake-up (Windows' timer steps are about 15 ms; three 15 ms
/// buffers ran dry and the sound broke up), short enough for the cues to feel at once.
const CHUNK: usize = RATE / 50;
const BUFFERS: usize = 8;
#[derive(Default)]
pub(super) struct Mix {
    frame: usize,
    notes: Vec<(f32, f32, f32)>,
    selected: bool,
}
impl Mix {
    pub fn cue(&mut self, cue: Cue) {
        self.selected = matches!(cue, Cue::Select | Cue::XboxSelect);
        if self.notes.len() > 20 {
            self.notes.drain(..4);
        }
        if matches!(cue, Cue::XboxMove) {
            self.notes.extend([(0., 329.63, 0.10), (-0.015, 659.25, 0.065)]);
        } else if matches!(cue, Cue::XboxSelect) {
            self.notes.extend([(0., 164.81, 0.10), (-0.04, 246.94, 0.075),
                (-0.09, 329.63, 0.085), (-0.17, 493.88, 0.06)]);
        } else if self.selected {
            self.notes.extend([
                (0., 440., 0.10),
                (-0.065, 659.25, 0.09),
                (-0.14, 880., 0.075),
                (-0.23, 1108.73, 0.04),
            ]);
        } else {
            self.notes
                .extend([(0., 880., 0.082), (-0.018, 1318.51, 0.045)]);
        }
    }
    pub fn sample(&mut self) -> i16 {
        // The chord's time in f64: in f32 the phase grew coarse after a few minutes.
        let t = self.frame as f64 / RATE as f64;
        self.frame += 1;
        let phase = std::f64::consts::TAU * t;
        let swell = (phase * 0.072).sin();
        let mut v = ((0.024 * (phase * 110.).sin()
            + 0.017 * (phase * 164.81 + 0.75 * swell).sin()
            + 0.012 * (phase * 220.13).sin()
            + 0.009 * (phase * 277.18).sin() * (0.5 + swell * 0.5))
            * (t * 1.5).min(1.)) as f32
            * if self.selected { 0.55 } else { 1. };
        for (age, hz, gain) in &mut self.notes {
            if *age >= 0. {
                let p = *age * TAU * *hz;
                let decay = if self.selected { 4.5 } else { 15. };
                v += *gain
                    * (*age * 220.).min(1.)
                    * (-decay * *age).exp()
                    * (p.sin() + 0.18 * (p * 2.006).sin());
            }
            *age += 1. / RATE as f32;
        }
        self.notes.retain(|n| n.0 < 1.65);
        (v * 32767.) as i16
    }
}
pub(super) fn start() -> Option<mpsc::Sender<Cue>> {
    if std::env::var("DARNER_PROFILE_AUDIO").as_deref() == Ok("0") {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("profile audio".into())
        .spawn(move || play(rx))
        .ok()?;
    Some(tx)
}
fn play(rx: mpsc::Receiver<Cue>) {
    let format = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut device = std::ptr::null_mut();
    let size = size_of::<WAVEHDR>() as u32;
    let mut mix = Mix::default();
    let mut volume = 1.0f32;
    let mut stopping = false;
    // SAFETY: one thread owns the device. Each buffer and header stays at a
    // stable address until the driver returns it and it is unprepared.
    unsafe {
        if waveOutOpen(&mut device, u32::MAX, &format, 0, 0, 0) != 0 {
            return;
        }
        let mut queue = std::collections::VecDeque::new();
        let mut slots: Vec<_> = (0..BUFFERS)
            .map(|_| Box::new((WAVEHDR::default(), [0i16; CHUNK])))
            .collect();
        for slot in &mut slots {
            let header = std::ptr::addr_of_mut!(slot.0);
            (*header).lpData = slot.1.as_mut_ptr().cast();
            (*header).dwBufferLength = (CHUNK * 2) as u32;
            if waveOutPrepareHeader(device, header, size) == 0 {
                queue.push_back((header, false));
            }
        }
        while let Some((header, busy)) = queue.pop_front() {
            if busy
                && std::ptr::read_volatile(std::ptr::addr_of!((*header).dwFlags)) & WHDR_DONE == 0
            {
                queue.push_front((header, true));
                std::thread::sleep(Duration::from_millis(3));
                continue;
            }
            if volume == 0. {
                break;
            }
            loop {
                match rx.try_recv() {
                    Ok(cue) => mix.cue(cue),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        stopping = true;
                        break;
                    }
                }
            }
            for sample in std::slice::from_raw_parts_mut((*header).lpData.cast::<i16>(), CHUNK) {
                if stopping {
                    volume = (volume - 1. / 3600.).max(0.);
                }
                *sample = (mix.sample() as f32 * volume) as i16;
            }
            if waveOutWrite(device, header, size) != 0 {
                break;
            }
            queue.push_back((header, true));
        }
        while queue.iter().any(|&(h, b)| {
            b && std::ptr::read_volatile(std::ptr::addr_of!((*h).dwFlags)) & WHDR_DONE == 0
        }) {
            std::thread::sleep(Duration::from_millis(4));
        }
        waveOutReset(device);
        for slot in &mut slots {
            waveOutUnprepareHeader(device, &mut slot.0, size);
        }
        waveOutClose(device);
    }
}
