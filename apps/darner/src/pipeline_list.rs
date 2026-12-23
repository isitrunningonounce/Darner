//! `darner pipeline-list <out>`: the native port's `render.pipelines`, made on the player's PC. Nobody is given one: it holds content of the game.
//!
//! The list only says what to compile before play (`native/docs/PC_RENDER.md`, "Pipelines before play"); without it the port compiles at first use.
//! It comes from what the engine was seen to create on this PC: the lists Darner (`created-pipelines.bin`) and the port (`pc\created.bin`) write
//! while the game runs. All are of one format: `VICPSOS1`, then each pipeline behind its length (u32): the number of its programs (u8), for each the
//! stage (u8) and the hash (u64), a byte that says how it was described, then the parts of the description by type (u32) and length (u32).
//! The same pipeline is not always the same bytes there (padding, and how much of it was taken down), so each is brought into one form first.
//!
//! One run knows the shadow maps' pipelines of its own shadow quality alone: the engine sets the slope and the clamp of their depth bias to four
//! values, one for each cascade, times 1024 / the map's size. Those values and the sizes are read from the player's own copy of the game
//! ([`Biases::read`]), and the pipelines of the other sizes follow ([`other_sizes`]).
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const TAG: &[u8; 8] = b"VICPSOS1";
const COMPUTE: u8 = 5;
const LAYOUT: u32 = 12;
const RASTERIZER: u32 = 10;

/// The length of a part's own data: D3D12's structures, without the padding of the stream they stood in. `None`: the port's reader has no such part.
fn len_of(kind: u32) -> Option<usize> {
    Some(match kind {
        8 => 328,
        9 | 13 | 14 | 16 => 4,
        RASTERIZER => 44,
        11 => 52,
        15 => 36,
        17 => 8,
        21 => 56,
        _ => return None,
    })
}

