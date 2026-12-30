//! The tune out of the loudspeakers, over and over, and what of it is heard just now.
use crate::scene::BANDS;
use crate::tune;
use std::ptr::null_mut;
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::{MMTIME, TIME_SAMPLES};

pub struct Sound {
    out: HWAVEOUT,
    head: Box<WAVEHDR>,
    tune: Vec<i16>,
    on: bool,
}

impl Sound {
    /// `None`: this PC has nothing to play it with.
    pub fn start(on: bool) -> Option<Sound> {
        let bytes = 4;
        let form = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: tune::RATE as u32, nAvgBytesPerSec: tune::RATE as u32 * bytes, nBlockAlign: bytes as u16, wBitsPerSample: 16, cbSize: 0 };
        let mut out = null_mut();
        // SAFETY: the buffer and its header stay where they are until `drop` has taken them back.
        unsafe {
            if waveOutOpen(&mut out, WAVE_MAPPER, &form, 0, 0, CALLBACK_NULL) != 0 {
                return None;
            }
            let tune = tune::make();
            let mut head = Box::new(WAVEHDR { lpData: tune.as_ptr() as *mut u8, dwBufferLength: tune.len() as u32 * 2, dwFlags: 0, dwLoops: u32::MAX, ..Default::default() });
            let long = size_of::<WAVEHDR>() as u32;
            waveOutPrepareHeader(out, &mut *head, long);
            head.dwFlags |= WHDR_BEGINLOOP | WHDR_ENDLOOP;
            if !on {
                waveOutPause(out);
            }
            waveOutWrite(out, &mut *head, long);
            Some(Sound { out, head, tune, on })
        }
    }

    /// On, or off. (Held still, not turned down: Windows would remember a loudness for the program.)
    pub fn turn(&mut self) {
        self.on = !self.on;
        // SAFETY: open until `drop`.
        unsafe { if self.on { waveOutRestart(self.out) } else { waveOutPause(self.out) } };
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn bands(&self) -> [f32; BANDS] {
        if !self.on {
            return [0.0; BANDS];
        }
        let mut at = MMTIME { wType: TIME_SAMPLES, ..Default::default() };
        // SAFETY: as above; asked for frames, and the answer says what it is in.
        let frame = unsafe {
            waveOutGetPosition(self.out, &mut at, size_of::<MMTIME>() as u32);
            if at.wType != TIME_SAMPLES {
                return [0.0; BANDS];
            }
            at.u.sample
        };
        tune::bands(&self.tune, frame as usize % tune::FRAMES)
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        // SAFETY: ours; after the reset Windows reads the buffer no more.
        unsafe {
            waveOutReset(self.out);
            waveOutUnprepareHeader(self.out, &mut *self.head, size_of::<WAVEHDR>() as u32);
            waveOutClose(self.out);
        }
    }
}
