//! The launcher's own screen for the settings: the pages in a column at the left, the page's settings in the middle, and at the right what the one
//! picked does. It shows what the menu in the game has ([`MenuView`]) and is clicked as that is ([`Hits`]), but it is not that menu: nothing in it speaks
//! of a game that runs, there is nothing to save or to close, and no keys are named.
use super::*;

/// The screen in units: the least it is laid out for, the pages' column, and a setting's row.
const LEAST: (f32, f32) = (1180.0, 620.0);
const SIDE: f32 = 232.0;
const EDGE: f32 = 24.0;
const TOP: f32 = 68.0;
const ROW: f32 = 46.0;
/// From the list's foot to the window's: the note, then the buttons.
const FOOT: f32 = 92.0;
const BUTTON: f32 = 34.0;
/// A value's box, and each of its arrows.
const BOX: f32 = 250.0;
const ARROW: f32 = 34.0;

const SIDE_GROUND: Rgb = (21, 16, 34);
const CARD: Rgb = (31, 25, 47);
const CARD_OVER: Rgb = (49, 38, 78);
const FIELD: Rgb = (20, 16, 32);
const EDGE_LINE: Rgb = (64, 53, 90);
/// What is on (as the switch in the launcher's head).
const ON: (Rgb, Rgb) = ((126, 100, 250), (58, 207, 243));
/// How much of the ground is ours, of 255: the rest is the skyline behind it.
const GROUND_ALPHA: u8 = 226;

/// How the middle is divided: the list's left and right, and the left of what is beside it.
fn columns(w: f32) -> (f32, f32, f32) {
    let left = SIDE + EDGE;
    let beside = ((w - left) * 0.31).clamp(290.0, 420.0);
    let about = w - EDGE - beside;
    (left, about - 20.0, about)
}

