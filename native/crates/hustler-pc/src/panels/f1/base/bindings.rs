//! What a pad's buttons do besides the game's: [`hustler_input::pad_bindings`], in the words the menu's pages have for it.
pub(crate) use hustler_input::pad_bindings::*;

/// The section of the settings they are kept in.
pub(crate) const SECTION: &str = "controller";

/// What button `i` of [`BUTTONS`] does alone.
pub(crate) fn binding(i: usize) -> Action {
    bound_at(Combo { modifier: None, button: i })
}

pub(crate) fn set_binding(i: usize, action: Action) {
    set(Combo { modifier: None, button: i }, action);
}
