//! Darner's settings menu (F1) as Darner draws it (its `host/menu.rs`, `render_hits`): a dark
//! box a little more violet to the right, a frame and the pink-to-cyan line along its top; the
//! title and how the box closes; the tabs across, the one shown filled with the gradient and Q
//! and E in boxes at either end; the rows of the tab on the left, the row picked lit by the
//! gradient with a pink edge, a switch for what is off or on and `< value >` with its place
//! among the values for the rest; beside them what the row picked is and does, the values it
//! takes with the current one marked; the note and the build at the foot.
//!
//! What the box shows comes from the menu's own state (`darner-hle`'s settings, which keeps
//! the rows, their values and the keys) as a [`MenuView`]; this file only lays it out and
//! paints it ([`super::dfont`]) into a picture the overlay blends over the middle of the
//! picture ([`super::show_painted`]).

use std::sync::Mutex;

use super::dfont::{Canvas, Face, Rgb, border, layout_scale, theme, ui_scale};

/// What a value is, for its colour (Darner's `value_colour`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// On, shown, a frame-generation factor: mint.
    On,
    /// Off, none, the default left as it is: muted.
    Off,
    /// A choice of the picture's size, console or preset: cyan.
    Choice,
    /// Anything else.
    Plain,
}

/// A line of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    /// A section's name over its rows.
    Heading(String),
    /// A setting: its name, its value and the value's tone, a switch when it is off or on
    /// (`toggle`), its place among its values (from 1) otherwise; `pending`: changed, taking
    /// effect at the next start (a `*` after its name, as Darner marks a changed row); `dim`:
    /// it does nothing as the rest stand, or is fixed elsewhere.
    Setting {
        label: String,
        value: String,
        tone: Tone,
        toggle: Option<bool>,
        place: Option<(usize, usize)>,
        pending: bool,
        dim: bool,
    },
    /// Something the menu does (restart, preload, export...): a button under the list, as
    /// Darner draws its actions, on every tab.
    Action(String),
}

/// The reset question over the box: its title, its text, and the two answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub yes: String,
    pub no: String,
}

/// What the box shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuView {
    pub title: String,
    /// How the box closes and what the keys do, right of the title.
    pub hint: String,
    pub tabs: Vec<String>,
    pub tab: usize,
    /// The tab under the mouse, lit as a desktop tab is on hover.
    pub hover_tab: Option<usize>,
    /// The list's first row as the menu left it (none: from the picked row), and whether the
    /// picked row may be off it (the wheel scrolled the page, not the selection).
    pub top: Option<(usize, bool)>,
    pub rows: Vec<MenuRow>,
    /// Which of `rows` is picked.
    pub picked: usize,
    /// Beside the list: the row picked, what it does, the values it takes (each with whether
    /// it is the current one), and notes (a note's part after a tab is plain help).
    pub about_title: String,
    pub about: String,
    pub values: Vec<(String, bool)>,
    /// The value the cursor is on while one is chosen from the list (Enter opened it).
    pub choosing: Option<usize>,
    pub notes: Vec<String>,
    /// The note at the foot (what a change did, or that a restart is wanted).
    pub note: String,
    /// The build, as the F3 panel names it.
    pub build: String,
    pub question: Option<Question>,
    /// How much of the box's ground the game shows through, in percent.
    pub see: u8,
    /// The text's own scale (1 the reference).
    pub text: f32,
}

/// The box in units: its size, the list (its left and right, the first row's top, a row's
/// height and how many rows show), and the description beside it.
const BOX_W: f32 = 1180.0;
const BOX_H: f32 = 700.0;
const LIST_LEFT: f32 = 24.0;
const LIST_RIGHT: f32 = 760.0;
const LIST_TOP: f32 = 136.0;
const ROW_H: f32 = 44.0;
const ROWS: usize = 11;
/// The rows shown when buttons stand under the list (Darner's nine), the buttons' top and
/// height.
const ROWS_OVER_BUTTONS: usize = 9;
const BUTTONS_TOP: f32 = 548.0;
const BUTTON_H: f32 = 36.0;
const ABOUT_LEFT: f32 = 800.0;
const FOOT_LINE: f32 = 652.0;
/// The middle of the foot's text, and the room between two buttons (across and down).
const FOOT_TEXT: f32 = 674.0;
const BUTTON_GAP: f32 = 10.0;
const REPO: &str = "git.gtahub.st/trustno1/darner";

/// The scale and size of the box for a picture `height` lines high: pixels a unit (1 at 1080
/// lines), and the box's width and height.
fn layout(height: u32) -> (f32, u32, u32) {
    let k = layout_scale(ui_scale(height.max(1))) as f32 / 117.0;
    (k, (BOX_W * k).round() as u32, (BOX_H * k).round() as u32)
}

/// The first row shown of `total` so that `at` shows, with a row of context under it when
/// there is one, `shown` rows at once.
fn first_shown(at: usize, total: usize, shown: usize) -> usize {
    if total <= shown {
        0
    } else {
        (at + 2).saturating_sub(shown).min(total - shown)
    }
}

/// The list's first row: where the menu left it while the picked row is on it (hovering a
/// row, or the wheel, never moves the list), else the least move that shows the picked row.
pub fn list_top(top: Option<(usize, bool)>, at: Option<usize>, total: usize, shown: usize) -> usize {
    let most = total.saturating_sub(shown);
    // A button picked (not in the list): the list stays where it is.
    let Some(at) = at else { return top.map_or(0, |(t, _)| t.min(most)) };
    match top {
        None => first_shown(at, total, shown),
        Some((t, free)) => {
            let t = t.min(most);
            if free || (at >= t && at < t + shown) {
                t
            } else if at < t {
                at
            } else {
                first_shown(at, total, shown)
            }
        }
    }
}