pub(super) fn render(v: &MenuView, width: u32, height: u32) -> Option<(Canvas, Hits)> {
    let k = (width as f32 / LEAST.0).min(height as f32 / LEAST.1);
    let (w, h) = (width as f32 / k, height as f32 / k);
    let text = v.text.clamp(0.85, 1.25);
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let font = |size: f32, bold: bool| Face::ui(((size * text * k).round() as u32).max(8), bold);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| [x0, y0, x1, y1].map(|x| (x * k).round().max(0.0) as u32);
    let hair = p(1.0).max(1.0);
    let mut c = Canvas::new(width, height)?;
    let mut hits = Hits::default();
    c.clear(theme::BG);
    let (left, right, about) = columns(w);

    // The pages.
    c.shade((0.0, 0.0, p(SIDE), p(h)), SIDE_GROUND, SIDE_GROUND, 1.0, 1.0);
    c.shade((p(SIDE) - hair, 0.0, p(SIDE), p(h)), EDGE_LINE, EDGE_LINE, 0.7, 0.7);
    let field = (12.0, 16.0, SIDE - 12.0, 52.0);
    let searching = v.search.is_some();
    let edge = if searching { theme::CYAN } else { EDGE_LINE };
    let bounds = (p(field.0), p(field.1), p(field.2), p(field.3));
    c.round_rect(bounds, p(9.0), FIELD, FIELD, 1.0, None);
    c.round_rect(bounds, p(9.0), edge, edge, 1.0, Some(hair));
    let (said, ink) = match &v.search {
        Some(words) => (format!("{words}|"), theme::TEXT),
        // (The key that opens it in the game is not named here.)
        None => (v.search_hint.trim_start_matches(['/', ' ']).to_owned(), theme::MUTED),
    };
    let face = font(15.0, false);
    let said = cut(&mut c, &said, face, px(field.2 - field.0 - 24.0));
    c.text_mid(px(field.0 + 12.0), px(34.0), &said, face, ink, false);
    hits.shortcuts.push((Hit::Search, rect(field.0, field.1, field.2, field.3)));
    let pages = v.tabs.len().max(1);
    let high = ((h - 64.0 - 12.0) / pages as f32).min(40.0);
    for (i, name) in v.tabs.iter().enumerate() {
        let (y0, y1) = (64.0 + i as f32 * high, 64.0 + (i + 1) as f32 * high);
        let here = i == v.tab;
        let bounds = (p(10.0), p(y0 + 1.5), p(SIDE - 10.0), p(y1 - 1.5));
        if here {
            c.round_rect(bounds, p(8.0), (74, 49, 122), (50, 62, 112), 1.0, None);
            c.round_rect((p(10.0), p(y0 + 8.0), p(13.5), p(y1 - 8.0)), p(1.7), theme::CYAN, theme::CYAN, 1.0, None);
        } else if v.hover_tab == Some(i) {
            c.round_rect(bounds, p(8.0), CARD_OVER, CARD_OVER, 0.7, None);
        }
        let face = font(16.0, here);
        let name = cut(&mut c, name, face, px(SIDE - 44.0));
        let ink = if here || v.hover_tab == Some(i) { theme::WHITE } else { theme::LABEL };
        c.text_mid(px(24.0), px((y0 + y1) / 2.0), &name, face, ink, false);
        hits.tabs.push((i, rect(0.0, y0, SIDE, y1)));
    }

    // The page's name, and the switch for the rows few need.
    let (sw, sh) = (44.0, 24.0);
    let (x0, y0) = (w - EDGE - sw, 34.0 - sh / 2.0);
    switch(&mut c, (x0, y0, sw, sh), v.expert, false, k);
    if v.shortcut == Some(Hit::Expert) {
        c.round_rect((p(x0 - 4.0), p(y0 - 4.0), p(x0 + sw + 4.0), p(y0 + sh + 4.0)), p(sh / 2.0 + 4.0), theme::WHITE, theme::WHITE, 1.0, Some(p(2.0)));
    }
    let face = font(15.0, false);
    let words = cut(&mut c, &v.expert_label, face, px(170.0));
    let wide = c.text_mid(px(x0 - 12.0), px(34.0), &words, face, theme::LABEL, true) as f32 / k;
    hits.shortcuts.push((Hit::Expert, rect(x0 - 24.0 - wide, 16.0, w - 12.0, 52.0)));
    let title = v.tabs.get(v.tab).cloned().unwrap_or_else(|| crate::panels::f1::base::core::i18n::text("look.tab.search").to_owned());
    let face = font(27.0, true);
    let title = cut(&mut c, &title, face, px(x0 - 40.0 - wide - left));
    c.text_mid(px(left), px(34.0), &title, face, theme::WHITE, false);

    let floor = h - FOOT;
    if let Some(map) = &v.key_map {
        let mut g = Geo::boxed();
        (g.w, g.h, g.left, g.shift) = (w, h, left, TOP - 12.0 - 124.0);
        (g.about_left, g.menus_top) = (about, floor + 12.0);
        draw_key_map(&mut c, map, &g, text, k, &mut hits);
    } else {
        rows(&mut c, v, (left, right, floor), k, text, &mut hits);
        beside(&mut c, v, (about, w - EDGE, floor), k, text);
    }

    // What came of a press, or that it wants another one.
    if !v.note.is_empty() {
        let face = font(15.0, true);
        let words = cut(&mut c, &v.note, face, px(w - EDGE - left - 28.0));
        c.round_rect((p(left), p(h - 84.0), p(left + 4.0), p(h - 62.0)), p(2.0), theme::AMBER, theme::AMBER, 1.0, None);
        c.text_mid(px(left + 14.0), px(h - 73.0), &words, face, theme::AMBER, false);
    }
    if let Some(bar) = &v.bar {
        foot(&mut c, bar, (left, w, h), k, text, &mut hits);
    }
    draw_over(&mut c, v, (w, h), k, &mut hits);
    Some((c, hits))
}

/// The picture of [`render`], the skyline of the window showing a little through its ground.
pub(super) fn paint(v: &MenuView, (width, height): (u32, u32)) -> Option<((u32, u32, Vec<[u8; 4]>), Hits)> {
    let (c, mut hits) = render(v, width.max(1), height.max(1))?;
    hits.output = (width, height);
    Some(((c.width, c.height, c.rgba(theme::BG, GROUND_ALPHA)), hits))
}

