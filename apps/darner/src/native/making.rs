//! What the native program needs of the game, made once on the player's PC: `render.pack`, the engine's programs converted
//! (`native/docs/PC_RENDER.md`); and `render.pipelines`, the list of the engine's pipelines, where anybody has one ([`list`]).
//!
//! **Who makes one fills in its [`Step`]**: `make` gets a [`Task`], reads the game's files, writes the whole file to `task.out`, and says through
//! `task.tell` how far it is. It may be ended at any moment (the window's buttons end the process). What it writes to `task.work` stays there for the
//! next start to go on from; the folder is this step's, version's and game's alone, and goes when the file is whole. Everything else is done here: the
//! file gets its name only when it is whole, with a note beside it (`<file>.from`) of which game and which version of the step it was made from.
//! Where the native program finds that a file came to harm on the disk since, it puts `<file>.damaged` beside it, and the file counts as missing.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::preload_ui::{STEPS_DONE, step_line};

/// What a step is given.
pub(super) struct Task<'a> {
    /// The game's executable, in its folder. Its files are only read.
    pub(super) game: &'a Path,
    /// The kind of its card ([`super::card::kind`]).
    pub(super) card: &'a str,
    /// The folder with what the steps before this one made.
    pub(super) made: &'a Path,
    /// The file as the version before this one made it, of the same game and for the same card: whatever comes out the same can be taken from it.
    pub(super) before: Option<&'a Path>,
    /// This step's own folder, kept until the file is whole.
    pub(super) work: &'a Path,
    /// The file to write.
    pub(super) out: &'a Path,
    /// So much of so much is done, by what it costs in time. (From one thread; as often as it likes.)
    pub(super) tell: &'a dyn Fn(u64, u64),
}

pub(super) struct Step {
    pub(super) file: &'static str,
    /// What the file begins with.
    tag: &'static [u8; 8],
    /// Another number, and every player's file is made again.
    version: u32,
    /// The same for an NVIDIA card's: what changes for those alone costs nobody else a wait.
    nvidia: u32,
    /// And for one of AMD's RX 6000 kind.
    rdna2: u32,
    /// The first number of these cards' with which every program of theirs came out otherwise: nothing is taken from a file with a lower one.
    rdna2_anew: u32,
    /// What the window calls it (`preload_ui`'s `LABELS`).
    label: &'static str,
    /// The bytes it takes on the disk at the most, `work` included.
    room: u64,
    make: Option<fn(&Task) -> Result<()>>,
}

/// The files the native program cannot do without, in the order they are made.
pub(super) const STEPS: [Step; 1] = [
    // (3: shorter programs, and on NVIDIA's cards views bound by the root signature in the programs that opened the heap for each. 4, there: a
    // table's constants at rows the driver does not know, in the pixel programs behind mesh programs, and twenty-seven compute programs, one for
    // the squares without stains, the others for reads outside a group's memory. The programs for AMD's cards changed with the word for the kind of
    // card, which got a second half: with another word everything is made again, and nothing is taken from the file before. 4 there and 5 on
    // NVIDIA's: the twenty-nine compute programs that count in a buffer they also read by its format, the thirty-four that write and read the
    // lists of lighting tiles, the pixel program that writes the light grid, and the shadow mask builders, which go by one answer for both halves of
    // a console wave; and our own programs, among them now the one that gathers the indirect light on NVIDIA's cards too, for the leaves at night. Every
    // other is taken from the file before. 5 and 6: our own programs, for the one that gathers the indirect light, which borrows light for leaves
    // alone. 6 and 7: the program that lights by the lamps, with a fence before it reads what one lane wrote, the pixel programs that discard
    // at the loops' limit alone, which test the depth first now, the one that evens out the shadows' tiles, whose loop ends with its array, the first look back of the reflections in glass, and the one that gathers the indirect light again, which evens a light of few frames
    // out. And the paint of cars with a pattern, which takes no more texels at a slant than the console does. And two of
    // the programs of the indirect light, which go through their random places in order (`emit::with_light_in_order`). And the programs behind the reflections' rays,
    // whose list has room for a ray to each point at 3840x2160 (`emit::has_thirds`). And the lens of a scope, on pictures wider than 16:9 (`emit::has_wide_lens`). And the strands of hair, with what blurs them (`emit::has_told_strands`).
    // 7 and 8: the program that places the light probes, which asks its eight cells in a loop now (`by_hash/code.rs`, "Light probes"), and the compute
    // programs whose loops leave by their own end at the limit (`emit/leave.rs`).
    // 8 on AMD's RX 6000 cards: every program, which goes through the clean-up too (`emit::set_tidy`).
    // 9 there: four programs stand in it a second time, with one way out of their loops (`ONE_WAY` of `darner-pack`); all others are as they were.)
    Step { file: "render.pack", tag: b"HUSTLER2", version: 7, nvidia: 8, rdna2: 9, rdna2_anew: 8, label: "native.step.programs", room: 2 << 30, make: Some(super::programs::make) },
];

