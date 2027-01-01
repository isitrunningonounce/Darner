//! What the start says about the PC (Darner's "Start-up advice", `advisor.rs`): only what costs frames or ends the game, and only what the player can
//! change. Nothing is changed here.
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

/// The driver keeps little room for programs, and did not let us ask for more.
static LITTLE_ROOM: AtomicBool = AtomicBool::new(false);

/// The driver's profile for this program.
static PROFILE: OnceLock<String> = OnceLock::new();

pub(crate) fn driver_profile(name: String) {
    let _ = PROFILE.set(name);
}

/// The notice names the profile the driver goes by: a player who set the value may have done so in another one. (How much there is stands in the log.)
fn little_room(profile: Option<&str>) -> String {
    let named = profile.map(|name| format!(" in its profile \"{}\"", name.chars().take(24).collect::<String>())).unwrap_or_default();
    format!("Its room for shaders{named} is small. Raise it: F1 > Memory > NVIDIA shader heap.")
}

pub(crate) fn driver_keeps_little_room() {
    LITTLE_ROOM.store(true, Relaxed);
}

/// Windows does not let the game read the driver's profiles.
static CLOSED: AtomicBool = AtomicBool::new(false);

pub(crate) fn driver_profiles_closed() {
    CLOSED.store(true, Relaxed);
}

/// The driver is told to keep none of the programs it compiled on disk: every start takes minutes longer, and the game stutters.
static NO_FILES: AtomicBool = AtomicBool::new(false);

pub(crate) fn driver_keeps_no_files() {
    NO_FILES.store(true, Relaxed);
}

/// Once, when everything is in place.
pub(crate) fn begins() {
    if !crate::rows::advice() {
        return;
    }
    if LITTLE_ROOM.load(Relaxed) {
        crate::panels::notice("Graphics driver", little_room(PROFILE.get().map(String::as_str)));
    }
    if CLOSED.load(Relaxed) {
        crate::panels::notice("Graphics driver", "Its profiles can only be read as administrator here, so its room for shaders is unknown.");
    }
    if NO_FILES.load(Relaxed) {
        crate::panels::notice("Graphics driver", "Its shader cache is off, so every start is slow. Set Shader Cache Size to Driver Default.");
    }
    if let Some((runs, made_for)) = slow_memory() {
        crate::panels::notice("Memory", format!("It runs at {runs} MT/s and is made for {made_for}: XMP or EXPO is off in the BIOS."));
    }
}

/// How long the drive takes, over the lines of the log: a hard disk has to find every read first, and the game asks for hundreds a second. People stay
/// without faces and walls without textures then, and no setting of ours helps.
#[derive(Default)]
struct Drive {
    /// So many slow lines one after the other, with so many reads in so many milliseconds.
    slow: u32,
    reads: u64,
    milliseconds: u64,
    told: bool,
}

impl Drive {
    /// Fewer reads than these say nothing.
    const ENOUGH: u64 = 100;
    /// Milliseconds for each. In 8,692 runs of players the middle is 0.06, and 97 of 100 have less than 1.1; two players had 11 to 18 (one on a hard disk),
    /// and a busy SSD no more than two such lines one after the other.
    const SLOW: u64 = 8;
    const LINES: u32 = 12;

    /// Another line. The mean in milliseconds when it is time to tell the player, once.
    fn line(&mut self, reads: u64, milliseconds: u64) -> Option<u64> {
        if self.told || reads < Self::ENOUGH {
            return None;
        }
        if milliseconds < reads * Self::SLOW {
            (self.slow, self.reads, self.milliseconds) = (0, 0, 0);
            return None;
        }
        self.slow += 1;
        self.reads += reads;
        self.milliseconds += milliseconds;
        self.told = self.slow >= Self::LINES;
        self.told.then(|| self.milliseconds / self.reads)
    }
}

/// What the log is about to say of the game's files.
pub(crate) fn drive_answered(reads: u64, milliseconds: u64) {
    static DRIVE: Mutex<Drive> = Mutex::new(Drive { slow: 0, reads: 0, milliseconds: 0, told: false });
    let Some(mean) = DRIVE.lock().unwrap_or_else(|e| e.into_inner()).line(reads, milliseconds) else { return };
    tracing::warn!("files: the drive the game is on takes {mean} ms for a read, again and again: as a hard disk does, or an SSD with a fault. Models and textures come late, and settings do not help");
    if crate::rows::advice() {
        crate::panels::lasting_notice("The game's drive is too slow", "Models and textures come late, and lower settings do not help. Is it a hard disk? Move the game to an SSD.");
    }
}

/// Half minutes, one after the other, in which the PC held its processor far below its usual clock.
#[derive(Default)]
struct Held {
    slow: u32,
    told: bool,
}

impl Held {
    /// Percent of the usual clock. A laptop that held its processor at a quarter of it gave 16 frames a second, with the card half idle, whatever the
    /// settings; in 3,169 other runs of players no more than one half minute in ten was below this.
    const LOW: f64 = 40.0;
    const LINES: u32 = 4;

    /// Another half minute's mean. True when it is time to tell the player, once.
    fn line(&mut self, percent: f64) -> bool {
        if self.told {
            return false;
        }
        self.slow = if percent < Self::LOW { self.slow + 1 } else { 0 };
        self.told = self.slow >= Self::LINES;
        self.told
    }
}