fn switch(c: &mut Canvas, (x, y, w, h): (f32, f32, f32, f32), on: bool, dim: bool, k: f32) {
    let p = |x: f32| x * k;
    let (from, to) = if on { ON } else { ((62, 54, 82), (72, 64, 94)) };
    c.round_rect((p(x), p(y), p(x + w), p(y + h)), p(h / 2.0), from, to, if dim { 0.45 } else { 1.0 }, None);
    let knob = h - 6.0;
    let at = if on { x + w - 3.0 - knob } else { x + 3.0 };
    let ink = if dim { theme::MUTED } else { theme::WHITE };
    c.round_rect((p(at), p(y + 3.0), p(at + knob), p(y + 3.0 + knob)), p(knob / 2.0), ink, ink, 1.0, None);
}

/// An arrow to the left or the right, its middle at `(x, y)`; in units.
fn arrow(c: &mut Canvas, (x, y): (f32, f32), back: bool, ink: Rgb, k: f32) {
    for i in 0..10 {
        let d = (i as f32 - 4.5).abs() * 0.95 - 2.2;
        let at = if back { x + d } else { x - d };
        let y = y - 5.0 + i as f32;
        c.shade(((at - 1.0) * k, y * k, (at + 1.0) * k, (y + 1.1) * k), ink, ink, 1.0, 1.0);
    }
}

