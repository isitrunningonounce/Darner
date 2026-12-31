//! The camera cable guided through the safe's wall ("Safe Word"): LOOK_LR bends its tip, read as
//! a stick. The cameras get the mouse themselves (camera.rs), so here the mouse's sideways
//! movement becomes that stick.

/// What the game reads while the cable is out (Safe Word): MINIGAME_MOVE_LR / MINIGAME_MOVE_UD
/// (push, pull), SCRIPT_RUP (reset), SCRIPT_RS, SCRIPT_RRIGHT (exit). Cartel Heist reads the
/// move axes but not reliably the script buttons every frame, so only MOVE is required.
const READS: [usize; 1] = [MOVE];
/// Optional cable actions watched for diagnostics (not required for detection).
const OPTIONAL: [usize; 4] = [0x2F6, 0x2BD, 0x2C6, 0x2C0];
// A bulk input poll also reads MOVE. These unrelated actions showed up
// together in the same polls, without needing MOVE_LR or SPRINT to be quiet.
const BROAD_POLL: [usize; 2] = [0x0da, 0x14f]; // VEH_FLY_ROLL_LR, PARACHUTE_DEPLOY
/// MINIGAME_MOVE_UD: a read of it starts the look at the others.
pub const MOVE: usize = 0x2F7;

pub fn watches_action(id: usize) -> bool {
    READS.contains(&id) || OPTIONAL.contains(&id) || BROAD_POLL.contains(&id)
}

/// The cable is being guided, by what the game has read lately.
pub fn guiding(read: impl Fn(usize) -> bool) -> bool {
    READS.iter().all(|&id| read(id)) && !BROAD_POLL.iter().all(|&id| read(id))
}

/// Mouse counts worth a second of the stick fully to one side.
const COUNTS: f32 = 700.0;
/// The least the stick is pushed: less could fall into the game's dead zone, so slow movement
/// gathers until it is worth a frame of this.
const LEAST: f32 = 0.4;
/// At most this much stick time is owed: the bend stops soon after the mouse does.
const OWED_S: f32 = 0.15;

/// Mouse movement as pushes of a stick that moves things at a speed: the push lasts as long as the
/// movement is worth, so the same movement bends the same amount, slow or fast.
#[derive(Clone, Copy, Default)]
pub struct Stick {
    /// Seconds of a full push still to give (right +).
    owed: f32,
}

impl Stick {
    /// One frame: the mouse's sideways counts, the sensitivity, the frame's length. The stick's
    /// place (-1..1).
    pub fn step(&mut self, counts: i32, sensitivity: f32, dt_ms: u64) -> f32 {
        let dt = dt_ms.clamp(1, 50) as f32 / 1000.0;
        let moved = counts as f32 * sensitivity / COUNTS;
        // Turning round drops what is left of the other way.
        if moved * self.owed < 0.0 {
            self.owed = 0.0;
        }
        self.owed = (self.owed + moved).clamp(-OWED_S, OWED_S);
        let push = (self.owed / dt).clamp(-1.0, 1.0);
        if push.abs() < LEAST {
            return 0.0;
        }
        self.owed -= push * dt;
        push
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cable_by_its_reads() {
        // Run 123: the cable (both sets seen), then the drill before it, and on foot.
        let cable = [0x2F6, 0x2F7, 0x2BD, 0x2C6, 0x2C0, 0x2C8];
        assert!(guiding(|id| cable.contains(&id)));
        // Cartel Heist: move axis only (script buttons not read continuously).
        assert!(guiding(|id| [0x2F7].contains(&id)));
        assert!(!guiding(|id| [0x2C0, 0x2C1, 0x2C2, 0x2C3, 0x2C4, 0x2C8, 0x2BE].contains(&id)));
        assert!(!guiding(|_| true) && !guiding(|_| false));
        // Cartel Heist can keep polling the walking inputs while the script
        // buttons are idle. Neither one by itself indicates a broad poll.
        assert!(guiding(|id| [MOVE, 0x41, 0x30].contains(&id)));
        // On foot and at menu transitions the game sometimes polls hundreds
        // of actions, including both aircraft roll and deploying a parachute.
        assert!(!guiding(|id| [MOVE, 0x0da, 0x14f].contains(&id)));
        assert!(guiding(|id| [MOVE, 0x0da].contains(&id)));
        assert!(guiding(|id| [MOVE, 0x14f].contains(&id)));
        let names = include_str!("../../../data/actions.tsv");
        for (id, name) in READS.iter().chain(&OPTIONAL).chain(&BROAD_POLL).zip(["MINIGAME_MOVE_UD", "MINIGAME_MOVE_LR", "SCRIPT_RUP", "SCRIPT_RS", "SCRIPT_RRIGHT", "VEH_FLY_ROLL_LR", "PARACHUTE_DEPLOY"]) {
            assert!(watches_action(*id));
            let line = names.lines().find(|l| l.starts_with(&alloc::format!("{id:#05x}\t"))).unwrap();
            assert!(line.trim_end().ends_with(&alloc::format!("\tINPUT_{name}")), "{line}");
        }
    }

    /// The stick time a movement of `counts` a frame over `frames` frames gives.
    fn given(counts: i32, frames: usize) -> f32 {
        let mut s = Stick::default();
        (0..frames + 30).map(|i| s.step(if i < frames { counts } else { 0 }, 1.0, 16) * 0.016).sum()
    }

    #[test]
    fn the_same_movement_bends_the_same() {
        // 120 counts: in one go over 12 frames, or creeping a count a frame.
        let (fast, slow) = (given(10, 12), given(1, 120));
        assert!((fast - 120.0 / COUNTS).abs() < 0.01, "{fast}");
        assert!((slow - fast).abs() < 0.01, "{slow} {fast}");
        assert!((given(-10, 12) + fast).abs() < 1e-6);
    }

    #[test]
    fn pushes_are_whole_and_stop_soon() {
        let mut s = Stick::default();
        assert_eq!(s.step(0, 1.0, 16), 0.0);
        assert_eq!(s.step(500, 1.0, 16), 1.0);
        // A big sweep is over soon after it.
        let after = (0..60).take_while(|_| s.step(0, 1.0, 16) != 0.0).count();
        assert!(after <= 10, "{after}");
        // Back the other way at once.
        s.step(500, 1.0, 16);
        assert!(s.step(-20, 1.0, 16) < 0.0);
        // Never a push too small to count.
        for c in 1..40 {
            let v = Stick::default().step(c, 1.0, 16);
            assert!(v == 0.0 || (LEAST..=1.0).contains(&v));
        }
    }
}
