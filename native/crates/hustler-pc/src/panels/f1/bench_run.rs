//! F1's benchmark, which flies through the city and picks settings: it needs parts of Darner this program does not have yet.
use super::State;
use super::look::studio::Choices;

pub(super) fn begin(_: &mut State, _: usize, _: bool, _: &Choices, _: Option<usize>) -> Result<(), String> {
    Err(super::base::ready::LATER.into())
}

/// (No run is under way.)
pub(super) fn tick(_: &mut State, _: &[u8], _: u32) -> bool {
    false
}