/// What the log says of the processor's clock, in percent of the usual one.
pub(crate) fn processor_goes(percent: f64) {
    static HELD: Mutex<Held> = Mutex::new(Held { slow: 0, told: false });
    if !HELD.lock().unwrap_or_else(|e| e.into_inner()).line(percent) {
        return;
    }
    tracing::warn!("the PC holds its processor at {percent:.0} % of its usual clock, for two minutes now: for want of power, for its heat, or as a program or a power setting says. Lower graphics settings do not help");
    if crate::rows::advice() {
        crate::panels::lasting_notice("The PC slows its processor down", "Lower settings do not help. Laptop? Use its own charger and keep its vents free. Check its power mode.");
    }
}

/// The PC's memory is slower than it is made for: what it runs at, and what it is made for (million transfers a second).
pub(crate) fn slow_memory() -> Option<(u16, u16)> {
    static SAID: OnceLock<Option<(u16, u16)>> = OnceLock::new();
    *SAID.get_or_init(|| {
        // SAFETY: a question that writes no more than there is room for.
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) } as usize;
        let mut table = vec![0; size.min(4 << 20)];
        // SAFETY: as above.
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, table.as_mut_ptr(), table.len() as u32) } as usize;
        // (Eight bytes about the table come first.)
        slower(table.get(8..size.min(table.len()))?)
    })
}

/// The slowest stick that runs clearly below what it is made for. (System Management BIOS, structures of kind 17.)
fn slower(table: &[u8]) -> Option<(u16, u16)> {
    const STICK: u8 = 17;
    let (mut rest, mut slowest) = (table, None::<(u16, u16)>);
    while let [kind, len, ..] = *rest {
        let len = usize::from(len);
        if len < 4 || len > rest.len() {
            break;
        }
        let word = |at: usize| u16::from_le_bytes([rest[at], rest[at + 1]]);
        if kind == STICK && len >= 0x22 {
            let (size, made_for, runs) = (word(0x0c), word(0x15), word(0x20));
            // (Nought: an empty place; all ones: not known.)
            let known = size != 0 && size != 0xffff && (2400..20000).contains(&made_for) && runs >= 1600;
            if known && runs.saturating_add(200) < made_for && slowest.is_none_or(|(least, _)| runs < least) {
                slowest = Some((runs, made_for));
            }
        }
        // Its texts follow, and two noughts.
        let Some(end) = rest[len..].windows(2).position(|two| two == [0, 0]) else { break };
        rest = &rest[len + end + 2..];
    }
    slowest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stick(size: u16, made_for: u16, runs: u16, texts: &[u8]) -> Vec<u8> {
        let mut s = vec![0; 0x28];
        (s[0], s[1]) = (17, 0x28);
        for (at, value) in [(0x0c, size), (0x15, made_for), (0x20, runs)] {
            s[at..at + 2].copy_from_slice(&u16::to_le_bytes(value));
        }
        [&s, texts, &[0, 0]].concat()
    }

    #[test]
    fn little_room_names_the_profile_the_driver_goes_by() {
        assert_eq!(little_room(Some("Some game")), "Its room for shaders in its profile \"Some game\" is small. Raise it: F1 > Memory > NVIDIA shader heap.");
        assert!(little_room(Some(&"x".repeat(2000))).len() < 120);
        assert_eq!(little_room(None), "Its room for shaders is small. Raise it: F1 > Memory > NVIDIA shader heap.");
    }

    #[test]
    fn a_processor_held_back_is_told_of_once_and_only_after_two_minutes_of_it() {
        let mut held = Held::default();
        // A moment's rest counts for nothing.
        assert!([24.0, 24.0, 24.0, 110.0, 24.0, 24.0, 24.0].iter().all(|&percent| !held.line(percent)));
        assert!(held.line(24.0));
        assert!((0..20).all(|_| !held.line(24.0)));
        // Slow, but not held back like that.
        let mut held = Held::default();
        assert!((0..20).all(|_| !held.line(55.0)));
    }

    #[test]
    fn a_drive_is_called_slow_once_and_only_after_many_slow_lines() {
        let mut drive = Drive::default();
        let slow = |drive: &mut Drive| drive.line(350, 10_900);
        // Loading is over, an SSD has a bad moment, nothing is read: none of it counts.
        for _ in 0..Drive::LINES - 1 {
            assert_eq!(slow(&mut drive), None);
        }
        assert_eq!(drive.line(5_000, 600), None);
        for _ in 0..Drive::LINES - 1 {
            assert_eq!(slow(&mut drive), None);
            assert_eq!(drive.line(3, 900), None, "too few to tell");
        }
        assert_eq!(slow(&mut drive), Some(31));
        assert!((0..100).all(|_| slow(&mut drive).is_none()), "told once");
    }

    #[test]
    fn the_slowest_stick_that_could_be_faster_is_named() {
        let bios = [&[0, 5, 0, 0, 9][..], b"maker\0one", &[0, 0]].concat();
        let all = [bios.clone(), stick(16384, 6000, 4800, b"A1"), stick(16384, 6000, 3600, b""), stick(0, 6000, 1600, b"")].concat();
        assert_eq!(slower(&all), Some((3600, 6000)));
        assert_eq!(slower(&[bios, stick(16384, 3200, 3200, b"A1"), stick(0xffff, 6000, 3200, b"")].concat()), None);
        assert_eq!((slower(&all[..20]), slower(&[17, 2])), (None, None));
    }
}