/// How many list rows a box shows: fewer when buttons sit under the list.
pub fn rows_shown(has_buttons: bool) -> usize {
    if has_buttons { ROWS_OVER_BUTTONS } else { ROWS }
}

/// The list as last painted: its tab, first row, rows in all and rows shown.
pub fn painted_list() -> Option<(usize, usize, usize, usize)> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|h| h.list)
}

/// What lies under a point of the box (a click): a tab, a row of [`MenuView::rows`] (and
/// whether on its arrow that steps back), or an answer to the reset question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    Row { row: usize, back: bool },
    Answer(bool),
}

/// Where the parts of the box last painted are, in pixels of the output, and the output's
/// size: what a click is tested against ([`hit_at`]).
#[derive(Clone, Debug, Default, PartialEq)]
struct Hits {
    output: (u32, u32),
    /// The box's place in the output (its upper left corner), as the overlay puts a picture
    /// in the middle.
    at: (u32, u32),
    tabs: Vec<(usize, [u32; 4])>,
    rows: Vec<(usize, [u32; 4], Option<(u32, u32)>)>,
    answers: Vec<(bool, [u32; 4])>,
    /// The list: its tab, first row, rows in all and rows shown ([`painted_list`]).
    list: (usize, usize, usize, usize),
}

static LAST: Mutex<Option<Hits>> = Mutex::new(None);

fn inside(r: [u32; 4], (x, y): (u32, u32)) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}

/// The size of the output the menu was last painted for: what the mouse's place in the window
/// is scaled to. None before the first painting.
pub fn painted_output() -> Option<(u32, u32)> {
    LAST.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|h| h.output)
}

/// What of the box last painted lies at `(x, y)` in the output's pixels.
pub fn hit_at(point: (u32, u32)) -> Option<Hit> {
    LAST.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .hit(point)
}

impl Hits {
    fn hit(&self, (x, y): (u32, u32)) -> Option<Hit> {
        let h = self;
        let at = (x.checked_sub(h.at.0)?, y.checked_sub(h.at.1)?);
        if let Some((yes, _)) = h.answers.iter().find(|(_, r)| inside(*r, at)) {
            return Some(Hit::Answer(*yes));
        }
        if !h.answers.is_empty() {
            // The question takes every click while it stands.
            return None;
        }
        if let Some((tab, _)) = h.tabs.iter().find(|(_, r)| inside(*r, at)) {
            return Some(Hit::Tab(*tab));
        }
        let (row, _, back) = h.rows.iter().find(|(_, r, _)| inside(*r, at))?;
        Some(Hit::Row {
            row: *row,
            back: back.is_some_and(|(l, r)| at.0 >= l && at.0 < r),
        })
    }
}

