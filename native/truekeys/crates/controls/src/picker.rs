//! The in-world item picker (food, drinks, workout weights): whether its list is shown.

pub fn widget_visible(flags: u32, enabled: u8) -> bool {
    // An enabled picker may briefly set both flags while it redraws.
    enabled == 1 && (flags & 0x400 == 0 || flags & 0x800 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_survives_redraw_but_rejects_disabled_or_hidden_widgets() {
        for flags in [0x80, 0xC80, 0xE80, 0x8000, 0x8C00] {
            assert!(widget_visible(flags, 1));
            assert!(!widget_visible(flags, 0));
        }
        assert!(!widget_visible(0x480, 1));
    }
}
