//! `darner title-shaders [game folder]`: counts the shader containers in the player's own files
//! (`darner_archive`), and how many of the programs other files name are among them. Prints
//! hashes and counts, never a shader.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use darner_archive::{ShaderKind, each, files, hash, kind};

/// The stages as a list of pipelines numbers them (`darner-gpu` `created.rs`).
const LISTED: [&str; 8] = ["Vertex", "Pixel", "Domain", "Hull", "Geometry", "Compute", "Amplification", "Mesh"];
/// The stages as a pack numbers them (`native` `render/pack.rs`); the first is a pixel program
/// with the quad mask.
const PACKED: [&str; 5] = ["Pixel", "Vertex", "Pixel", "Compute", "Mesh"];

/// A program a file names, and its stage where the file says it.
type Named = HashMap<u64, Option<&'static str>>;

pub fn run(game: Option<PathBuf>, against: &[PathBuf], missing: bool, jobs: Option<usize>) -> Result<()> {
    let game = match game.or_else(|| std::env::var_os("DARNER_GAME_DIR").map(PathBuf::from)) {
        Some(game) => game,
        None => std::env::current_dir()?,
    };
    // Read first, so a wrong path costs nothing.
    let against = against.iter().map(|path| Ok((path, named(path)?))).collect::<Result<Vec<_>>>()?;
    let files = files(&game)?;
    let threads = jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let found = Mutex::new(HashMap::new());
    let began = std::time::Instant::now();
    let counts = each(&files, threads, |s| {
        found.lock().unwrap_or_else(|e| e.into_inner()).insert(s.hash, (s.kind, s.file, s.container.len()));
    })?;
    let took = began.elapsed();
    let found = found.into_inner().unwrap_or_else(|e| e.into_inner());

    println!(
        "{} containers, {} different, {} damaged records, {:.1} MB unpacked, in {:.2} s on {threads} threads",
        counts.met,
        counts.handed,
        counts.damaged,
        found.values().map(|f| f.2).sum::<usize>() as f64 / 1e6,
        took.as_secs_f64()
    );
    for (n, path) in files.iter().enumerate() {
        let of = found.values().filter(|f| f.1 == n).map(|f| kind_name(f.0));
        println!("  {}: {}", path.file_name().unwrap_or_default().to_string_lossy(), by_stage(of));
    }
    for (path, named) in &against {
        let lacking: Vec<_> = named.iter().filter(|(hash, _)| !found.contains_key(hash)).collect();
        let other = named.iter().filter(|(hash, stage)| {
            found.get(hash).is_some_and(|f| stage.is_some_and(|s| s != kind_name(f.0)))
        });
        println!(
            "{}: names {}, found {}, missing {}, extra {} (in the title's files alone), of another stage {}",
            path.display(),
            named.len(),
            named.len() - lacking.len(),
            lacking.len(),
            found.keys().filter(|hash| !named.contains_key(hash)).count(),
            other.count()
        );
        let extra = found.iter().filter(|(hash, _)| !named.contains_key(hash)).map(|(_, f)| kind_name(f.0));
        println!("  extra: {}", by_stage(extra));
        if !lacking.is_empty() {
            println!("  missing: {}", by_stage(lacking.iter().map(|(_, stage)| stage.unwrap_or("?").to_owned())));
        }
        if missing {
            let mut hashes: Vec<_> = lacking.iter().map(|(hash, _)| **hash).collect();
            hashes.sort_unstable();
            hashes.iter().for_each(|hash| println!("  {hash:016x}"));
        }
    }
    Ok(())
}

fn kind_name(kind: Option<ShaderKind>) -> String {
    kind.map_or_else(|| "of unknown stage".to_owned(), |k| format!("{k:?}"))
}

fn by_stage(stages: impl Iterator<Item = String>) -> String {
    let mut of = BTreeMap::new();
    stages.for_each(|s| *of.entry(s).or_insert(0usize) += 1);
    if of.is_empty() {
        return "none".to_owned();
    }
    of.iter().map(|(s, n)| format!("{n} {s}")).collect::<Vec<_>>().join(", ")
}

/// The programs `path` names: collected containers (`created-shaders.bin`), a list of pipelines
/// (`created-pipelines.bin`, `render.pipelines`) or a pack of finished programs (`render.pack`).
fn named(path: &Path) -> Result<Named> {
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut out = Named::new();
    match data.get(..8) {
        Some(b"VICPSHD1") => records(&data, |container| {
            let stage = darner_shader::Container::parse(container).ok().and_then(|c| {
                let kind = kind_name(kind(&c));
                LISTED.into_iter().find(|s| *s == kind)
            });
            out.insert(hash(container), stage);
            Some(())
        }),
        Some(b"VICPSOS1") => records(&data, |record| {
            let (&count, programs) = record.split_first()?;
            for program in programs.get(..usize::from(count) * 9)?.chunks_exact(9) {
                let hash = u64::from_le_bytes(program[1..].try_into().ok()?);
                out.insert(hash, LISTED.get(usize::from(program[0])).copied());
            }
            Some(())
        }),
        Some(b"HUSTLER2") => {
            let count = u32::from_le_bytes(data.get(8..12).context("a pack cut short")?.try_into()?) as usize;
            let entries = data.get(16..16 + count * 56).context("a pack cut short")?;
            for entry in entries.chunks_exact(56) {
                let hash = u64::from_le_bytes(entry[..8].try_into()?);
                out.insert(hash, PACKED.get(usize::from(entry[8])).copied());
            }
            Some(())
        }
        _ => bail!("{} is no collected shaders, list of pipelines or pack", path.display()),
    }
    .with_context(|| format!("{} does not read", path.display()))?;
    Ok(out)
}

/// Every whole record of `data`, each behind its length, after the 8 bytes of the tag.
fn records<'a>(data: &'a [u8], mut take: impl FnMut(&'a [u8]) -> Option<()>) -> Option<()> {
    let mut rest = &data[8..];
    while let Some((len, behind)) = rest.split_first_chunk::<4>() {
        let Some((record, behind)) = behind.split_at_checked(u32::from_le_bytes(*len) as usize) else { break };
        take(record)?;
        rest = behind;
    }
    Some(())
}
