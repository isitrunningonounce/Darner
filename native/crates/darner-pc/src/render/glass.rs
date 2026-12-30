//! The glass of one model of a beer bottle gets the numbers its material lacks.
//!
//! A material says what glass takes from the light that goes through it and how thick it is, and the engine works out from both what comes through:
//! `exp(-taken * thickness)`. The title has a bottle in two models. One has these numbers. The other has nought for both: its glass is as brown, but the
//! light from behind it comes through as it is, and the bottle looks grey. A draw of that material gets a copy with what the first one says of the light.
//! It is known by a sum of all its bytes, so no other material is taken for it. Off by default (`DARNER_GLASS_COLOR`, F1): then none is read.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList7;

use super::desc::Stage;
use super::engine::Pipe;
use super::plan::Plan;
use super::recorder::{Kind, Recorder};
use super::records::Says;

static ON: AtomicBool = AtomicBool::new(false);

/// The player wants these bottles brown, or as the title has them. Counts from the next draw on.
pub(crate) fn ask(on: bool) {
    ON.store(on, Relaxed);
}

#[inline]
pub(super) fn on() -> bool {
    ON.load(Relaxed)
}

/// The pixel programs of glass that is drawn among what is solid. All four have the same material, and work out the light through it alike.
const PROGRAMS: [u64; 4] = [0xa781_0462_95be_83b0, 0x15af_7ff0_4863_3380, 0x2cc6_2cb6_a171_9300, 0xc6e6_d280_e4df_fde1];
/// The table and entry of the material, and its size.
const MATERIAL: (u8, u32) = (2, 0);
const BYTES: usize = 336;

/// BLAKE3 of the material of the bottle that looks grey, as the title has it; for tests, of one of their own.
const LACKING: &[&str] = &[
    "2341a10ecddc6e3f0404cb2ddd36f3b3be219b0840efe38eab8cec4ba4b4bf2a",
    #[cfg(test)]
    "d057d9e09858cd0fb53a98092a09566b86c12c22b0159412d4191501e8cc24d2",
];
/// The words of a material that say what it takes from red, green and blue (twice: the second is for what its own colour lacks), and how thick it is
/// (by itself, and by its texture).
pub(super) const NOUGHT: [usize; 8] = [44, 45, 46, 48, 49, 50, 52, 55];
/// What such a material gets: what it takes and how thick it is, the most that a slant makes of that and how much the slant counts, all as in the other
/// model. How much its own colour counts (word 51) is ours, for whatever else may have this material: red, green and blue each come through whole where that
/// colour has a quarter or more of it (137 of 255 as pictures count), and less the less it has. So white and light grey stay clear; a light yellow with
/// little blue, such as (240, 240, 128), loses blue.
const GIVEN: [(usize, f32); 7] = [(48, 500.0), (49, 1000.0), (50, 800.0), (51, 4.0), (52, 0.005), (56, 0.1), (57, 2.5)];

/// Gives a material the numbers it lacks. `false`: it is not that of the bottle, and stays.
pub(super) fn made_whole(material: &mut [u8; BYTES]) -> bool {
    let word = |i: usize| 4 * i..4 * i + 4;
    if !NOUGHT.iter().all(|&i| material[word(i)] == [0; 4]) || !LACKING.contains(&blake3::hash(material).to_hex().as_str()) {
        return false;
    }
    GIVEN.iter().for_each(|&(i, v)| material[word(i)].copy_from_slice(&v.to_le_bytes()));
    true
}

impl Recorder {
    /// A draw has all its programs want. If it is of the bottle that looks grey, its pixel program gets the material with the numbers that one lacks.
    /// The title's own are only read.
    ///
    /// # Safety
    /// As [`Recorder::draw`], in its midst: `plan` is that of its pipeline, whose arguments are set in `list`.
    pub(super) unsafe fn whole_glass(&mut self, list: &ID3D12GraphicsCommandList7, plan: &Plan) {
        if !self.hashes()[2].is_some_and(|hash| PROGRAMS.contains(&hash)) {
            return;
        }
        let pixel = plan.stages.iter().filter(|s| s.stage == Stage::Pixel);
        let Some(at) = pixel.flat_map(|s| &s.cbvs).find(|c| (c.slot, c.entry) == MATERIAL) else { return };
        // SAFETY: the caller's.
        let Some(Says::Constant { address, size }) = (unsafe { self.says(Pipe::Graphics, MATERIAL.0, MATERIAL.1) }) else { return };
        if size as usize != BYTES {
            return;
        }
        let r = self.shared();
        let address = r.space.title_address(address);
        // (Looked at once a list, like the copies of constants: it may lie in the card's memory, where that takes the processor long. What a list reads
        // is not written again before it has run.)
        let own = match self.glass.get(&address) {
            Some(&own) => own,
            None => {
                let mut material = [0; BYTES];
                // SAFETY: the caller's: constants the draw is about to read; `material` is as long.
                let read = unsafe { r.space.read(address, material.as_mut_ptr(), BYTES as u64) };
                let own = (read && made_whole(&mut material)).then(|| {
                    let (place, to) = self.room(BYTES as u64, 256);
                    // SAFETY: room of this size, for us alone.
                    unsafe { to.cast::<[u8; BYTES]>().write(material) };
                    r.views.tables.va + place
                });
                self.glass.insert(address, own);
                own
            }
        };
        if let Some(own) = own {
            self.set(list, 0, at.param, Kind::Constants, own);
        }
    }
}