/// The page's settings between `left` and `right`, down to `floor`.
fn rows(c: &mut Canvas, v: &MenuView, (left, right, floor): (f32, f32, f32), k: f32, text: f32, hits: &mut Hits) {
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let font = |size: f32, bold: bool| Face::ui(((size * text * k).round() as u32).max(8), bold);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| [x0, y0, x1, y1].map(|x| (x * k).round().max(0.0) as u32);
    let hair = p(1.0).max(1.0);

    // A page that begins with cards, three a line (the arrow keys go from card to card).
    let cards: Vec<usize> = (0..v.rows.len()).filter(|&i| matches!(v.rows[i], MenuRow::Setting { .. })).take(v.quick).collect();
    let mut top = TOP;
    let (gap, high) = (10.0, 70.0);
    let wide = (right - left - 2.0 * gap) / 3.0;
    for (n, &i) in cards.iter().enumerate() {
        let MenuRow::Setting { label, value, tone, dim, .. } = &v.rows[i] else { continue };
        let (x0, y0) = (left + (n % 3) as f32 * (wide + gap), TOP + (n / 3) as f32 * (high + gap));
        let bounds = (p(x0), p(y0), p(x0 + wide), p(y0 + high));
        let here = v.picked == i;
        c.round_rect(bounds, p(10.0), if here { CARD_OVER } else { CARD }, if here { CARD_OVER } else { CARD }, 1.0, None);
        if here {
            c.round_rect(bounds, p(10.0), theme::CYAN, theme::CYAN, 0.9, Some(p(1.5).max(1.0)));
        }
        let (small, large) = (font(14.0, false), font(18.0, true));
        let name = cut(c, label, small, px(wide - 28.0));
        c.text_mid(px(x0 + 14.0), px(y0 + 21.0), &name, small, theme::LABEL, false);
        let words = if here && v.editing { format!("< {value} >") } else { value.clone() };
        let words = cut(c, &words, large, px(wide - 28.0));
        c.text_mid(px(x0 + 14.0), px(y0 + 47.0), &words, large, if *dim { theme::MUTED } else { tone_colour(*tone) }, false);
        hits.rows.push((i, rect(x0, y0, x0 + wide, y0 + high), None, None));
        top = y0 + high + gap;
    }

    // (The heading over the cards is theirs.)
    let last = cards.last().copied();
    let listed: Vec<usize> = (0..v.rows.len())
        .filter(|i| !cards.contains(i) && !(last.is_some_and(|last| *i < last) && matches!(v.rows[*i], MenuRow::Heading(_))))
        // (Nor is the page's name said twice.)
        .filter(|&i| i > 0 || !matches!(&v.rows[i], MenuRow::Heading(name) if v.tabs.get(v.tab).is_some_and(|tab| tab.eq_ignore_ascii_case(name))))
        .collect();
    let shown = (((floor - top) / ROW).floor() as usize).max(1);
    let first = list_top(v.top, listed.iter().position(|&i| i == v.picked), listed.len(), shown);
    hits.list = (v.tab, first, listed.len(), shown);
    if cards.is_empty() && listed.get(first).is_some_and(|&i| matches!(v.rows[i], MenuRow::Heading(_))) {
        top -= 16.0;
    }
    for (slot, &i) in listed.iter().skip(first).take(shown).enumerate() {
        let (y0, y1) = (top + slot as f32 * ROW, top + (slot + 1) as f32 * ROW);
        let mid = px((y0 + y1) / 2.0);
        let MenuRow::Setting { label, value, tone, toggle, place, dim, tags, kind, .. } = &v.rows[i] else {
            let MenuRow::Heading(name) = &v.rows[i] else { continue };
            let face = font(14.0, true);
            c.text_mid(px(left + 4.0), px(y1 - 15.0), name, face, theme::CYAN, false);
            continue;
        };
        let here = v.picked == i;
        let bounds = (p(left), p(y0 + 2.5), p(right), p(y1 - 2.5));
        let ground = if here { CARD_OVER } else { CARD };
        c.round_rect(bounds, p(9.0), ground, ground, 1.0, None);
        if here {
            c.round_rect(bounds, p(9.0), theme::CYAN, theme::CYAN, 0.9, Some(p(1.5).max(1.0)));
        }
        hits.rows.push((i, rect(left, y0, right, y1), None, None));
        // The presets: all of them side by side.
        if let Some((at, names)) = v.presets.as_ref().filter(|(_, names)| i == 1 && !names.is_empty()) {
            // (Each as wide as its name asks for, and the room that is left shared.)
            let all = right - left - 8.0;
            let mut widths = |face: Face| names.iter().map(|name| c.text_width(without_aside(name), face) as f32 / k + 8.0).collect::<Vec<_>>();
            let fits = |widths: &[f32]| widths.iter().sum::<f32>() <= all;
            let (face, widths) = [14.0, 13.0, 12.0, 11.0].map(|size| font(size, true)).map(|face| (face, widths(face))).into_iter().reduce(|best, next| if fits(&best.1) { best } else { next }).expect("a size");
            let spare = (all - widths.iter().sum::<f32>()) / names.len() as f32;
            let mut x1 = left + 4.0;
            for (n, name) in names.iter().enumerate() {
                let unit = widths[n] + spare;
                let x = x1;
                x1 += unit;
                if n == *at {
                    c.round_rect((p(x + 1.0), p(y0 + 6.5), p(x + unit - 1.0), p(y1 - 6.5)), p(7.0), ON.0, ON.1, 1.0, None);
                }
                let name = without_aside(name);
                let name = cut(c, name, face, px(unit - 6.0));
                let wide = c.text_width(&name, face);
                c.text_mid(px(x + unit / 2.0) - wide / 2, mid, &name, face, if n == *at { theme::BG } else { theme::LABEL }, false);
                hits.shortcuts.push((Hit::Preset(n), rect(x, y0, x + unit, y1)));
            }
            continue;
        }
        let end = right - 14.0;
        let face = font(16.0, *kind == RowKind::Action);
        let mut back = None;
        let mut until = match (toggle, kind) {
            (Some(on), _) => {
                switch(c, (end - 46.0, (y0 + y1) / 2.0 - 12.5, 46.0, 25.0), *on, *dim, k);
                // (A word of its own beside it where there is one.)
                end - 46.0
            }
            (None, RowKind::Action) => {
                let words = cut(c, value, face, px(BOX - 28.0));
                let wide = (c.text_width(&words, face) as f32 / k + 28.0).max(96.0);
                let x0 = end - wide;
                let bounds = (p(x0), p(y0 + 8.0), p(end), p(y1 - 8.0));
                c.round_rect(bounds, p(8.0), theme::CYAN, theme::CYAN, if here { 1.0 } else { 0.14 }, None);
                c.round_rect(bounds, p(8.0), theme::CYAN, theme::CYAN, 0.9, Some(hair));
                let at = px((x0 + end) / 2.0) - c.text_width(&words, face) / 2;
                c.text_mid(at, mid, &words, face, if here { theme::BG } else { theme::CYAN }, false);
                x0
            }
            // One of several: a box with an arrow at either end.
            (None, RowKind::Plain) if place.is_some() => {
                let x0 = end - BOX;
                let bounds = (p(x0), p(y0 + 7.5), p(end), p(y1 - 7.5));
                c.round_rect(bounds, p(8.0), FIELD, FIELD, 1.0, None);
                c.round_rect(bounds, p(8.0), EDGE_LINE, EDGE_LINE, 1.0, Some(hair));
                let ink = if *dim { theme::MUTED } else if here { theme::CYAN } else { theme::LABEL };
                arrow(c, (x0 + ARROW / 2.0, (y0 + y1) / 2.0), true, ink, k);
                arrow(c, (end - ARROW / 2.0, (y0 + y1) / 2.0), false, ink, k);
                back = Some((p(x0) as u32, p(x0 + ARROW) as u32));
                let room = px(BOX - 2.0 * ARROW);
                let value = &begun(value);
                let face = [16.0, 14.5, 13.0].map(|size| font(size, false)).into_iter().find(|&face| c.text_width(value, face) <= room);
                let face = face.unwrap_or(font(13.0, false));
                let words = cut(c, value, face, room);
                let at = px((x0 + end) / 2.0) - c.text_width(&words, face) / 2;
                let ink = if *dim || *tone == Tone::Off { theme::MUTED } else { theme::WHITE };
                c.text_mid(at, mid, &words, face, ink, false);
                x0
            }
            _ => {
                let words = cut(c, &begun(value), face, px(BOX + 40.0));
                let wide = c.text_mid(px(end), mid, &words, face, if *dim { theme::MUTED } else { theme::CYAN }, true);
                end - wide as f32 / k
            }
        };
        // Its name first; what is said between the two has the room that is left.
        let face = font(17.0, false);
        let named = c.text_width(label, face) as f32 / k;
        let small = font(12.5, false);
        let mut span: Option<(u32, u32)> = None;
        for (word, mark) in tags.iter().rev() {
            let wide = c.text_width(word, small) as f32 / k + 16.0;
            let (x0, x1) = (until - 10.0 - wide, until - 10.0);
            if x0 < left + 16.0 + named + 10.0 {
                break;
            }
            let ink = mark_colour(*mark);
            c.round_rect((p(x0), p((y0 + y1) / 2.0 - 10.5), p(x1), p((y0 + y1) / 2.0 + 10.5)), p(10.5), ink, ink, 0.14, None);
            c.text_mid(px(x0 + 8.0), mid, word, small, ink, false);
            span = Some((p(x0) as u32, span.map_or(p(x1) as u32, |(_, end)| end)));
            until = x0;
        }
        let name = cut(c, label, face, px(until - 12.0 - left - 16.0));
        let ink = if *dim { theme::MUTED } else if here { theme::WHITE } else { theme::TEXT };
        c.text_mid(px(left + 16.0), mid, &name, face, ink, false);
        if let Some(row) = hits.rows.last_mut() {
            (row.2, row.3) = (back, span);
        }
    }
    if listed.len() > shown {
        let (x, all) = (right + 7.0, shown as f32 * ROW);
        c.round_rect((p(x), p(top), p(x + 4.0), p(top + all)), p(2.0), CARD, CARD, 1.0, None);
        let (part, at) = (all * shown as f32 / listed.len() as f32, top + all * first as f32 / listed.len() as f32);
        c.round_rect((p(x), p(at), p(x + 4.0), p(at + part)), p(2.0), ON.0, ON.1, 1.0, None);
    }
}

