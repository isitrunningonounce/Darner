//! Which looks the title lays over its picture, for the log.
//!
//! The title keeps [`KINDS`] numbers for how a place, an hour and a weather look, and lays "modifiers" over them: lists of a few of those numbers, each
//! with a strength that comes and goes. The yellow of a hot day is one of them, but not the only one that warms the picture (issue 1403), and nothing says
//! which. So the log names each when it comes, by the title's number for it, with the colour temperatures it sets. Nothing is changed.
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Puts a look on the list of this frame: what it is, how strong, and where in the order.
const LAY: usize = 0x052a_9890;
const ENTRY: [u8; 12] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8, 0x29, 0x74, 0x24, 0x20];
/// The title's table of all looks, by number: where it is, and how many (16 bits).
const TABLE: usize = 0x0ab4_6948;
const IN_TABLE: usize = 0x0ab4_6950;
/// How many numbers there are.
const KINDS: u32 = 1407;
/// Those that are colour temperatures in kelvin; 6500 changes nothing.
const WARMTHS: [u32; 9] = [0x431, 0x433, 0x43b, 0x43d, 0x43e, 0x440, 0x441, 0x443, 0x437];
/// Weaker than this nobody sees it.
const SEEN: f32 = 0.01;
/// Not laid for this long: it was gone.
const GONE: Duration = Duration::from_secs(1);
/// So often each is named, and so many lines there are at the most.
const TIMES: u32 = 4;
const LINES: u32 = 200;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
static SEEN_SO_FAR: Mutex<Seen> = Mutex::new(Seen { looks: Vec::new(), lines: 0 });

struct Look {
    at: usize,
    last: Instant,
    told: u32,
}

struct Seen {
    looks: Vec<Look>,
    lines: u32,
}

impl Seen {
    /// The look at `at` is laid with `strength`; whether that is to be told.
    fn comes(&mut self, at: usize, strength: f32, now: Instant) -> bool {
        // (Written so that a strength that is no number is none.)
        if !(strength >= SEEN) {
            return false;
        }
        let new = match self.looks.iter_mut().find(|l| l.at == at) {
            Some(l) => {
                let was = std::mem::replace(&mut l.last, now);
                let new = now.saturating_duration_since(was) >= GONE && l.told < TIMES;
                l.told += u32::from(new);
                new
            }
            None => {
                self.looks.push(Look { at, last: now, told: 1 });
                true
            }
        };
        let tell = new && self.lines < LINES;
        self.lines += u32::from(tell);
        tell
    }
}

/// A line of the title's table.
#[repr(C)]
struct Named {
    number: u32,
    look: *const u8,
}

/// The title's number for a look; nought: it is not in the table.
fn number_of(table: &[Named], look: *const u8) -> u32 {
    table.iter().find(|n| n.look == look).map_or(0, |n| n.number)
}

/// One number a look sets: which, and between what.
#[repr(C)]
#[derive(Clone, Copy)]
struct Sets {
    kind: u32,
    value: f32,
    other: f32,
}

/// The colour temperatures among `sets`, as text.
fn warmths(sets: &[Sets]) -> String {
    let all: Vec<String> = sets.iter().filter(|s| WARMTHS.contains(&s.kind)).map(|s| format!("{:#x} = {:.0} ({:.0})", s.kind, s.value, s.other)).collect();
    if all.is_empty() { "no colour temperature".into() } else { format!("colour temperatures {}", all.join(", ")) }
}

extern "system" fn lay(look: *const u8, strength: f32, order: i32) {
    if !look.is_null() {
        let tell = SEEN_SO_FAR.try_lock().is_ok_and(|mut s| s.comes(look as usize, strength, Instant::now()));
        if tell {
            let base = BASE.load(Relaxed);
            // SAFETY: the title reads the look's fields right after this itself, and its numbers in the same frame; its table is what it found the look in.
            let (count, sets, table, named) = unsafe {
                (
                    look.add(4).cast::<u32>().read(),
                    look.add(8).cast::<*const Sets>().read(),
                    ((base + TABLE) as *const *const Named).read(),
                    ((base + IN_TABLE) as *const u16).read(),
                )
            };
            // SAFETY: as above.
            let number = if table.is_null() { 0 } else { number_of(unsafe { std::slice::from_raw_parts(table, named.into()) }, look) };
            let sets = if sets.is_null() || count > KINDS {
                &[][..]
            } else {
                // SAFETY: as above; so many the title goes through.
                unsafe { std::slice::from_raw_parts(sets, count as usize) }
            };
            tracing::info!("the engine: look {number:#010x} comes, strength {strength:.2}: {count} numbers, {}", warmths(sets));
        }
    }
    // SAFETY: the title's function, with what it was given.
    unsafe {
        let original: extern "system" fn(*const u8, f32, i32) = std::mem::transmute(ORIGINAL.load(Relaxed));
        original(look, strength, order)
    }
}

/// Where something has changed the place before us, it stays as it is.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    BASE.store(base, Relaxed);
    // SAFETY: by contract; the bytes are whole instructions, and are compared.
    if let Err(e) = unsafe { darner_loader::detour(base + LAY, &ENTRY, &[], lay as extern "system" fn(*const u8, f32, i32) as usize, &ORIGINAL) } {
        tracing::warn!("the engine: the looks at +{LAY:#x} are not told: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_told_when_it_comes_and_not_while_it_stays() {
        let mut s = Seen { looks: Vec::new(), lines: 0 };
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert!(!s.comes(7, 0.0, t), "too weak");
        assert!(!s.comes(7, f32::NAN, t));
        assert!(s.comes(7, 0.02, t));
        assert!(!s.comes(7, 1.0, at(500)), "it stays");
        assert!(s.comes(8, 1.0, at(500)), "another");
        // Gone for a while, and back: a few times only.
        let again = (1..10).filter(|n| s.comes(7, 1.0, at(500 + n * 2000))).count();
        assert_eq!(again as u32, TIMES - 1);
    }

    #[test]
    fn the_log_does_not_fill_up() {
        let mut s = Seen { looks: Vec::new(), lines: 0 };
        let t = Instant::now();
        assert_eq!((0..1000).filter(|&n| s.comes(n, 1.0, t)).count() as u32, LINES);
    }

    #[test]
    fn its_colour_temperatures_are_named() {
        let set = |kind, value| Sets { kind, value, other: 0.0 };
        assert_eq!(warmths(&[set(3, 1.0), set(0x431, 5200.0)]), "colour temperatures 0x431 = 5200 (0)");
        assert_eq!(warmths(&[set(3, 1.0)]), "no colour temperature");
        assert_eq!(size_of::<Sets>(), 12);
    }

    #[test]
    fn a_look_is_named_by_the_titles_table() {
        let looks = [0u8; 3];
        let at = |n: usize| &raw const looks[n];
        let table = [Named { number: 0x11, look: at(0) }, Named { number: 0x22, look: at(1) }];
        assert_eq!((number_of(&table, at(1)), number_of(&table, at(2))), (0x22, 0));
        assert_eq!(size_of::<Named>(), 16);
    }
}
