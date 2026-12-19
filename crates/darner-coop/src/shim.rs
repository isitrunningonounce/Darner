//! Stand-ins for the parts of Menyoo DX12 left out of Darner (its menu, overlay, plugins,
//! scripts and proxy log). The multiplayer reads these; Darner fills the inputs it needs.

/// Menyoo's proxy log is never on in Darner (Darner logs through `tracing`).
pub fn proxy_log_enabled() -> bool {
    false
}

/// What Menyoo's overlay draws; Darner's F1 tab shows the session instead.
pub mod render {
    use std::sync::atomic::{AtomicBool, Ordering};
    pub static STORY_OBJ_FEED: AtomicBool = AtomicBool::new(false);
    pub static STORY_SUB_FEED: AtomicBool = AtomicBool::new(false);
    pub fn set_native_story_feed_active(obj_active: bool, sub_active: bool) {
        STORY_OBJ_FEED.store(obj_active, Ordering::Relaxed);
        STORY_SUB_FEED.store(sub_active, Ordering::Relaxed);
    }
}

/// The few live inputs the multiplayer reads from Menyoo's menu bridge: the pad's buttons
/// (Menyoo's masks: MENU=0x1 VIEW=0x2 A=0x4 B=0x8 X=0x10 Y=0x20 UP=0x40 DOWN=0x80 LEFT=0x100
/// RIGHT=0x200 LB=0x400 RB=0x800 L3=0x1000 R3=0x2000), the triggers and whether a menu is open.
pub mod menu {
    use std::sync::atomic::{AtomicBool, AtomicU32};
    pub struct LiveBridge {
        pub menu_open: AtomicBool,
        pub pad_buttons: AtomicU32,
        pub pad_lt_u8: AtomicU32,
        pub pad_rt_u8: AtomicU32,
        pub aim_held: AtomicBool,
    }
    pub static BRIDGE: LiveBridge = LiveBridge {
        menu_open: AtomicBool::new(false),
        pad_buttons: AtomicU32::new(0),
        pad_lt_u8: AtomicU32::new(0),
        pad_rt_u8: AtomicU32::new(0),
        aim_held: AtomicBool::new(false),
    };
    #[derive(Clone, Debug)]
    pub struct SavedCoord {
        pub name: String,
        pub coords: [f32; 3],
    }
}

pub mod plugins {
    pub fn has_loaded_plugins() -> bool {
        false
    }
}
pub mod scripts {
    pub fn has_running_scripts() -> bool {
        false
    }
}

/// Menyoo's lock that keeps its input tests apart (its `lib.rs`); the extracted code's tests use it.
#[cfg(test)]
pub(crate) static TEST_INPUT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
