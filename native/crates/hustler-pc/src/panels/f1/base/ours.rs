//! Rows of the menu that are settings of this program (`crate::settings`): Darner keeps them in the menu's own file, here they are in `settings.ini`
//! with all the others. A row whose setting this program gets later is found by its name.
use crate::settings::{self, Shown};

/// Rows by Darner's name for them, and the setting where it has another one here.
const NAMES: &[(&str, &str)] = &[("sharpener", "upscaler_sharpener"), ("screen_gradient", "dark_edges"), ("panel_corner", "panel_side")];

fn name(row: &str) -> &str {
    NAMES.iter().find(|(of, _)| *of == row).map_or(row, |(_, name)| name)
}

/// Whether some row of the menu's start options is this setting.
pub(crate) fn has_row(setting: &str) -> bool {
    NAMES.iter().any(|(_, name)| *name == setting) || super::super::extra::STARTS.iter().any(|o| o.key == setting)
}

fn shown(row: &str) -> Option<Shown> {
    let name = name(row);
    settings::shown().into_iter().find(|o| o.def.key == name)
}

/// The setting's word for a value of the row.
fn word(row: &str, value: &str) -> String {
    match (row, value) {
        ("panel_corner", "top-left") => "left".into(),
        ("panel_corner", "top-right") => "right".into(),
        ("panel_scale", _) => format!("{value}%"),
        (_, "0") => "off".into(),
        (_, "1") => "on".into(),
        _ => value.into(),
    }
}

/// Which of the row's `values` counts now. Nothing: it is no setting of this program.
pub(crate) fn now(row: &str, values: &[(&str, &str)]) -> Option<usize> {
    let o = shown(row)?;
    let is = match (&o.fixed, o.pick) {
        (Some((value, _)), _) => value.clone(),
        (None, Some(pick)) => o.def.choices[pick].text.to_owned(),
        (None, None) => o.usual.clone(),
    };
    // (Of a size between the row's the nearest.)
    let number = |text: &str| text.trim_end_matches('%').parse::<f32>().ok();
    let nearest = || {
        let is = number(&is)?;
        let far = |value: &str| number(value).map_or(f32::MAX, |n| (n - is).abs());
        (0..values.len()).min_by(|&a, &b| far(values[a].0).total_cmp(&far(values[b].0)))
    };
    Some(values.iter().position(|(value, _)| word(row, value).eq_ignore_ascii_case(&is)).or_else(nearest).unwrap_or(0))
}

/// The player chose one of the row's values. Nothing: it is no setting of this program.
pub(crate) fn set(row: &str, value: &str) -> Option<Result<(), String>> {
    let o = shown(row)?;
    let word = word(row, value);
    Some(match o.def.choices.iter().position(|c| c.text.eq_ignore_ascii_case(&word)) {
        Some(pick) => settings::choose(o.def.key, Some(pick)),
        None => Err(super::ready::NO_VALUE.into()),
    })
}

/// It is a setting of this program and does something.
pub(crate) fn is(row: &str) -> bool {
    shown(row).is_some()
}

/// An environment variable says what it is.
pub(crate) fn fixed(row: &str) -> bool {
    shown(row).is_some_and(|o| o.fixed.is_some())
}