/// The raw forms of the programs behind the reflections, for players who want those (`rr_raw`): the program does without. The other pack stays as it
/// is, so nobody waits for that again. (3: without the material masks, which stay in their usual form. 4: the program that
/// places the light probes and four whose loops leave by their own end, as in the other pack. All are made anew each time: whatever changes one of
/// these programs in the converter raises this number too, not [`STEPS`]' alone.)
const RAW: [Step; 1] = [Step { file: "render.raw.pack", tag: b"HUSTLER2", version: 4, nvidia: 4, rdna2: 4, rdna2_anew: 0, label: "native.step.programs", room: 64 << 20, make: Some(super::programs::make_raw) }];

/// Whether the raw forms are still to be made.
pub(super) fn wants_raw(folder: &Path, build: &str) -> bool {
    !missing(folder, build, &RAW).is_empty()
}

/// Those there are for something else.
pub(super) fn forget_raw(folder: &Path) {
    let _ = std::fs::remove_file(folder.join(RAW[0].file));
}

/// Makes them.
pub(super) fn raw(game: &Path, folder: &Path, build: &str) -> Result<()> {
    all(game, folder, build, &RAW)
}

/// The programs mods bring, which the game's own files do not have ([`super::programs::gather`]): a small pack beside the big one, of the same converter.
const MORE: [Step; 1] =
    [Step { file: "render.more.pack", tag: b"HUSTLER2", version: STEPS[0].version, nvidia: STEPS[0].nvidia, rdna2: STEPS[0].rdna2, rdna2_anew: STEPS[0].rdna2_anew, label: "native.step.programs", room: 64 << 20, make: Some(super::programs::make_more) }];

/// Whether it is still to be made. `new`: there are programs since that are not in it.
pub(super) fn wants_more(folder: &Path, build: &str, new: bool) -> bool {
    if new {
        // (With an old note the old one would count as whole.)
        let _ = std::fs::remove_file(folder.join(MORE[0].file));
    }
    super::programs::has_others(folder) && !missing(folder, build, &MORE).is_empty()
}

/// Makes it.
pub(super) fn more(game: &Path, folder: &Path, build: &str) -> Result<()> {
    all(game, folder, build, &MORE)
}

/// It cannot be made: one with nothing in it stands there, so that not every start tries again.
pub(super) fn no_more(folder: &Path, build: &str) {
    let nothing = [&MORE[0].tag[..], &[0; 8]].concat();
    let _ = super::put(&folder.join(MORE[0].file), &nothing).and_then(|()| super::put(&MORE[0].note(folder), MORE[0].from(build, nothing.len() as u64).as_bytes()));
}

/// The list of the engine's pipelines, which the program can do without.
pub(super) const LIST: &str = "render.pipelines";