/// A value with a capital to begin with. (A number with its unit, a key or a path stays.)
fn begun(value: &str) -> String {
    let mut letters = value.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// What the setting picked is and does, and the values it has.
fn beside(c: &mut Canvas, v: &MenuView, (left, right, floor): (f32, f32, f32), k: f32, text: f32) {
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let font = |size: f32, bold: bool| Face::ui(((size * text * k).round() as u32).max(8), bold);
    let bounds = (p(left), p(TOP + 2.5), p(right), p(floor - 2.5));
    c.round_rect(bounds, p(12.0), CARD, CARD, 0.86, None);
    if v.about_title.is_empty() && v.about.is_empty() {
        return;
    }
    let (x, room) = (px(left + 18.0), px(right - left - 36.0));
    let (mut y, end) = (px(TOP + 18.0), px(floor - 16.0));
    let head = font(20.0, true);
    for line in wrapped(c, &v.about_title, head, room).into_iter().take(3) {
        let high = c.text_size(&line, head).1;
        c.text_mid(x, y + high / 2, &line, head, theme::WHITE, false);
        y += high;
    }
    y += px(10.0);
    // The values keep their room: up to seven of them, the one it has among them.
    let value = font(15.5, false);
    let step = c.text_size("0", value).1 + px(7.0);
    let many = if v.values.len() >= 2 { v.values.len().min(7) } else { 0 };
    let words_end = end - if many > 0 { many as i32 * step + px(14.0) } else { 0 };
    let mut parts: Vec<(&str, Rgb)> = vec![(v.about.as_str(), theme::LABEL)];
    for note in &v.notes {
        let (lead, plain) = note.split_once('\t').unwrap_or((note, ""));
        parts.extend([(lead, theme::AMBER), (plain, theme::MUTED)].into_iter().filter(|(words, _)| !words.trim().is_empty()));
    }
    let lines_in = |c: &mut Canvas, face: Face| -> Vec<(String, Rgb, bool)> {
        let of = |c: &mut Canvas, (words, ink): (&str, Rgb)| {
            let lines = wrapped(c, words, face, room);
            let last = lines.len().saturating_sub(1);
            lines.into_iter().enumerate().map(|(n, line)| (line, ink, n == last)).collect::<Vec<_>>()
        };
        parts.iter().flat_map(|&part| of(c, part)).collect()
    };
    // As large as it all fits, and cut only at the smallest.
    let gap = px(8.0);
    let mut sizes = [16.0, 15.0, 14.0, 13.0].into_iter();
    let (face, lines) = loop {
        let Some(size) = sizes.next() else { return };
        let face = font(size, false);
        let lines = lines_in(c, face);
        let high = c.text_size("0", face).1 + px(3.0);
        let all: i32 = lines.iter().map(|line| high + if line.2 { gap } else { 0 }).sum();
        if y + all <= words_end || sizes.len() == 0 {
            break (face, lines);
        }
    };
    let high = c.text_size("0", face).1 + px(3.0);
    for (n, (line, ink, last)) in lines.iter().enumerate() {
        if y + high > words_end {
            break;
        }
        let more = n + 1 < lines.len() && y + 2 * high + if *last { gap } else { 0 } > words_end;
        let line = if more { cut(c, &format!("{line} \u{2026}"), face, room) } else { line.clone() };
        c.text_mid(x, y + high / 2, &line, face, *ink, false);
        y += high + if *last { gap } else { 0 };
    }
    if many == 0 {
        return;
    }
    y += px(2.0);
    c.shade((x as f32, y as f32, (x + room) as f32, y as f32 + p(1.0).max(1.0)), EDGE_LINE, EDGE_LINE, 0.8, 0.8);
    y += px(8.0);
    let now = v.values.iter().position(|(_, now)| *now);
    let marked = v.choosing.or(now).unwrap_or(0);
    let many = many.min(((end - y) / step.max(1)).max(1) as usize);
    let first = marked.saturating_sub(many / 2).min(v.values.len() - many);
    for (n, (words, _)) in v.values.iter().enumerate().skip(first).take(many) {
        let mid = y + step / 2;
        let (here, chosen) = (now == Some(n), v.choosing == Some(n));
        if chosen {
            c.round_rect(((x - px(6.0)) as f32, y as f32, (x + room) as f32, (y + step) as f32), p(6.0), CARD_OVER, CARD_OVER, 1.0, None);
        }
        let (r, cx) = (p(4.5), x as f32 + p(5.0));
        let dot = (cx - r, mid as f32 - r, cx + r, mid as f32 + r);
        if here {
            c.round_rect(dot, r, theme::CYAN, theme::CYAN, 1.0, None);
        } else {
            c.round_rect(dot, r, theme::MUTED, theme::MUTED, 0.8, Some(p(1.0).max(1.0)));
        }
        let words = cut(c, &begun(words), value, room - px(20.0));
        c.text_mid(x + px(18.0), mid, &words, value, if here || chosen { theme::WHITE } else { theme::LABEL }, false);
        y += step;
    }
}

/// Under the list: what has a menu of its own (who plays, the settings as a file, the saves, the shaders), and the zip of the logs.
fn foot(c: &mut Canvas, bar: &ActionBar, (left, w, h): (f32, f32, f32), k: f32, text: f32, hits: &mut Hits) {
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let y0 = h - 14.0 - BUTTON;
    let room = w - EDGE - left;
    let names: Vec<(BarSpot, String)> = bar
        .menus
        .iter()
        .enumerate()
        .map(|(i, menu)| (BarSpot::Menu(i), match &menu.prefix {
            Some(prefix) if menu.label.is_empty() => prefix.clone(),
            Some(prefix) => format!("{prefix}: {}", menu.label),
            None => menu.label.clone(),
        }))
        .chain([(BarSpot::Zip, bar.zip.clone())])
        .collect();
    let pad = |spot: BarSpot| if spot.opens_menu() { 46.0 } else { 28.0 };
    let (face, widths) = [15.0, 14.0, 13.0, 12.0, 11.0]
        .into_iter()
        .map(|size| {
            let face = Face::ui(((size * text * k).round() as u32).max(8), false);
            let widths: Vec<f32> = names.iter().map(|(spot, name)| c.text_width(name, face) as f32 / k + pad(*spot)).collect();
            (face, widths)
        })
        .reduce(|best, next| if best.1.iter().map(|w| w + 8.0).sum::<f32>() <= room { best } else { next })
        .expect("a size");
    let squeeze = (room / widths.iter().map(|w| w + 8.0).sum::<f32>()).min(1.0);
    let open = bar.open.as_ref().map(|menu| menu.from);
    let (mut x, mut spots) = (left, Vec::new());
    for ((spot, name), wide) in names.iter().zip(widths) {
        let x1 = x + (wide + 8.0) * squeeze - 8.0;
        let lit = bar.focus == Some(*spot) || open == Some(*spot);
        let bounds = (p(x), p(y0), p(x1), p(y0 + BUTTON));
        let ground = if lit { CARD_OVER } else { CARD };
        c.round_rect(bounds, p(9.0), ground, ground, 1.0, None);
        let edge = if lit { theme::CYAN } else { EDGE_LINE };
        c.round_rect(bounds, p(9.0), edge, edge, 1.0, Some(p(1.0).max(1.0)));
        let ink = if lit { theme::WHITE } else { theme::LABEL };
        let words = cut(c, name, face, px(x1 - x - pad(*spot) + 2.0));
        c.text_mid(px(x + 14.0), px(y0 + BUTTON / 2.0), &words, face, ink, false);
        if spot.opens_menu() {
            chevron_up(c, (p(x1 - 17.0), p(y0 + BUTTON / 2.0)), (p(CHEVRON_W), p(CHEVRON_H)), ink);
        }
        hits.bar.push((*spot, [bounds.0, bounds.1, bounds.2, bounds.3].map(|x| x.round() as u32)));
        spots.push((*spot, x, x1, y0));
        x = x1 + 8.0;
    }
    if let Some(menu) = &bar.open {
        let places = BarPlaces { spots, bold: face, plain: face, zip: String::new(), box_w: w };
        draw_menu(c, menu, &places, text, k, hits);
    }
}
