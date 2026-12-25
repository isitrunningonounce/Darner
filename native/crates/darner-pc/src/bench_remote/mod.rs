//! What the bench kit (`tools/bench-kit`) drives a run nobody plays with: Classic's remote block ([`remote`]), its flight along the city route
//! ([`route`]) and a row for every frame ([`record`]). Only in a program built with the feature `bench-remote`, and there only while the kit asks
//! for it (`DARNER_REMOTE`, `DARNER_BENCH_CSV`); nobody else has any of this.
mod record;
mod remote;
mod route;

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use darner_input::pad::PadState;
use remote::{Block, Mapping, PADS, Slot};

/// As often as Classic asks the pads.
const POLL: Duration = Duration::from_millis(8);

static KIT: OnceLock<Block> = OnceLock::new();
/// The pads as the kit had them at the last poll.
static SLOTS: Mutex<[Slot; PADS]> = Mutex::new([Slot::Real; PADS]);

/// The program is at `base` with so many bytes, and nothing of it runs yet.
pub(crate) fn begins(base: usize, size: usize) {
    record::begins();
    let Some(name) = std::env::var_os("DARNER_REMOTE").filter(|name| !name.is_empty()) else { return };
    let mapping = match Mapping::open(&name) {
        Ok(mapping) => mapping,
        Err(error) => return tracing::warn!("bench: DARNER_REMOTE counts for nothing, the block could not be made (error {error})"),
    };
    // SAFETY: a page-aligned view of `SIZE` bytes, which the block keeps for the rest of the program.
    let mut block = unsafe { Block::new(mapping.base(), remote::WINDOW) }.with_route(route::wanted());
    block.mapping = Some(mapping);
    let patches = std::env::var_os("DARNER_REMOTE_PATCH").is_some_and(|on| on == "1");
    block.allow_patches(patches);
    block.set_image(Some((base as u64, (base + size) as u64)));
    block.announce();
    tracing::info!("bench: the remote block {} is open, patches {patches}, the route {}", name.display(), route::wanted());
    if KIT.set(block).is_err() {
        return;
    }
    darner_input::pads::from_outside(over);
    let polls = || {
        while let Some(block) = KIT.get() {
            let slots = block.poll();
            *SLOTS.lock().unwrap_or_else(PoisonError::into_inner) = slots;
            std::thread::sleep(POLL);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("bench-polls".into()).spawn(polls) {
        tracing::warn!("bench: the kit's pads are not read: {e}");
    }
}

/// The kit's pads over what the PC has.
fn over(pads: &mut [Option<PadState>; PADS]) {
    laid_over(pads, *SLOTS.lock().unwrap_or_else(PoisonError::into_inner));
}

fn laid_over(pads: &mut [Option<PadState>; PADS], slots: [Slot; PADS]) {
    for (pad, slot) in pads.iter_mut().zip(slots) {
        match slot {
            Slot::Real => {}
            Slot::Empty => *pad = None,
            Slot::Scripted(r) => {
                *pad = Some(PadState {
                    buttons: r.buttons,
                    left_trigger: r.left_trigger,
                    right_trigger: r.right_trigger,
                    left_x: r.left_x,
                    left_y: r.left_y,
                    right_x: r.right_x,
                    right_y: r.right_y,
                });
            }
        }
    }
}

/// The window has shown frame `n`, `took` after the one before, with `drawn` draws since the start; `memory`: the card's, in use, room and beside it.
pub(crate) fn shown(n: u64, took: Duration, drawn: u64, memory: fn() -> Option<[u64; 3]>) {
    let mut tags = None;
    if let Some(block) = KIT.get() {
        block.apply_pins();
        block.route_step(Some(n));
        block.take_tags(n);
        block.apply_patches(Instant::now());
        if let Some(path) = block.shot() {
            tracing::info!("bench: a picture for {}", path.display());
            crate::render::pictures::want(&path);
        }
        block.presented_at(n, record::unix_us(), drawn);
        tags = block.tags(n);
    }
    record::frame(n, took, drawn, tags, memory);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kits_pads_take_the_places_it_names_and_leave_the_others() {
        let real = PadState { buttons: 1, ..PadState::default() };
        let kits = remote::Reading { buttons: 4, left_y: 1.0, ..remote::Reading::default() };
        let mut pads = [Some(real), Some(real), Some(real), None];
        laid_over(&mut pads, [Slot::Scripted(kits), Slot::Empty, Slot::Real, Slot::Scripted(kits)]);
        let theirs = Some(PadState { buttons: 4, left_y: 1.0, ..PadState::default() });
        assert_eq!(pads, [theirs, None, Some(real), theirs]);
        // Let go again, the next reading is the PC's own.
        let mut pads = [Some(real), None, None, None];
        laid_over(&mut pads, [Slot::Real; PADS]);
        assert_eq!(pads, [Some(real), None, None, None]);
    }
}