/// Bytes of a part that mean nothing: the padding inside its structure.
fn blank(kind: u32, data: &mut [u8]) {
    match kind {
        8 => (0..8).for_each(|target| data[8 + 40 * target + 37..8 + 40 * target + 40].fill(0)),
        11 | 21 => data[18..20].fill(0),
        _ => {}
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn word(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// A pipeline in the one form.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Record {
    bytes: Vec<u8>,
    /// So many of them name its programs.
    programs: usize,
    /// Where the rasterizer's data begins, if it has one.
    rasterizer: Option<usize>,
}

impl Record {
    /// `None`: the port's reader would refuse it, and the whole list with it.
    fn read(words: &[u8]) -> Option<Record> {
        let mut r = Reader(words);
        let count = r.take(1)?[0];
        let mut bytes = vec![count];
        let mut stages = HashSet::new();
        for _ in 0..count {
            let program = r.take(9)?;
            if !matches!(program[0], 0 | 1 | COMPUTE | 7) || !stages.insert(program[0]) {
                return None;
            }
            bytes.extend(program);
        }
        if stages.is_empty() || (stages.contains(&COMPUTE) && stages.len() > 1) {
            return None;
        }
        let programs = bytes.len();
        bytes.extend(r.take(1)?);
        let mut rasterizer = None;
        while !r.0.is_empty() {
            let (kind, len) = (r.word()?, r.word()? as usize);
            let mut data = r.take(len)?.to_vec();
            if kind == LAYOUT {
                layout_is_whole(&data)?;
            } else {
                let own = len_of(kind)?;
                // (As the port's reader has it.)
                if len < own || len > own.next_multiple_of(8) + 4 {
                    return None;
                }
                data.truncate(own);
                blank(kind, &mut data);
            }
            bytes.extend(kind.to_le_bytes());
            bytes.extend((data.len() as u32).to_le_bytes());
            if kind == RASTERIZER {
                rasterizer = Some(bytes.len());
            }
            bytes.extend(data);
        }
        Some(Record { bytes, programs, rasterizer })
    }

    /// The depth bias: constant, clamp and slope, the last two as they are in memory.
    fn bias(&self) -> Option<(u32, [u32; 2])> {
        let at = self.rasterizer? + 12;
        let [constant, clamp, slope] = [0, 4, 8].map(|n| u32::from_le_bytes(self.bytes[at + n..at + n + 4].try_into().expect("four bytes")));
        Some((constant, [clamp, slope]))
    }

    fn with_bias(&self, [clamp, slope]: [u32; 2]) -> Record {
        let mut other = self.clone();
        if let Some(at) = self.rasterizer {
            other.bytes[at + 16..at + 20].copy_from_slice(&clamp.to_le_bytes());
            other.bytes[at + 20..at + 24].copy_from_slice(&slope.to_le_bytes());
        }
        other
    }

    fn programs(&self) -> &[u8] {
        &self.bytes[..self.programs]
    }
}

fn layout_is_whole(data: &[u8]) -> Option<()> {
    let mut r = Reader(data);
    for _ in 0..r.word()? {
        let name = r.word()? as usize;
        r.take(name)?;
        r.take(24)?;
    }
    r.0.is_empty().then_some(())
}

/// The pipelines of a list, and how many of it cannot be read. (The last one may have been cut short with the run that wrote it.)
fn read(path: &Path) -> Result<(Vec<Record>, usize)> {
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let Some(rest) = data.strip_prefix(TAG) else { bail!("{} is no list of pipelines", path.display()) };
    let (mut r, mut all, mut refused) = (Reader(rest), Vec::new(), 0);
    while let Some(words) = r.word().and_then(|len| r.take(len as usize)) {
        match Record::read(words) {
            Some(record) => all.push(record),
            None => refused += 1,
        }
    }
    Ok((all, refused))
}

/// What the engine makes the depth bias of a shadow map's pipelines from.
struct Biases {
    slopes: [f32; 4],
    clamps: [f32; 4],
    /// The sizes of the shadow maps: the one the values are meant for, then that of each shadow quality.
    sizes: [u32; 5],
}

impl Biases {
    /// The build whose places these are ([`darner_game::KNOWN_BUILDS`]), and where it has the values.
    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    const SLOPES: u32 = 0x616_e4d0;
    const CLAMPS: u32 = 0x616_e4e0;
    const SIZES: u32 = 0x63d_eff8;
    /// The size the values are meant for, a float; also the size without a quality.
    const USUAL: u32 = 0x615_cb30;

    /// From the player's own `game_scarlett_master.exe`.
    fn read(game: &Path) -> Result<Biases> {
        let data = std::fs::read(game).with_context(|| format!("reading {}", game.display()))?;
        if blake3::hash(&data).to_hex().as_str() != Self::BUILD {
            bail!("{} is another build of the game", game.display());
        }
        let image = darner_pe::ImageInfo::parse(&data)?;
        let words = |rva: u32| -> Result<[u32; 4]> {
            let at = image.rva_to_file_offset(rva).context("a place outside the program")? as usize;
            let bytes = data.get(at..at + 16).context("a place outside the program")?;
            Ok(std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().expect("four bytes"))))
        };
        let usual = f32::from_bits(words(Self::USUAL)?[0]);
        let [a, b, c, d] = words(Self::SIZES)?;
        let all = Biases {
            slopes: words(Self::SLOPES)?.map(f32::from_bits),
            clamps: words(Self::CLAMPS)?.map(f32::from_bits),
            sizes: [usual as u32, a, b, c, d],
        };
        let sound = all.slopes.iter().chain(&all.clamps).all(|v| v.is_finite() && *v > 0.0) && all.sizes.iter().all(|s| (256..=16384).contains(s));
        if !sound {
            bail!("the values in {} make no sense", game.display());
        }
        Ok(all)
    }

    /// Clamp and slope of a cascade in a map of the `size`th size, rounded as the engine rounds them.
    fn of(&self, cascade: usize, size: usize) -> [u32; 2] {
        let scale = self.sizes[0] as f32 / self.sizes[size] as f32;
        [scale * self.clamps[cascade], scale * self.slopes[cascade]].map(f32::to_bits)
    }
}

/// The shadow maps' pipelines of `all` for the sizes `all` does not have.
fn other_sizes(all: &[Record], biases: &Biases) -> Vec<Record> {
    let cascades: HashMap<[u32; 2], usize> =
        (0..biases.sizes.len()).flat_map(|size| (0..4).map(move |cascade| (biases.of(cascade, size), cascade))).collect();
    let mut have: HashSet<Record> = all.iter().cloned().collect();
    let mut new = Vec::new();
    for record in all {
        let Some((0, bias)) = record.bias() else { continue };
        let Some(&cascade) = cascades.get(&bias) else { continue };
        for size in 0..biases.sizes.len() {
            let other = record.with_bias(biases.of(cascade, size));
            if have.insert(other.clone()) {
                new.push(other);
            }
        }
    }
    new
}

/// What came of [`make`].
pub(crate) struct Made {
    /// So many pipelines the file has, and so many of them are shadow maps' of sizes no run used.
    pub(crate) pipelines: usize,
    pub(crate) shadows: usize,
    /// Why there are none of those.
    pub(crate) without_shadows: Option<String>,
    /// Entries of the lists that could not be read.
    pub(crate) refused: usize,
}