/// Makes the list out of those of earlier runs here, `from`, and the one `darner.exe` carries, `given` ([`crate::pipeline_list`]): what is made, in words.
/// Again when the first have grown by a good part since, or the other is another one; one that was put there by hand (it has no note) stays. `None`:
/// nothing new, or there is no list.
pub(super) fn list(folder: &Path, game: &Path, from: &[PathBuf], given: Option<&super::parts::Part>) -> Result<Option<String>> {
    let (to, note) = (folder.join(LIST), folder.join(format!("{LIST}.from")));
    let bytes: u64 = from.iter().filter_map(|list| std::fs::metadata(list).ok()).map(|m| m.len()).sum();
    let given_is = given.map_or("", |given| given.hash());
    let before = std::fs::read_to_string(&note).ok().and_then(|n| {
        let (bytes, given) = n.trim().split_once(' ').unwrap_or((n.trim(), ""));
        Some((bytes.parse::<u64>().ok()?, given.to_owned()))
    });
    if to.is_file() && before.is_none_or(|(before, given)| given == given_is && bytes <= before + super::prepare::LITTLE) {
        return Ok(None);
    }
    let given = given.map(|given| given.bytes()).transpose()?;
    let made = crate::pipeline_list::make(from, given.as_deref(), Some(game), &to).or_else(|why| {
        // (One of a run's that is no list any more does not cost the player the other.)
        let Some(given) = &given else { return Err(why) };
        println!("native         the lists of earlier runs are left out: {why:#}");
        crate::pipeline_list::make(&[], Some(given), Some(game), &to)
    });
    let Some(made) = made? else { return Ok(None) };
    super::put(&note, format!("{bytes} {given_is}").trim_end().as_bytes())?;
    let without = made.without_shadows.map_or(String::new(), |why| format!("; none for other shadow map sizes: {why}"));
    Ok(Some(format!("{} pipelines, {} of them for shadow maps of sizes no run used, {} entries unreadable{without}", made.pipelines, made.shadows, made.refused)))
}

/// So much of the disk is left alone.
const SPARE: u64 = 1 << 30;

impl Step {
    fn card(build: &str) -> Option<darner_pack::Card> {
        build.split_once(' ').and_then(|b| b.1.parse().ok())
    }

    /// The first number whose files are of use to the next one, for that kind of card.
    fn anew(&self, build: &str) -> u32 {
        if Self::card(build).is_some_and(|card| card.rdna2) { self.rdna2_anew } else { 0 }
    }

    /// This step's number for the kind of card `build` names.
    fn version(&self, build: &str) -> u32 {
        match Self::card(build) {
            Some(card) if card.nvidia => self.nvidia,
            Some(card) if card.rdna2 => self.rdna2,
            _ => self.version,
        }
    }

    fn note(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}.from", self.file))
    }

    /// The native program's word that the file came to harm (`render/pack.rs`).
    fn damaged(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}.damaged", self.file))
    }

    /// What the note says of a file of so many bytes.
    fn from(&self, build: &str, bytes: u64) -> String {
        format!("{build} {} {bytes}", self.version(build))
    }

    /// The file there is, if it is whole, the version before this one made it for `build`, and not every program came out otherwise since.
    fn before(&self, folder: &Path, build: &str) -> Option<PathBuf> {
        let file = folder.join(self.file);
        let bytes = self.whole(&file).filter(|_| !self.damaged(folder).exists())?;
        let note = std::fs::read_to_string(self.note(folder)).ok()?;
        let before = self.version(build).checked_sub(1).filter(|&before| before >= self.anew(build))?;
        (note.trim() == format!("{build} {before} {bytes}")).then_some(file)
    }

    fn work(&self, folder: &Path, build: &str) -> PathBuf {
        folder.join("making").join(format!("{}-{}-{}", self.file, self.version(build), build.get(..16).unwrap_or(build)))
    }

    /// The length of a file that begins as this one does.
    fn whole(&self, file: &Path) -> Option<u64> {
        use std::io::Read;
        let mut head = [0; 8];
        let mut file = std::fs::File::open(file).ok()?;
        file.read_exact(&mut head).ok()?;
        (head == *self.tag).then(|| file.metadata().ok().map(|m| m.len()))?
    }

    /// (One without a note was put there by hand, as before there were notes.)
    fn is_there(&self, folder: &Path, build: &str) -> bool {
        let Some(bytes) = self.whole(&folder.join(self.file)).filter(|_| !self.damaged(folder).exists()) else { return false };
        std::fs::read_to_string(self.note(folder)).map_or(true, |note| note.trim() == self.from(build, bytes))
    }
}