/// Forgets where the box was (it is closed): no click lands on it.
pub fn forget() {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The colour of a value of `tone`.
fn tone_colour(tone: Tone) -> Rgb {
    match tone {
        Tone::On => theme::MINT,
        Tone::Off => theme::MUTED,
        Tone::Choice => theme::CYAN,
        Tone::Plain => theme::TEXT,
    }
}

/// `text` broken into lines at most `room` pixels wide in `face`: its words, and each Chinese
/// character on its own (Chinese has no spaces between words).
fn wrapped(c: &mut Canvas, text: &str, face: Face, room: i32) -> Vec<String> {
    let wide = |ch: char| {
        ('\u{3000}'..='\u{9fff}').contains(&ch) || ('\u{ff00}'..='\u{ffef}').contains(&ch)
    };
    let mut pieces: Vec<(String, bool)> = Vec::new();
    for word in text.split_whitespace() {
        let mut spaced = true;
        let mut run = String::new();
        for ch in word.chars() {
            if wide(ch) {
                if !run.is_empty() {
                    pieces.push((std::mem::take(&mut run), spaced));
                    spaced = false;
                }
                pieces.push((ch.to_string(), spaced));
                spaced = false;
            } else {
                run.push(ch);
            }
        }
        if !run.is_empty() {
            pieces.push((run, spaced));
        }
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    for (word, spaced) in pieces {
        let tried = match (line.is_empty(), spaced) {
            (true, _) => word.clone(),
            (false, true) => format!("{line} {word}"),
            (false, false) => format!("{line}{word}"),
        };
        if !line.is_empty() && c.text_width(&tried, face) > room {
            lines.push(std::mem::replace(&mut line, word));
        } else {
            line = tried;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
thread_local! {
    /// How many texts [`cut`] shortened on this thread (tests run one a thread).
    static CUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `text` as it is when it is at most `room` pixels wide in `face`, else cut short and ended
/// with "\u{2026}".
fn cut(c: &mut Canvas, text: &str, face: Face, room: i32) -> String {
    if c.text_width(text, face) <= room {
        return text.to_owned();
    }
    #[cfg(test)]
    CUTS.with(|n| n.set(n.get() + 1));
    let mark = c.text_width("\u{2026}", face);
    let mut keep = c.fitted(text, face, room - mark).trim_end();
    loop {
        let shown = format!("{keep}\u{2026}");
        if c.text_width(&shown, face) <= room {
            return shown;
        }
        match keep.char_indices().next_back() {
            Some((at, _)) => keep = keep[..at].trim_end(),
            None => return String::new(),
        }
    }
}

/// Where the buttons of the action rows `buttons` (rows of `v`) go, in units at scale `k`,
/// each as its row, left, top and width: along a line under the list, and on the next line
/// when the line is full. Measured with `c`'s fonts only (any canvas will do).
fn place_buttons(c: &mut Canvas, v: &MenuView, buttons: &[usize], face: Face, k: f32) -> Vec<(usize, f32, f32, f32)> {
    let mut placed = Vec::with_capacity(buttons.len());
    let (mut x, mut y) = (LIST_LEFT + 8.0, BUTTONS_TOP);
    for &i in buttons {
        let MenuRow::Action(text) = &v.rows[i] else {
            continue;
        };
        let bw = c.text_size(text, face).0 as f32 / k + 32.0;
        if x + bw > BOX_W - LIST_LEFT && x > LIST_LEFT + 8.0 {
            (x, y) = (LIST_LEFT + 8.0, y + BUTTON_H + BUTTON_GAP);
        }
        placed.push((i, x, y, bw));
        x += bw + BUTTON_GAP;
    }
    placed
}

/// The box's picture for a picture `height` lines high: its size and the canvas.
fn render(v: &MenuView, height: u32) -> Option<(Canvas, Hits)> {
    let (k, width, box_h) = layout(height);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        [
            (x0 * k).round().max(0.0) as u32,
            (y0 * k).round().max(0.0) as u32,
            (x1 * k).round() as u32,
            (y1 * k).round() as u32,
        ]
    };
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let font = |size: f32, bold: bool| {
        Face::ui(
            ((size * v.text.clamp(0.8, 1.6) * k).round() as u32).max(8),
            bold,
        )
    };
    // The actions' buttons are placed before the box is made: the box is laid out for two
    // lines of them, and a third (13 buttons, longer words, a larger text) would run over
    // the foot's line, so the box grows by each line past the second.
    let buttons: Vec<usize> = (0..v.rows.len())
        .filter(|&i| matches!(v.rows[i], MenuRow::Action(_)))
        .collect();
    let placed = place_buttons(&mut Canvas::new(width, 1)?, v, &buttons, font(15.0, true), k);
    let last_line = placed.iter().map(|b| b.2).fold(BUTTONS_TOP, f32::max);
    let extra = (last_line - BUTTONS_TOP - (BUTTON_H + BUTTON_GAP)).max(0.0);
    let box_h = box_h + (extra * k).round() as u32;
    let mut c = Canvas::new(width, box_h)?;
    let mut hits = Hits::default();
    let (w, h) = (BOX_W, BOX_H + extra);
    let foot_line = FOOT_LINE + extra;
    let foot_text = FOOT_TEXT + extra;
    let hair = p(1.0).max(1.0);
    let pct = ui_scale(height.max(1));

    // The ground: dark, a little more violet to the right, a frame and the gradient on top.
    c.clear(theme::BG);
    c.shade((0.0, 0.0, p(w), p(h)), theme::BG, theme::ROW_HI, 1.0, 1.0);
    c.stroke_border(border(pct), box_h, theme::BORDER);
    c.shade((0.0, 0.0, p(w), p(4.0)), theme::PINK, theme::CYAN, 1.0, 1.0);

    // The title, and how the box closes.
    c.text_mid(
        px(36.0),
        px(44.0),
        &v.title,
        font(32.0, true),
        theme::TEXT,
        false,
    );
    let hint_room = px(w - 36.0) - px(36.0) - c.text_size(&v.title, font(32.0, true)).0 - px(24.0);
    let hint = cut(&mut c, &v.hint, font(15.0, false), hint_room);
    c.text_mid(
        px(w - 36.0),
        px(44.0),
        &hint,
        font(15.0, false),
        theme::MUTED,
        true,
    );

    // The tabs, with Q and E in boxes at either end.
    let (tab_top, tab_bottom) = (78.0, 112.0);
    let tab_mid = px((tab_top + tab_bottom) / 2.0);
    let n = v.tabs.len().max(1);
    let small = font(13.0, true);
    for (x0, key, to) in [
        (30.0, "Q", (v.tab + n - 1) % n),
        (w - 60.0, "E", (v.tab + 1) % n),
    ] {
        hits.tabs
            .push((to, rect(x0, tab_top, x0 + 30.0, tab_bottom)));
        c.round_rect(
            (p(x0), p(tab_top + 6.0), p(x0 + 30.0), p(tab_bottom - 6.0)),
            p(5.0),
            theme::LABEL,
            theme::LABEL,
            0.9,
            None,
        );
        let kw = c.text_size(key, small).0;
        c.text_mid(
            px(x0 + 15.0) - kw / 2,
            tab_mid,
            key,
            small,
            theme::BG,
            false,
        );
    }
    let (first, last) = (70.0, w - 70.0);
    // Each tab as wide as its name and a margin, the room left shared out; the
    // face a step smaller while the names do not fit (Darner's ten tabs keep
    // their whole names), and a name cut only at the smallest step.
    const TAB_MARGIN: f32 = 18.0;
    let mut size: f32 = if n > 10 { 13.0 } else { 15.0 };
    let (face, mut widths) = loop {
        let face = font(size, true);
        let widths: Vec<f32> = v.tabs.iter().map(|t| c.text_size(t, face).0 as f32 / k + TAB_MARGIN).collect();
        if widths.iter().sum::<f32>() <= last - first || size <= 11.0 {
            break (face, widths);
        }
        size -= 1.0;
    };
    let total: f32 = widths.iter().sum();
    if total <= last - first {
        let more = (last - first - total) / n as f32;
        widths.iter_mut().for_each(|w| *w += more);
    } else {
        widths.iter_mut().for_each(|w| *w *= (last - first) / total);
    }
    let mut x = first;
    for (i, name) in v.tabs.iter().enumerate() {
        let (x0, x1) = (x, x + widths[i]);
        x = x1;
        hits.tabs.push((i, rect(x0, tab_top, x1, tab_bottom)));
        let name = cut(&mut c, name, face, px(x1 - x0 - 8.0));
        let tw = c.text_size(&name, face).0;
        let centre = px((x0 + x1) / 2.0) - tw / 2;
        if i == v.tab {
            c.round_rect(
                (p(x0 + 2.0), p(tab_top), p(x1 - 2.0), p(tab_bottom)),
                p(7.0),
                theme::PINK,
                theme::CYAN,
                1.0,
                None,
            );
            c.text_mid(centre, tab_mid, &name, face, theme::BG, false);
        } else {
            let fill = if v.hover_tab == Some(i) { theme::TEXT } else { theme::LABEL };
            c.text_mid(centre, tab_mid, &name, face, fill, false);
            if i + 1 < n && i + 1 != v.tab {
                c.shade(
                    (
                        p(x1) - hair / 2.0,
                        p(tab_top + 9.0),
                        p(x1) + hair / 2.0,
                        p(tab_bottom - 9.0),
                    ),
                    theme::MUTED,
                    theme::MUTED,
                    0.6,
                    0.6,
                );
            }
        }
    }
    c.shade(
        (p(LIST_LEFT), p(124.0), p(w - LIST_LEFT), p(124.0) + hair),
        theme::PINK,
        theme::CYAN,
        0.8,
        0.8,
    );

    // The list: the rows, without the actions (buttons under it).
    let listed: Vec<usize> = (0..v.rows.len())
        .filter(|&i| !matches!(v.rows[i], MenuRow::Action(_)))
        .collect();
    let shown = if buttons.is_empty() {
        ROWS
    } else {
        ROWS_OVER_BUTTONS
    };
    let total = listed.len();
    let picked_at = listed.iter().position(|&i| i == v.picked);
    let top_row = list_top(v.top, picked_at, total, shown);
    hits.list = (v.tab, top_row, total, shown);
    for (slot, (i, row)) in listed
        .iter()
        .map(|&i| (i, &v.rows[i]))
        .skip(top_row)
        .take(shown)
        .enumerate()
    {
        let top = LIST_TOP + slot as f32 * ROW_H;
        let mid = px(top + ROW_H / 2.0);
        let picked = v.picked == i;
        let (label, value, tone, toggle, place, pending, dim) = match row {
            MenuRow::Heading(name) => {
                // A section: its name small and muted, a hairline under it.
                let face = font(14.0, true);
                c.text_mid(
                    px(LIST_LEFT + 16.0),
                    px(top + ROW_H / 2.0 + 6.0),
                    name,
                    face,
                    theme::MUTED,
                    false,
                );
                c.shade(
                    (
                        p(LIST_LEFT),
                        p(top + ROW_H) - hair,
                        p(LIST_RIGHT),
                        p(top + ROW_H),
                    ),
                    theme::PINK,
                    theme::BORDER,
                    0.5,
                    0.9,
                );
                continue;
            }
            MenuRow::Setting {
                label,
                value,
                tone,
                toggle,
                place,
                pending,
                dim,
            } => (label, value, *tone, *toggle, *place, *pending, *dim),
            MenuRow::Action(_) => continue,
        };
        if picked {
            c.shade(
                (
                    p(LIST_LEFT),
                    p(top + 1.0),
                    p(LIST_RIGHT),
                    p(top + ROW_H - 1.0),
                ),
                theme::PINK,
                theme::CYAN,
                0.5,
                0.06,
            );
            c.shade(
                (
                    p(LIST_LEFT),
                    p(top + 1.0),
                    p(LIST_LEFT + 4.0),
                    p(top + ROW_H - 1.0),
                ),
                theme::PINK,
                theme::PINK,
                1.0,
                1.0,
            );
        } else {
            c.shade(
                (
                    p(LIST_LEFT),
                    p(top + ROW_H) - hair,
                    p(LIST_RIGHT),
                    p(top + ROW_H),
                ),
                theme::BORDER,
                theme::BORDER,
                0.9,
                0.9,
            );
        }
        let ink = if dim {
            theme::MUTED
        } else if picked {
            theme::TEXT
        } else {
            theme::LABEL
        };
        let face = font(19.0, picked);
        let colour = if dim { theme::MUTED } else { tone_colour(tone) };
        let label_x = px(LIST_LEFT + 16.0);
        let right = LIST_RIGHT - 16.0;
        let mut back = None;
        let value_left = match toggle {
            Some(on) => {
                let (x0, x1) = (right - 48.0, right);
                let (t0, t1) = (top + ROW_H / 2.0 - 12.0, top + ROW_H / 2.0 + 12.0);
                if on {
                    c.round_rect(
                        (p(x0), p(t0), p(x1), p(t1)),
                        p(12.0),
                        theme::PINK,
                        theme::CYAN,
                        1.0,
                        None,
                    );
                    c.round_rect(
                        (p(x1 - 21.0), p(t0 + 3.0), p(x1 - 3.0), p(t1 - 3.0)),
                        p(9.0),
                        theme::TEXT,
                        theme::TEXT,
                        1.0,
                        None,
                    );
                } else {
                    c.round_rect(
                        (p(x0), p(t0), p(x1), p(t1)),
                        p(12.0),
                        theme::MUTED,
                        theme::MUTED,
                        0.2,
                        None,
                    );
                    c.round_rect(
                        (p(x0), p(t0), p(x1), p(t1)),
                        p(12.0),
                        theme::MUTED,
                        theme::MUTED,
                        1.0,
                        Some(p(1.5)),
                    );
                    c.round_rect(
                        (p(x0 + 4.0), p(t0 + 4.0), p(x0 + 20.0), p(t1 - 4.0)),
                        p(8.0),
                        theme::MUTED,
                        theme::MUTED,
                        1.0,
                        None,
                    );
                }
                px(x0 - 14.0) - c.text_mid(px(x0 - 14.0), mid, value, face, colour, true)
            }
            None => {
                c.text_mid(px(right), mid, ">", face, colour, true);
                c.text_mid(px(right - 26.0), mid, "<", face, colour, true);
                back = Some(((p(right - 40.0)) as u32, (p(right - 14.0)) as u32));
                let mut end = px(right - 48.0);
                if let Some((at, of)) = place {
                    let count = format!("{at}/{of}");
                    end -= c.text_mid(
                        end,
                        mid,
                        &count,
                        font(13.0, false),
                        if picked { theme::LABEL } else { theme::MUTED },
                        true,
                    ) + px(12.0);
                }
                let shown = cut(&mut c, value, face, px(330.0));
                end - c.text_mid(end, mid, &shown, face, colour, true)
            }
        };
        let room = value_left - px(16.0) - label_x;
        let name = if pending {
            format!("{label} *")
        } else {
            label.clone()
        };
        let name = cut(&mut c, &name, face, room);
        c.text_mid(label_x, mid, &name, face, ink, false);
        hits.rows
            .push((i, rect(LIST_LEFT, top, LIST_RIGHT, top + ROW_H), back));
    }
    // A scroll bar when not every row fits.
    if total > shown {
        let (top, height) = (LIST_TOP, shown as f32 * ROW_H);
        c.round_rect(
            (
                p(LIST_RIGHT + 6.0),
                p(top),
                p(LIST_RIGHT + 9.0),
                p(top + height),
            ),
            p(1.5),
            theme::BORDER,
            theme::BORDER,
            1.0,
            None,
        );
        let part = height * shown as f32 / total as f32;
        let at = top + height * top_row as f32 / total as f32;
        c.round_rect(
            (
                p(LIST_RIGHT + 5.0),
                p(at),
                p(LIST_RIGHT + 10.0),
                p(at + part),
            ),
            p(2.5),
            theme::PINK,
            theme::CYAN,
            1.0,
            None,
        );
    }

    // The actions, as buttons under the list, where `place_buttons` put them.
    let face = font(15.0, true);
    for &(i, x, y, bw) in &placed {
        let MenuRow::Action(text) = &v.rows[i] else {
            continue;
        };
        let (x0, x1, y0, y1) = (x, x + bw, y, y + BUTTON_H);
        let mid = px(y + BUTTON_H / 2.0);
        if v.picked == i {
            c.round_rect(
                (p(x0), p(y0), p(x1), p(y1)),
                p(BUTTON_H / 2.0),
                theme::PINK,
                theme::CYAN,
                1.0,
                None,
            );
            c.text_mid(px(x0 + 16.0), mid, text, face, theme::BG, false);
        } else {
            c.round_rect(
                (p(x0), p(y0), p(x1), p(y1)),
                p(BUTTON_H / 2.0),
                theme::TEXT,
                theme::TEXT,
                0.9,
                Some(p(1.5)),
            );
            c.text_mid(px(x0 + 16.0), mid, text, face, theme::TEXT, false);
        }
        hits.rows.push((i, rect(x0, y0, x1, y1), None));
    }

    // Beside the list: what the row picked is and does.
    let right = px(w - 36.0);
    let left = px(ABOUT_LEFT);
    // The description stops above the buttons.
    let floor = if buttons.is_empty() {
        px(foot_line - 10.0)
    } else {
        px(BUTTONS_TOP - 8.0)
    };
    let head = font(23.0, true);
    let mut top = px(140.0);
    for line in wrapped(&mut c, &v.about_title, head, right - left) {
        let lh = c.text_size(&line, head).1;
        if top + lh > floor {
            break;
        }
        c.text_mid(left, top + lh / 2, &line, head, theme::TEXT, false);
        top += lh;
    }
    top += px(8.0);
    c.shade(
        (left as f32, top as f32, right as f32, top as f32 + hair),
        theme::PINK,
        theme::CYAN,
        0.9,
        0.9,
    );
    top += px(14.0);
    let body = font(17.0, false);
    let say = |c: &mut Canvas, top: &mut i32, text: &str, face: Face, colour: Rgb, gap: i32| {
        for line in wrapped(c, text, face, right - left) {
            let lh = c.text_size(&line, face).1;
            if *top + lh > floor {
                return;
            }
            c.text_mid(left, *top + lh / 2, &line, face, colour, false);
            *top += lh + px(2.0);
        }
        *top += gap;
    };
    say(&mut c, &mut top, &v.about, body, theme::LABEL, px(10.0));
    // The notes: the pink part, and after a tab plain help in the label's colour.
    for note in &v.notes {
        let (lead, plain) = note.split_once('\t').unwrap_or((note, ""));
        if !lead.trim().is_empty() {
            say(&mut c, &mut top, lead, body, theme::AMBER, px(2.0));
        }
        if !plain.trim().is_empty() {
            say(&mut c, &mut top, plain, body, theme::CYAN, px(2.0));
        }
    }
    top += px(8.0);
    // The values the row takes, the current one (or the one being chosen) marked.
    if v.values.len() >= 2 {
        let step = c.text_size("0", body).1 + px(2.0);
        let fit = (((floor - top) / step.max(1)).max(0) as usize).min(v.values.len());
        let marked = v
            .choosing
            .unwrap_or_else(|| v.values.iter().position(|(_, now)| *now).unwrap_or(0));
        if fit > 0 {
            let first = marked.saturating_sub(fit / 2).min(v.values.len() - fit);
            for (n, (value, current)) in v.values[first..first + fit].iter().enumerate() {
                let index = first + n;
                let chosen = v.choosing == Some(index);
                let face = if *current || chosen {
                    font(17.0, true)
                } else {
                    body
                };
                let lh = c.text_size(value, face).1;
                let line = top + n as i32 * step;
                if chosen {
                    c.shade(
                        (left as f32, line as f32, right as f32, (line + lh) as f32),
                        theme::PINK,
                        theme::CYAN,
                        0.45,
                        0.06,
                    );
                }
                if *current {
                    c.shade(
                        (
                            left as f32,
                            line as f32,
                            (left + px(4.0)) as f32,
                            (line + lh) as f32,
                        ),
                        theme::PINK,
                        theme::PINK,
                        1.0,
                        1.0,
                    );
                }
                let shown = cut(&mut c, value, face, right - left - px(14.0));
                c.text_mid(
                    left + px(14.0),
                    line + lh / 2,
                    &shown,
                    face,
                    if *current || chosen {
                        theme::TEXT
                    } else {
                        theme::LABEL
                    },
                    false,
                );
            }
        }
    }

    // The note, and where this build comes from.
    let foot = font(14.0, false);
    c.shade(
        (
            p(LIST_LEFT),
            p(foot_line),
            p(w - LIST_LEFT),
            p(foot_line) + hair,
        ),
        theme::BORDER,
        theme::BORDER,
        1.0,
        1.0,
    );
    let link_w = c.text_mid(px(w - 36.0), px(foot_text), REPO, foot, theme::MUTED, true);
    let build = format!("darner {}", v.build);
    let link_w = link_w
        + px(18.0)
        + c.text_mid(
            px(w - 36.0) - link_w - px(18.0),
            px(foot_text),
            &build,
            foot,
            theme::LABEL,
            true,
        );
    let note = cut(&mut c, &v.note, foot, px(w - 72.0) - link_w - px(24.0));
    c.text_mid(px(36.0), px(foot_text), &note, foot, theme::AMBER, false);

    // The reset question over the middle of the box.
    if let Some(q) = &v.question {
        let (x0, y0, x1, y1) = (
            w / 2.0 - 300.0,
            h / 2.0 - 110.0,
            w / 2.0 + 300.0,
            h / 2.0 + 110.0,
        );
        c.round_rect(
            (p(x0), p(y0), p(x1), p(y1)),
            p(12.0),
            theme::BG,
            theme::ROW_HI,
            1.0,
            None,
        );
        c.round_rect(
            (p(x0), p(y0), p(x1), p(y1)),
            p(12.0),
            theme::PINK,
            theme::CYAN,
            1.0,
            Some(p(2.0)),
        );
        c.text_mid(
            px(x0 + 28.0),
            px(y0 + 40.0),
            &q.title,
            font(23.0, true),
            theme::TEXT,
            false,
        );
        let mut at = px(y0 + 70.0);
        for line in wrapped(&mut c, &q.text, body, px(x1 - x0 - 56.0)) {
            let lh = c.text_size(&line, body).1;
            c.text_mid(px(x0 + 28.0), at + lh / 2, &line, body, theme::LABEL, false);
            at += lh + px(2.0);
        }
        let face = font(15.0, true);
        let mut x = x1 - 28.0;
        for (word, filled) in [(&q.no, false), (&q.yes, true)] {
            let bw = c.text_size(word, face).0 as f32 / k + 32.0;
            let (bx0, by0, by1) = (x - bw, y1 - 64.0, y1 - 28.0);
            let mid = px((by0 + by1) / 2.0);
            hits.answers.push((filled, rect(bx0, by0, x, by1)));
            if filled {
                c.round_rect(
                    (p(bx0), p(by0), p(x), p(by1)),
                    p(18.0),
                    theme::PINK,
                    theme::CYAN,
                    1.0,
                    None,
                );
                c.text_mid(px(bx0 + 16.0), mid, word, face, theme::BG, false);
            } else {
                c.round_rect(
                    (p(bx0), p(by0), p(x), p(by1)),
                    p(18.0),
                    theme::LABEL,
                    theme::LABEL,
                    0.9,
                    Some(p(1.5)),
                );
                c.text_mid(px(bx0 + 16.0), mid, word, face, theme::LABEL, false);
            }
            x = bx0 - 12.0;
        }
    }
    Some((c, hits))
}

/// Whether a pixel is the box's ground (its dark gradient), which the game may show through.
fn ground(r: u8, g: u8, b: u8) -> bool {
    let near = |a: u8, lo: u8, hi: u8| (lo.saturating_sub(3)..=hi.saturating_add(3)).contains(&a);
    near(r, theme::BG.0, theme::ROW_HI.0)
        && near(g, theme::BG.1, theme::ROW_HI.1)
        && near(b, theme::BG.2, theme::ROW_HI.2)
}

/// The menu painted for an output `width` x `height` as the overlay takes a painted picture:
/// its size and RGBA pixels, the ground `v.see` percent see-through; none if it does not fit.
pub fn paint(v: &MenuView, width: u32, height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    paint_scaled(v, (width, height), height)
}

/// [`paint`], the box laid out as for a picture `scale` lines high.
fn paint_scaled(
    v: &MenuView,
    (width, height): (u32, u32),
    scale: u32,
) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let (c, mut hits) = render(v, scale)?;
    if c.width > width.max(1) || c.height > height.max(1) {
        // A picture smaller than the box (a small window): the box at the scale it fits.
        let fits = (scale as f32 * width as f32 / c.width as f32)
            .min(scale as f32 * height as f32 / c.height as f32) as u32;
        if fits < 200 || fits >= scale {
            return None;
        }
        return paint_scaled(v, (width, height), fits);
    }
    let ground_alpha = ((100 - u32::from(v.see.min(100))) * 255 / 100) as u8;
    let mut px = c.rgba(theme::BG, 0xFF);
    if ground_alpha < 0xFF {
        for p in &mut px {
            if ground(p[0], p[1], p[2]) {
                p[3] = ground_alpha;
            }
        }
    }
    // Where the overlay puts it: in the middle of the output.
    hits.output = (width, height);
    hits.at = ((width - c.width) / 2, (height - c.height) / 2);
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(hits);
    Some((c.width, c.height, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings menu first paints the box at 1280x720 to learn whether it can
    /// be painted (`darner-hle` `look::show`): that must fit, and a picture under
    /// 200 lines must not (it would always fall back to the classic panel).
    #[test]
    fn darners_ten_tab_names_are_drawn_whole() {
        let mut v = view();
        v.tabs = ["PICTURE", "SCREEN EFFECTS", "LIGHTING", "MEMORY", "FRAME GENERATION", "DISPLAY AND INFO", "STATS PANEL (F3)", "CONTROLS", "TOOLS", "ADVANCED (FOR TESTS)"]
            .map(String::from)
            .to_vec();
        let before = CUTS.with(|n| n.get());
        assert!(paint(&v, 2560, 1440).is_some());
        assert_eq!(CUTS.with(|n| n.get()), before, "a text was cut");
    }

    #[test]
    fn the_box_paints_at_1280x720_and_not_at_320x180() {
        assert!(paint(&view(), 1280, 720).is_some());
        assert!(paint(&view(), 320, 180).is_none());
    }

    fn view() -> MenuView {
        let setting = |label: &str, value: &str, toggle: Option<bool>| MenuRow::Setting {
            label: label.into(),
            value: value.into(),
            tone: if toggle == Some(true) {
                Tone::On
            } else {
                Tone::Plain
            },
            toggle,
            place: toggle.is_none().then_some((2, 5)),
            pending: false,
            dim: false,
        };
        let mut rows = vec![MenuRow::Heading("OUTPUT".into())];
        rows.extend((0..20).map(|i| {
            setting(
                &format!("Row {i}"),
                "Value",
                (i % 2 == 0).then_some(i % 4 == 0),
            )
        }));
        MenuView {
            hover_tab: None,
            top: None,
            title: "Settings".into(),
            hint: "F1 closes".into(),
            tabs: ["Picture", "Effects", "Lighting", "Memory", "Frame gen", "Display", "Stats", "Controls", "Tools"].map(String::from).to_vec(),
            tab: 0,
            rows,
            picked: 3,
            about_title: "Row 2".into(),
            about: "What the row does, in a sentence long enough to wrap onto a second line of the description.".into(),
            values: vec![("Off".into(), false), ("On".into(), true)],
            choosing: None,
            notes: vec!["Takes effect at the next start\tThis run: off".into()],
            note: String::new(),
            build: "dev".into(),
            question: None,
            see: 0,
            text: 1.0,
        }
    }

    /// F1's thirteen buttons need three lines; the box was laid out for two, so the third ran
    /// over the foot's line (a grey line through its buttons). The box grows by the line.
    #[test]
    fn a_third_line_of_buttons_grows_the_box_and_stays_above_the_foot() {
        let plain = view();
        let (c, _) = render(&plain, 1080).expect("painted");
        let k = c.width as f32 / BOX_W;
        assert_eq!(c.height, (BOX_H * k).round() as u32, "no buttons: the box as laid out");

        let mut v = view();
        let first = v.rows.len();
        for name in [
            "EXPORT SETTINGS", "IMPORT SETTINGS", "PRELOAD SHADERS", "CLEAR SHADER CACHE",
            "RESET ALL TO PLAY DEFAULTS", "EXPORT SAVE (TO SAVES IN THE GAME FOLDER)",
            "IMPORT SAVE (PICK FROM SAVES)", "AUTO-DETECT: RUN AGAIN", "ZIP LOGS FOR A BUG REPORT",
            "CLOSE", "SAVE AND CLOSE GAME", "SAVE AND RESTART NOW", "SAVE FOR NEXT START",
        ] {
            v.rows.push(MenuRow::Action(name.into()));
        }
        let (c, h) = render(&v, 1080).expect("painted");
        let lowest = h.rows.iter().filter(|r| r.0 >= first).map(|r| r.1[3]).max().expect("buttons");
        let foot = c.height as f32 - (BOX_H - FOOT_LINE) * k;
        assert!(c.height > (BOX_H * k).round() as u32, "the box grew");
        assert!((lowest as f32) < foot, "the last button ({lowest}) ends above the foot's line ({foot})");
    }

    #[test]
    fn the_box_is_painted_at_the_pictures_scale() {
        let (w, h, px) = paint(&view(), 1920, 1080).expect("painted");
        assert_eq!((w, h), (1180, 700));
        assert_eq!(px.len(), (w * h) as usize);
        assert!(px.iter().all(|p| p[3] == 255), "solid by default");
        let (w2, h2, _) = paint(&view(), 2560, 1440).expect("painted");
        assert!(w2 > w && h2 > h);
    }

    #[test]
    fn a_small_picture_gets_a_smaller_box_or_none() {
        let (w, h, _) = paint(&view(), 1280, 720).expect("painted");
        assert!(w <= 1280 && h <= 720);
        assert!(paint(&view(), 100, 60).is_none());
    }

    #[test]
    fn the_ground_is_see_through_as_asked_and_the_text_is_not() {
        let mut v = view();
        v.see = 50;
        let (_, _, px) = paint(&v, 1920, 1080).expect("painted");
        assert!(px.iter().any(|p| p[3] < 255) && px.iter().any(|p| p[3] == 255));
    }

    #[test]
    fn the_row_picked_stays_in_the_list() {
        assert_eq!(first_shown(0, 30, ROWS), 0);
        assert_eq!(first_shown(9, 30, ROWS), 0);
        assert_eq!(first_shown(10, 30, ROWS), 1);
        assert_eq!(first_shown(29, 30, ROWS), 19);
        assert_eq!(first_shown(5, 8, ROWS), 0);
        assert_eq!(first_shown(8, 30, ROWS_OVER_BUTTONS), 1);
        // Left where it was while the picked row is on it; the wheel's page keeps it off.
        assert_eq!(list_top(Some((0, false)), Some(9), 30, 10), 0, "hover on the last row shown");
        assert_eq!(list_top(Some((5, false)), Some(15), 30, 10), 7, "a key past the bottom");
        assert_eq!(list_top(Some((5, false)), Some(3), 30, 10), 3, "a key above the top");
        assert_eq!(list_top(Some((12, true)), Some(0), 30, 10), 12, "the wheel's page");
        assert_eq!(list_top(Some((40, true)), Some(0), 30, 10), 20, "never past the end");
        assert_eq!(list_top(Some((12, false)), None, 30, 10), 12, "a button picked: the list stays");
    }

    #[test]
    fn clicks_find_the_tab_the_row_its_back_arrow_and_the_buttons() {
        let mut v = view();
        v.rows.push(MenuRow::Action("Restart now".into()));
        v.rows.push(MenuRow::Setting {
            label: "Pick".into(),
            value: "A".into(),
            tone: Tone::Plain,
            toggle: None,
            place: Some((1, 3)),
            pending: false,
            dim: false,
        });
        let button = v.rows.len() - 2;
        let chooser = v.rows.len() - 1;
        v.picked = chooser;
        // Units are pixels at 1080 lines (the 1180 x 700 box), the box at (370, 190).
        let (_, mut h) = render(&v, 1080).expect("painted");
        h.at = (370, 190);
        let at = |x: u32, y: u32| h.hit((370 + x, 190 + y));
        assert_eq!(at(45, 95), Some(Hit::Tab(v.tabs.len() - 1)), "Q turns back");
        assert_eq!(at(1135, 95), Some(Hit::Tab(1)), "E turns on");
        assert_eq!(at(130, 95), Some(Hit::Tab(0)));
        assert_eq!(
            at(60, 560),
            Some(Hit::Row {
                row: button,
                back: false
            })
        );
        // The picked row is the last of the list, shown in the last of nine slots.
        let y = 136 + 8 * 44 + 20;
        assert_eq!(
            at(300, y),
            Some(Hit::Row {
                row: chooser,
                back: false
            })
        );
        assert_eq!(
            at(LIST_RIGHT as u32 - 40, y),
            Some(Hit::Row {
                row: chooser,
                back: true
            })
        );
        assert_eq!(h.hit((1, 1)), None);
        let mut q = v.clone();
        q.question = Some(Question {
            title: "Reset?".into(),
            text: "t".into(),
            yes: "Yes".into(),
            no: "No".into(),
        });
        let (_, mut hq) = render(&q, 1080).expect("painted");
        hq.at = (370, 190);
        assert_eq!(
            hq.hit((370 + 130, 190 + 95)),
            None,
            "the question takes every click"
        );
        assert_eq!(hq.answers.len(), 2);
        let (yes, r) = hq.answers[1];
        assert!(yes);
        assert_eq!(
            hq.hit((370 + r[0] + 2, 190 + r[1] + 2)),
            Some(Hit::Answer(true))
        );
    }
}

/// `DARNER_MENU_PICTURE_OUT=<file.ppm> cargo test -- --ignored menu_picture`: the box to look at.
#[cfg(test)]
#[test]
#[ignore]
fn menu_picture() {
    let Ok(out) = std::env::var("DARNER_MENU_PICTURE_OUT") else {
        return;
    };
    let mut v = tests_view();
    v.note = "Saved".into();
    let (w, h, px) = paint(&v, 1920, 1080).expect("painted");
    let mut bytes = format!("P6\n{w} {h}\n255\n").into_bytes();
    bytes.extend(px.iter().flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(out, bytes).expect("written");
}

#[cfg(test)]
fn tests_view() -> MenuView {
    let row = |label: &str,
               value: &str,
               tone: Tone,
               toggle: Option<bool>,
               place: Option<(usize, usize)>| MenuRow::Setting {
        label: label.into(),
        value: value.into(),
        tone,
        toggle,
        place,
        pending: false,
        dim: false,
    };
    MenuView {
        hover_tab: None,
        top: None,
        title: "SETTINGS".into(),
        hint: "F1 closes  Q/E tabs  Enter list  X default".into(),
        tabs: ["PICTURE", "SCREEN EFFECTS", "LIGHTING", "MEMORY", "FRAME GENERATION", "DISPLAY AND INFO", "STATS PANEL (F3)", "CONTROLS", "TOOLS", "ADVANCED (FOR TESTS)"]
            .map(String::from)
            .to_vec(),
        tab: 0,
        rows: vec![
            MenuRow::Heading("OUTPUT".into()),
            row("Console", "Xbox Series X", Tone::Choice, None, Some((1, 2))),
            row("Resolution", "2560x1440", Tone::Choice, None, Some((3, 6))),
            row("Frame-rate cap", "Unlocked", Tone::Plain, None, Some((22, 22))),
            row("Reflex", "On", Tone::On, Some(true), None),
            MenuRow::Heading("UPSCALER".into()),
            row("Upscaler", "Default", Tone::Off, None, Some((1, 4))),
            row("Upscaler mode", "DLAA", Tone::Plain, None, Some((2, 6))),
            row("Sharpening", "Off", Tone::Off, Some(false), None),
            MenuRow::Action("PRELOAD SHADERS".into()),
            MenuRow::Action("CLEAR SHADER CACHE".into()),
            MenuRow::Action("RESTART GAME".into()),
            MenuRow::Action("EXPORT SETTINGS".into()),
            MenuRow::Action("IMPORT SETTINGS".into()),
        ],
        picked: 2,
        about_title: "RESOLUTION".into(),
        about: "Output size the title renders at: its window, its back buffers and the targets sized from the output.".into(),
        values: ["Default", "3840x2160", "2560x1440", "1920x1080", "1280x720"].iter().enumerate().map(|(i, s)| (s.to_string(), i == 2)).collect(),
        choosing: None,
        notes: vec!["Takes effect at the next start\tThis run: 2560x1440".into()],
        note: String::new(),
        build: "v2026.12.09.02".into(),
        question: None,
        see: 0,
        text: 1.0,
    }
}