/// Makes `out` from the lists `from` (those that are there) and the player's copy of the game. `None`: no run has been seen yet, and nothing is
/// written: the game has to have been started once, into its world.
pub(crate) fn make(from: &[PathBuf], game: Option<&Path>, out: &Path) -> Result<Option<Made>> {
    let (mut all, mut have, mut refused) = (Vec::new(), HashSet::new(), 0);
    for list in from.iter().filter(|list| list.is_file()) {
        let (some, not) = read(list)?;
        refused += not;
        all.extend(some.into_iter().filter(|record| have.insert(record.clone())));
    }
    drop(have);
    if all.is_empty() {
        return Ok(None);
    }
    let biases = game.context("the game's program was not found").and_then(Biases::read);
    let (new, without_shadows) = match biases {
        Ok(biases) => (other_sizes(&all, &biases), None),
        Err(why) => (Vec::new(), Some(format!("{why:#}"))),
    };
    let shadows = new.len();
    all.extend(new);
    write(&all, out)?;
    Ok(Some(Made { pipelines: all.len(), shadows, without_shadows, refused }))
}

/// (Through another name, so a file that is there is whole.)
fn write(all: &[Record], out: &Path) -> Result<()> {
    let part = out.with_extension(format!("pipelines.{}.tmp", std::process::id()));
    let written = std::fs::File::create(&part).and_then(|file| {
        let mut file = std::io::BufWriter::new(file);
        file.write_all(TAG)?;
        for record in all {
            file.write_all(&(record.bytes.len() as u32).to_le_bytes())?;
            file.write_all(&record.bytes)?;
        }
        file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&part, out)
    });
    written.inspect_err(|_| drop(std::fs::remove_file(&part))).with_context(|| format!("writing {}", out.display()))
}

/// How a list stands to a ready one.
#[derive(Debug, Default, PartialEq, Eq)]
struct Compared {
    /// Entries of the ready one: also in ours; ours has the same programs in other states only; ours has no pipeline of these programs.
    matching: usize,
    differing: usize,
    missing: usize,
    /// Entries only ours has.
    more: usize,
}

fn compare(ours: &[Record], ready: &[Record]) -> Compared {
    let have: HashSet<&Record> = ours.iter().collect();
    let programs: HashSet<&[u8]> = ours.iter().map(Record::programs).collect();
    let theirs: HashSet<&Record> = ready.iter().collect();
    let mut c = Compared { more: have.difference(&theirs).count(), ..Compared::default() };
    for record in &theirs {
        let of = if have.contains(record) {
            &mut c.matching
        } else if programs.contains(record.programs()) {
            &mut c.differing
        } else {
            &mut c.missing
        };
        *of += 1;
    }
    c
}

/// The lists in a folder of pipelines: Darner's and the port's.
pub(crate) fn lists_in(pipelines: &Path) -> Vec<PathBuf> {
    vec![pipelines.join("created-pipelines.bin"), pipelines.join("pc").join("created.bin")]
}