/// The steps whose files are missing, or were made from another version of the game or by another version of the step. `build`, here and below: the
/// BLAKE3 of the game's executable, and behind a space the kind of card.
pub(super) fn missing<'a>(folder: &Path, build: &str, steps: &'a [Step]) -> Vec<&'a Step> {
    steps.iter().filter(|step| !step.is_there(folder, build)).collect()
}

fn size(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| if e.path().is_dir() { size(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()
}

/// Whether they can be made here: this program knows how, and the disk has room for them.
pub(super) fn can(folder: &Path, build: &str, steps: &[&Step]) -> Result<()> {
    if let Some(step) = steps.iter().find(|step| step.make.is_none()) {
        bail!("native\\{} is missing, and this darner.exe cannot make it from the game's files yet", step.file);
    }
    let needs = steps.iter().map(|step| step.room.saturating_sub(size(&step.work(folder, build)))).sum::<u64>() + SPARE;
    match super::free(folder) {
        Some(free) if free < needs => {
            bail!("making its files takes {} on the disk of {}, and {} are free", super::gigabytes(needs), folder.display(), super::gigabytes(free))
        }
        _ => Ok(()),
    }
}

/// Makes every file that is missing, and prints how far that is for the window.
pub(super) fn all(game: &Path, folder: &Path, build: &str, steps: &[Step]) -> Result<()> {
    let missing = missing(folder, build, steps);
    can(folder, build, &missing)?;
    forget_others(folder, build, steps);
    for (n, step) in missing.iter().enumerate() {
        let said = Cell::new(None::<Instant>);
        let tell = |done: u64, total: u64| {
            if done >= total || said.get().is_none_or(|then| then.elapsed() >= Duration::from_millis(200)) {
                said.set(Some(Instant::now()));
                println!("{}", step_line(n + 1, missing.len(), step.label, (done, total), None));
            }
        };
        tell(0, 0);
        one(game, folder, build, step, &tell).with_context(|| step.file)?;
    }
    println!("{STEPS_DONE}");
    Ok(())
}

fn one(game: &Path, folder: &Path, build: &str, step: &Step, tell: &dyn Fn(u64, u64)) -> Result<()> {
    let make = step.make.context("nobody makes it")?;
    let (work, to) = (step.work(folder, build), folder.join(step.file));
    let out = folder.join(format!("{}.part", step.file));
    std::fs::create_dir_all(&work).with_context(|| format!("making {}", work.display()))?;
    let before = step.before(folder, build);
    make(&Task { game, card: build.split_once(' ').map_or("", |b| b.1), made: folder, before: before.as_deref(), work: &work, out: &out, tell })?;
    let bytes = step.whole(&out).context("what was made is not such a file")?;
    // (On the disk before it has its name; and the old note goes first: a file without one counts as whole, which it is.)
    std::fs::File::options().write(true).open(&out)?.sync_all()?;
    match std::fs::remove_file(step.note(folder)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("the note of the file before"),
        _ => {}
    }
    std::fs::rename(&out, &to).with_context(|| format!("writing {}", to.display()))?;
    match std::fs::remove_file(step.damaged(folder)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("the word that the file before was damaged"),
        _ => {}
    }
    super::put(&step.note(folder), step.from(build, bytes).as_bytes())?;
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir(folder.join("making"));
    Ok(())
}

/// What was begun for another version of the game or of a step is of no use any more.
fn forget_others(folder: &Path, build: &str, steps: &[Step]) {
    let ours: Vec<_> = steps.iter().map(|step| step.work(folder, build)).collect();
    for other in std::fs::read_dir(folder.join("making")).into_iter().flatten().flatten().map(|e| e.path()).filter(|path| !ours.contains(path)) {
        let _ = std::fs::remove_dir_all(other);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::*;

    const GAME: &str = "0123456789abcdef0123";
    const OTHER: &str = "fedcba98765432100123";

    /// A stand-in: "converts" the game's file in four pieces, keeps each, and stops behind the second where the game's folder says so.
    fn stand_in(task: &Task) -> Result<()> {
        let game = std::fs::read(task.game)?;
        for (n, piece) in game.chunks(game.len().div_ceil(4)).enumerate() {
            let kept = task.work.join(format!("{n}"));
            if !kept.is_file() {
                if n == 2 && task.game.with_file_name("stop").is_file() {
                    bail!("stopped");
                }
                std::fs::write(kept, piece)?;
                std::fs::write(task.work.join("made-now"), format!("{n}"))?;
            }
            (task.tell)(n as u64 + 1, 4);
        }
        let mut out = b"HUSTLER2".to_vec();
        (0..4).try_for_each(|n| std::fs::read(task.work.join(format!("{n}"))).map(|piece| out.extend(piece)))?;
        Ok(std::fs::write(task.out, out)?)
    }

    fn step(make: fn(&Task) -> Result<()>) -> Step {
        Step { file: "render.pack", tag: b"HUSTLER2", version: 1, nvidia: 1, rdna2: 1, rdna2_anew: 0, label: "native.step.programs", room: 1 << 10, make: Some(make) }
    }

    #[test]
    fn a_stopped_start_goes_on_and_the_file_appears_only_whole() {
        let at = Scratch::new("making");
        let (game, folder, steps) = (at.0.join("game.exe"), at.0.join("native"), [step(stand_in)]);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&game, b"the game's own bytes").unwrap();
        std::fs::write(at.0.join("stop"), b"").unwrap();
        assert!(all(&game, &folder, GAME, &steps).is_err());
        let work = steps[0].work(&folder, GAME);
        assert!(!folder.join("render.pack").exists() && work.join("1").is_file() && !work.join("2").exists());
        std::fs::remove_file(at.0.join("stop")).unwrap();
        // (The first two pieces are not made again: changed, they come through.)
        std::fs::write(work.join("0"), b"KEPT.").unwrap();
        all(&game, &folder, GAME, &steps).unwrap();
        assert_eq!(std::fs::read(folder.join("render.pack")).unwrap(), b"HUSTLER2KEPT.ame's own bytes");
        assert!(missing(&folder, GAME, &steps).is_empty());
        assert!(!folder.join("making").exists() && !folder.join("render.pack.part").exists());
        assert_eq!(std::fs::read(&game).unwrap(), b"the game's own bytes");
    }

    /// Whoever turns raw reflections on waits for those alone: the note beside the other pack still fits.
    #[test]
    fn the_raw_forms_are_made_beside_a_pack_that_stays() {
        let at = Scratch::new("raw");
        let folder = at.0.join("native");
        std::fs::create_dir_all(&folder).unwrap();
        for step in &STEPS {
            std::fs::write(folder.join(step.file), b"HUSTLER2").unwrap();
            std::fs::write(step.note(&folder), step.from(GAME, 8)).unwrap();
        }
        assert!(missing(&folder, GAME, &STEPS).is_empty() && wants_raw(&folder, GAME));
        std::fs::write(folder.join(RAW[0].file), b"HUSTLER2").unwrap();
        std::fs::write(RAW[0].note(&folder), RAW[0].from(GAME, 8)).unwrap();
        assert!(!wants_raw(&folder, GAME) && wants_raw(&folder, OTHER));
        // (That of v2026.12.28.01, which v2026.12.30.01 took for its own: issue 1468.)
        for card in ["", " nvidia-32"] {
            let build = format!("{GAME}{card}");
            std::fs::write(RAW[0].note(&folder), format!("{build} 3 8")).unwrap();
            assert!(wants_raw(&folder, &build), "{build}");
        }
        assert!(missing(&folder, GAME, &STEPS).is_empty());
    }

    /// The pack for mods is made where there is something for it, again when more came, and with the big one's version.
    #[test]
    fn programs_of_mods_are_made_when_new_ones_came() {
        let at = Scratch::new("more");
        let (folder, wanted) = (at.0.join("native"), at.0.join("wanted.bin"));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!wants_more(&folder, GAME, false));
        let wants = |program: &[u8; 4]| std::fs::write(&wanted, [&b"VICPSHD1"[..], &4u32.to_le_bytes(), program].concat()).unwrap();
        wants(b"some");
        assert!(super::super::programs::gather(&folder, &wanted).unwrap() == 1 && wants_more(&folder, GAME, true));
        // It could not be made: nobody tries again until there is another program, game or version.
        no_more(&folder, GAME);
        assert!(!wants_more(&folder, GAME, false) && wants_more(&folder, OTHER, false));
        wants(b"more");
        assert!(super::super::programs::gather(&folder, &wanted).unwrap() == 1 && wants_more(&folder, GAME, true));
        assert_eq!((MORE[0].version, MORE[0].nvidia, MORE[0].rdna2), (STEPS[0].version, STEPS[0].nvidia, STEPS[0].rdna2));
    }

    #[test]
    fn a_file_of_another_game_or_step_is_made_again() {
        let at = Scratch::new("versions");
        let (game, folder) = (at.0.join("game.exe"), at.0.join("native"));
        std::fs::create_dir_all(folder.join("making/old")).unwrap();
        std::fs::write(&game, b"12345678").unwrap();
        let steps = [step(stand_in)];
        assert_eq!(missing(&folder, GAME, &steps).len(), 1);
        all(&game, &folder, GAME, &steps).unwrap();
        assert!(!folder.join("making").exists());
        assert_eq!(missing(&folder, OTHER, &steps).len(), 1);
        assert_eq!(missing(&folder, GAME, &[Step { version: 2, ..step(stand_in) }]).len(), 1);
        all(&game, &folder, OTHER, &steps).unwrap();
        assert!(missing(&folder, OTHER, &steps).is_empty());
        // Cut short, or put there by hand.
        std::fs::write(folder.join("render.pack"), b"HUSTLER2").unwrap();
        assert_eq!(missing(&folder, OTHER, &steps).len(), 1);
        std::fs::remove_file(folder.join("render.pack.from")).unwrap();
        assert!(missing(&folder, OTHER, &steps).is_empty());
        std::fs::write(folder.join("render.pack"), b"something else").unwrap();
        assert_eq!(missing(&folder, OTHER, &steps).len(), 1);
    }

    /// A step with another number for NVIDIA's cards alone: the others keep their files, and those owners' is made with the old one at hand.
    #[test]
    fn a_change_for_one_kind_of_card_costs_the_others_nothing() {
        let at = Scratch::new("cards");
        let (game, folder) = (at.0.join("game.exe"), at.0.join("native"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&game, b"12345678").unwrap();
        let [amd, nvidia, wider] = ["amd-64-later", "nvidia-32", "nvidia-64"].map(|card| format!("{GAME} {card}"));
        let there = |task: &Task| Ok(std::fs::write(task.out, [&b"HUSTLER2"[..], if task.before.is_some() { b"with" } else { b"without" }].concat())?);
        let (old, new) = ([step(there)], [Step { nvidia: 2, ..step(there) }]);
        let made = || std::fs::read(folder.join("render.pack")).unwrap()[8..].to_vec();
        all(&game, &folder, &amd, &old).unwrap();
        assert!(missing(&folder, &amd, &new).is_empty());
        all(&game, &folder, &nvidia, &old).unwrap();
        assert_eq!((missing(&folder, &nvidia, &new).len(), made()), (1, b"without".to_vec()));
        all(&game, &folder, &nvidia, &new).unwrap();
        assert_eq!((missing(&folder, &nvidia, &new).len(), made()), (0, b"with".to_vec()));
        // One of AMD's from before there were two kinds of them is made again, with nothing taken from it.
        all(&game, &folder, &format!("{GAME} amd-64"), &old).unwrap();
        assert!(missing(&folder, &amd, &old).len() == 1 && old[0].before(&folder, &amd).is_none() && new[0].before(&folder, &amd).is_none());
        // Not out of a damaged one, another card's, or one without a note.
        all(&game, &folder, &nvidia, &old).unwrap();
        assert!(new[0].before(&folder, &nvidia).is_some() && new[0].before(&folder, &wider).is_none());
        std::fs::write(new[0].damaged(&folder), b"").unwrap();
        assert!(new[0].before(&folder, &nvidia).is_none());
        std::fs::remove_file(new[0].damaged(&folder)).unwrap();
        std::fs::remove_file(new[0].note(&folder)).unwrap();
        assert!(new[0].before(&folder, &nvidia).is_none());
    }

    /// All programs of AMD's RX 6000 kind came out otherwise once. A file from before that is of no use, but the next small change is one for them too.
    #[test]
    fn every_program_is_made_anew_once_and_not_with_each_number_after_it() {
        let at = Scratch::new("anew");
        let (game, folder) = (at.0.join("game.exe"), at.0.join("native"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&game, b"12345678").unwrap();
        let of = |number: u32| [Step { version: number, nvidia: number, rdna2: number, rdna2_anew: 8, ..step(stand_in) }];
        for (card, takes) in [
            ("amd-64-rdna2", [false, false, true, true]),
            ("amd-64-rdna2-going-on", [false, false, true, true]),
            ("amd-64-rdna2-without-rays", [false, false, true, true]),
            ("amd-64-later", [true; 4]),
            ("amd-64-later-cleaned", [true; 4]),
            ("nvidia-32", [true; 4]),
            ("other-32", [true; 4]),
        ] {
            let build = format!("{GAME} {card}");
            let from = |old: u32| {
                all(&game, &folder, &build, &of(old)).unwrap();
                of(old + 1)[0].before(&folder, &build).is_some()
            };
            assert_eq!([6, 7, 8, 9].map(from), takes, "{card}");
        }
    }

    /// The same for AMD's RX 6000 kind, in each of its forms: the later ones keep their files.
    #[test]
    fn a_change_for_the_older_cards_of_amds_costs_the_later_ones_nothing() {
        let of = |card: &str| Step { version: 6, nvidia: 7, rdna2: 8, ..step(stand_in) }.version(&format!("{GAME} {card}"));
        for card in ["amd-64-rdna2", "amd-64-rdna2-going-on", "amd-64-rdna2-without-rays", "amd-64-rdna2-going-on-without-rays"] {
            assert_eq!(of(card), 8, "{card}");
        }
        for (card, version) in [("amd-64-later", 6), ("amd-64-later-cleaned", 6), ("amd-64-later-without-rays", 6), ("other-32", 6), ("nvidia-32", 7)] {
            assert_eq!(of(card), version, "{card}");
        }
    }

    #[test]
    fn a_file_that_came_to_harm_is_made_again_once() {
        let at = Scratch::new("damaged");
        let (game, folder, steps) = (at.0.join("game.exe"), at.0.join("native"), [step(stand_in)]);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&game, b"12345678").unwrap();
        all(&game, &folder, GAME, &steps).unwrap();
        // As long as it was, and it begins as it did: only the native program sees it.
        std::fs::write(folder.join("render.pack"), b"HUSTLER2\0\0\0\0\0\0\0\0").unwrap();
        assert!(missing(&folder, GAME, &steps).is_empty());
        std::fs::write(folder.join("render.pack.damaged"), b"pixel program 0123456789abcdef").unwrap();
        assert_eq!(missing(&folder, GAME, &steps).len(), 1);
        all(&game, &folder, GAME, &steps).unwrap();
        assert!(missing(&folder, GAME, &steps).is_empty() && !folder.join("render.pack.damaged").exists());
        assert_eq!(std::fs::read(folder.join("render.pack")).unwrap(), b"HUSTLER212345678");
    }

    #[test]
    fn what_is_no_such_file_never_gets_the_name() {
        let at = Scratch::new("wrong");
        std::fs::write(at.0.join("game.exe"), b"x").unwrap();
        let steps = [step(|task| Ok(std::fs::write(task.out, b"half")?))];
        assert!(all(&at.0.join("game.exe"), &at.0, GAME, &steps).is_err());
        assert!(!at.0.join("render.pack").exists());
    }

    #[test]
    fn the_list_comes_from_earlier_runs_and_again_when_they_have_grown() {
        let at = Scratch::new("list");
        let (own, game) = (at.0.join("created.bin"), at.0.join("game.exe"));
        // One compute program each, and nothing else.
        let write = |many: u64| {
            let records = (0..many).flat_map(|hash| [&[11, 0, 0, 0, 1, 5][..], &hash.to_le_bytes(), &[0]].concat());
            std::fs::write(&own, b"VICPSOS1".iter().copied().chain(records).collect::<Vec<u8>>()).unwrap();
        };
        let list = || list(&at.0, &game, std::slice::from_ref(&own), None);
        assert!(list().unwrap().is_none() && !at.0.join(LIST).exists());
        write(2);
        assert!(list().unwrap().unwrap().starts_with("2 pipelines"));
        write(3);
        assert!(list().unwrap().is_none());
        write(50_000);
        assert!(list().unwrap().unwrap().starts_with("50000 pipelines"));
        // One put there by hand stays, and none at all is nothing the start ends on.
        std::fs::remove_file(at.0.join(format!("{LIST}.from"))).unwrap();
        write(200_000);
        assert!(list().unwrap().is_none());
        assert!(STEPS.iter().all(|step| step.file != LIST));
    }

    #[test]
    fn the_list_this_program_carries_is_there_at_the_first_start() {
        let at = Scratch::new("given");
        let (own, game) = (at.0.join("created.bin"), at.0.join("game.exe"));
        let of = |hashes: std::ops::Range<u64>| {
            let records = hashes.flat_map(|hash| [&[11, 0, 0, 0, 1, 5][..], &hash.to_le_bytes(), &[0]].concat());
            b"VICPSOS1".iter().copied().chain(records).collect::<Vec<u8>>()
        };
        let [one, two] = [of(0..5), of(0..7)].map(|list| super::super::parts::tests::part("render.pipelines", &list));
        let list = |given| list(&at.0, &game, std::slice::from_ref(&own), Some(given)).unwrap();
        assert!(list(&one).unwrap().starts_with("5 pipelines") && list(&one).is_none());
        // What a run met besides is joined with it, once that is worth it or the next program carries another list.
        std::fs::write(&own, of(6..9)).unwrap();
        assert!(list(&one).is_none());
        assert!(list(&two).unwrap().starts_with("9 pipelines") && list(&two).is_none());
        // A list of a run's that is none costs nobody the one that is carried.
        std::fs::write(&own, b"something else").unwrap();
        assert!(list(&one).unwrap().starts_with("5 pipelines"));
        // The note of a start before there was one to carry: a number alone.
        std::fs::write(at.0.join(format!("{LIST}.from")), "14").unwrap();
        assert!(list(&one).unwrap().starts_with("5 pipelines"));
    }

    #[test]
    fn room_and_makers_are_looked_at_first() {
        let at = Scratch::new("room");
        let much = Step { room: 1 << 60, ..step(stand_in) };
        assert!(can(&at.0, GAME, &[&much]).unwrap_err().to_string().contains("are free"));
        can(&at.0, GAME, &[&step(stand_in)]).unwrap();
        let nobody = Step { make: None, ..step(stand_in) };
        assert!(can(&at.0, GAME, &[&nobody]).unwrap_err().to_string().contains("cannot make it"));
    }
}
