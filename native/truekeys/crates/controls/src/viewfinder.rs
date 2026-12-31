//! Snapmatic hides the ordinary phone HUD. Its flash input and the
//! on-foot holster binding can still arrive from the same physical press.
use crate::config::{Config, What};

pub const TAKE: usize = 0x02f; // VIEWFINDER_TAKE_PHOTO
pub const HOLSTER: usize = 0x048; // TOGGLE_HOLSTER
pub const WHEEL: usize = 0x04a; // OPEN_WHEEL_MENU
const ENTER: usize = 0x02e; // VIEWFINDER_ENTER
const CONTROLS: [usize; 4] = [
    0x194, // FRONTEND_LS (grid)
    0x195, // FRONTEND_RS (selfie)
    0x1ac, // GAME_MENU_EXTRA_OPTION (gallery)
    0x1b1, // GAME_MENU_TAB_LEFT (flash)
];

pub fn watches(id: usize) -> bool {
    id == ENTER || CONTROLS.contains(&id)
}

// Only start the more expensive read lookup after seeing the shutter.
// The game sometimes polls almost all controls together while changing
// modes. Such a poll includes ENTER too.
pub fn recent(frame: u32, shutter: u32) -> bool {
    shutter != 0 && frame.wrapping_sub(shutter) <= 3
}

pub fn matches(read: impl Fn(usize, u32) -> bool) -> bool {
    !read(ENTER, 3) && CONTROLS.into_iter().all(|id| read(id, 3))
}

fn single(cfg: &Config, action: &str) -> Option<u16> {
    let mut keys = cfg.keybind.iter().filter(|(name, _)| name == action);
    let first = keys.next()?.1;
    keys.next().is_none().then_some(first)
}

/// The native wheel can still open even if the mod skipped its wheel layer.
pub fn shares_wheel(cfg: &Config, flash: Option<u16>) -> bool {
    flash.is_some() && single(cfg, "OPEN_WHEEL_MENU") == flash
}

/// Only take ownership if the holster key is also the flash key. Respect
/// a split layout, secondary bindings and user-defined macros.
fn shared(cfg: &Config, chain: &[usize]) -> Option<u16> {
    let key = single(cfg, "TOGGLE_HOLSTER")?;
    let flash = single(cfg, "GAME_MENU_TAB_LEFT")?;
    match cfg.lookup(chain, key) {
        None if key == flash => Some(key),
        Some([t]) if !t.tap && !t.toggle && !t.hold && !t.short && t.what == What::Key(flash) => Some(key),
        _ => None,
    }
}

#[derive(Default)]
pub struct Viewfinder {
    down: Option<u16>,
}

impl Viewfinder {
    /// Suppress the native holster action before the first press reaches
    /// the game. If the view closes while the key is down, swallow only
    /// that same hold through key-up. Never carry it across devices.
    pub fn step(&mut self, eligible: bool, active: bool, cfg: &Config, chain: &[usize], held: &[u16]) -> Option<u16> {
        if !eligible {
            self.down = None;
            return None;
        }
        let shared = active.then(|| shared(cfg, chain)).flatten();
        let key = shared.or_else(|| self.down.filter(|k| held.contains(k)));
        self.down = key.filter(|k| held.contains(k));
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::key_code;

    #[test]
    fn shutter_and_camera_commands_exclude_broad_polls_and_transition_frames() {
        assert!(recent(3, 1));
        assert!(!recent(1, 0));
        assert!(!recent(6, 2));
        assert!(recent(1, u32::MAX));
        assert!(matches(|id, f| f == 3 && watches(id) && CONTROLS.contains(&id)));
        assert!(!matches(|id, _| watches(id)));
        for missing in CONTROLS {
            assert!(!matches(|id, _| id != missing && CONTROLS.contains(&id)));
        }
    }

    fn config(text: &str) -> Config {
        let (cfg, notes) = Config::parse(text);
        assert!(notes.is_empty(), "{notes:?}");
        cfg
    }

    const CUSTOM: &str = "[native]\nZ = OPEN_WHEEL_MENU TOGGLE_HOLSTER\nF17 = GAME_MENU_TAB_LEFT\n[common]\nZ = key:F17\n[foot]\n";

    #[test]
    fn follows_the_current_binding_and_does_not_claim_a_separate_holster_key() {
        for text in [include_str!("../../../config/truekeys.ini"), CUSTOM] {
            let cfg = config(text);
            let key = cfg.keybind.iter().find(|(a,_)| a == "TOGGLE_HOLSTER").unwrap().1;
            assert_eq!(shared(&cfg, &cfg.chain("foot", false)), Some(key));
        }
        for text in [CUSTOM.replace("Z = key:", "Q = key:"), CUSTOM.replace("key:", "tap:key:"),
            CUSTOM.replace("F17 =", "U = TOGGLE_HOLSTER\nF17 ="), CUSTOM.replace("key:F17", "key:F18")] {
            let cfg = config(&text);
            assert_eq!(shared(&cfg, &cfg.chain("foot", false)), None);
        }
    }

    #[test]
    fn mute_only_a_wheel_bound_to_the_single_shared_flash_key() {
        let z = key_code("Z").unwrap();
        assert!(shares_wheel(&config(CUSTOM), Some(z)));
        assert!(!shares_wheel(&config(CUSTOM), None));
        for other in ["Q = OPEN_WHEEL_MENU\nZ =", "Z = OPEN_WHEEL_MENU\nQ = OPEN_WHEEL_MENU\nZ =", "Z ="] {
            let cfg = config(&CUSTOM.replace("Z = OPEN_WHEEL_MENU", other));
            assert_eq!(shared(&cfg, &cfg.chain("foot", false)), Some(z));
            assert!(!shares_wheel(&cfg, Some(z)));
        }
        let actions = include_str!("../../../data/actions.tsv");
        for (id, name) in [(WHEEL, "OPEN_WHEEL_MENU"), (HOLSTER, "TOGGLE_HOLSTER"), (TAKE, "VIEWFINDER_TAKE_PHOTO")] {
            assert!(actions.lines().nth(id).unwrap().ends_with(&alloc::format!("\tINPUT_{name}")));
        }
    }

    #[test]
    fn exit_blocks_only_the_same_hold_and_yields_to_focus_and_controller_switches() {
        let mut view = Viewfinder::default();
        let cfg = config(CUSTOM);
        let chain = cfg.chain("foot", false);
        let z = key_code("Z").unwrap();
        let mut step = |eligible, active, held: &[u16]| view.step(eligible, active, &cfg, &chain, held);
        assert_eq!(step(true, false, &[z]), None);
        assert_eq!(step(true, true, &[]), Some(z));
        assert_eq!(step(true, true, &[z]), Some(z));
        assert_eq!(step(true, false, &[z]), Some(z));
        assert_eq!(step(true, false, &[]), None);
        assert_eq!(step(true, false, &[z]), None);
        assert_eq!(step(true, true, &[z]), Some(z));
        assert_eq!(step(false, true, &[z]), None);
        assert_eq!(step(true, false, &[z]), None);
    }
}