pub(crate) fn run(out: &Path, from: Vec<PathBuf>, game: Option<PathBuf>, against: Option<&Path>) -> Result<()> {
    let from = if from.is_empty() { lists_in(&crate::run::pipelines_for(None)?) } else { from };
    let game = game.or_else(crate::bare_start::game);
    let Some(made) = make(&from, game.as_deref(), out)? else {
        bail!("no list of this PC's pipelines yet ({from:?}): the game has to have been started once, into its world");
    };
    println!("{}: {} pipelines, {} of them for shadow maps of sizes no run used", out.display(), made.pipelines, made.shadows);
    if let Some(why) = &made.without_shadows {
        println!("none for other shadow map sizes: {why}");
    }
    if made.refused > 0 {
        println!("{} entries could not be read and are left out", made.refused);
    }
    if let Some(ready) = against {
        let ((ours, _), (theirs, unread)) = (read(out)?, read(ready)?);
        let Compared { matching, differing, missing, more } = compare(&ours, &theirs);
        println!("against {}: {matching} match, {differing} differ (same programs, another state), {missing} missing; {more} only here; {unread} unreadable there", ready.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIASES: Biases = Biases { slopes: [1.0, 2.0, 3.0, 3.0], clamps: [0.5, 0.25, 0.5, 0.75], sizes: [1024, 1536, 1280, 2048, 4096] };

    /// A vertex pipeline with a blend state of `tail` bytes behind it, all padding filled with `pad`.
    fn words(hash: u64, bias: [u32; 2], pad: u8, tail: usize) -> Vec<u8> {
        let mut w = vec![1, 0];
        w.extend(hash.to_le_bytes());
        w.push(1);
        let mut part = |kind: u32, data: &[u8]| {
            w.extend(kind.to_le_bytes());
            w.extend((data.len() as u32).to_le_bytes());
            w.extend(data);
        };
        let mut blend = vec![0; 328];
        (0..8).for_each(|t| blend[8 + 40 * t + 37..8 + 40 * t + 40].fill(pad));
        blend.extend(vec![pad; tail]);
        part(8, &blend);
        let mut raster = vec![0; 44];
        raster[16..20].copy_from_slice(&bias[0].to_le_bytes());
        raster[20..24].copy_from_slice(&bias[1].to_le_bytes());
        part(RASTERIZER, &raster);
        w
    }

    fn list(all: &[Vec<u8>]) -> Vec<u8> {
        let mut file = TAG.to_vec();
        for w in all {
            file.extend((w.len() as u32).to_le_bytes());
            file.extend(w);
        }
        file
    }

    #[test]
    fn padding_makes_no_other_pipeline() {
        let [a, b, c] = [(1, 0, 0), (1, 7, 4), (2, 0, 0)].map(|(hash, pad, tail)| Record::read(&words(hash, [0, 0], pad, tail)).unwrap());
        assert!(a == b && a != c);
        assert!(Record::read(&a.bytes).unwrap() == a);
    }

    #[test]
    fn what_the_reader_refuses_is_left_out() {
        let whole = words(1, [0, 0], 0, 0);
        assert!(Record::read(&whole[..whole.len() - 1]).is_none());
        assert!(Record::read(&words(1, [0, 0], 0, 5)).is_none());
        let mut stage = whole.clone();
        stage[1] = 2;
        assert!(Record::read(&stage).is_none());
        let mut unknown = whole;
        unknown.extend([77, 0, 0, 0, 0, 0, 0, 0]);
        assert!(Record::read(&unknown).is_none());
    }

    #[test]
    fn one_shadow_size_gives_the_others() {
        // The second cascade with a map of 2048, and one that is no shadow map's.
        let all = [words(1, BIASES.of(1, 3), 0, 0), words(2, [0, 1f32.to_bits()], 0, 0)].map(|w| Record::read(&w).unwrap());
        assert_eq!(BIASES.of(1, 3), [0.125f32, 1.0].map(f32::to_bits));
        let new = other_sizes(&all, &BIASES);
        let biases: Vec<_> = new.iter().map(|r| r.bias().unwrap().1).collect();
        assert_eq!(biases, [0, 1, 2, 4].map(|size| BIASES.of(1, size)));
        assert!(new.iter().all(|r| r.programs() == all[0].programs()));
    }

    #[test]
    fn lists_become_one_and_are_compared() {
        let folder = std::env::temp_dir().join(format!("darner-pipeline-list-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let [a, b, out] = ["a.bin", "b.bin", "render.pipelines"].map(|name| folder.join(name));
        assert!(make(&[a.clone()], None, &out).unwrap().is_none() && !out.exists());
        // The first ends in the middle of its last entry.
        let mut first = list(&[words(1, [0, 0], 0, 0), words(2, [0, 0], 0, 0)]);
        first.pop();
        std::fs::write(&a, first).unwrap();
        std::fs::write(&b, list(&[words(1, [0, 0], 9, 4), words(3, [0, 0], 0, 0), vec![0]])).unwrap();
        let made = make(&[a.clone(), folder.join("none"), b], None, &out).unwrap().unwrap();
        assert_eq!((made.pipelines, made.shadows, made.refused), (2, 0, 1));
        assert!(made.without_shadows.is_some());
        let ready: Vec<_> = [words(1, [0, 0], 0, 0), words(3, [1, 1], 0, 0), words(4, [0, 0], 0, 0)].iter().map(|w| Record::read(w).unwrap()).collect();
        assert_eq!(compare(&read(&out).unwrap().0, &ready), Compared { matching: 1, differing: 1, missing: 1, more: 1 });
        std::fs::write(&a, b"something else").unwrap();
        assert!(make(&[a], None, &out).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The whole command, by `DARNER_LIST_FROM`, `DARNER_LIST_OUT`, `DARNER_LIST_AGAINST` and `DARNER_GAME_DIR`.
    #[test]
    #[ignore = "needs a list of this PC's and the game's program"]
    fn a_real_list_is_made() {
        let path = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let out = path("DARNER_LIST_OUT").expect("where to write it");
        run(&out, path("DARNER_LIST_FROM").into_iter().collect(), crate::bare_start::game(), path("DARNER_LIST_AGAINST").as_deref()).unwrap();
    }
}
