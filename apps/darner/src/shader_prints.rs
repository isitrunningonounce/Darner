//! `darner shader-prints <store> <out>`: what this build's converter makes of every collected
//! shader, one hash a program, to find those a change of the converter alters
//! (`darner_shader::revision`, docs/kept-shaders.md). No game code goes in: a line is the
//! program's own hash and the hash of what came out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use darner_shader::{emit, revision};

use crate::shader::sources;

/// The cards a translation differs by: name, NVIDIA's, AMD's, most lanes, ray queries.
const HOSTS: [(&str, bool, bool, u32, bool); 4] = [
    ("NVIDIA", true, false, 32, true),
    ("AMD", false, true, 64, true),
    ("another, waves of 32", false, false, 32, true),
    ("another, no ray queries", false, false, 32, false),
];

/// Above this share of the programs changed, all are better made again at once.
const MANY: f64 = 0.5;

type Prints = BTreeMap<u64, String>;

pub fn run(store: &Path, out: &Path, against: Option<&Path>, kept: Option<PathBuf>, jobs: Option<usize>) -> Result<()> {
    // Settled before the long part, so a wrong path costs nothing.
    let before = against.map(read).transpose()?;
    let data = std::fs::read(store).with_context(|| format!("reading {}", store.display()))?;
    let mut programs = BTreeMap::new();
    for source in sources(&data) {
        if let Some(bytes) = source.bytes() {
            let hash = u64::from_be_bytes(blake3::hash(&bytes).as_bytes()[..8].try_into().expect("8 bytes"));
            programs.insert(hash, bytes.into_owned());
        }
    }
    if programs.is_empty() {
        bail!("no shader in {}", store.display());
    }
    let programs: Vec<(u64, Vec<u8>)> = programs.into_iter().collect();
    // The null slot of an NVIDIA card's view heap; it is a number in the code, the same for all.
    darner_hle::translate_as_host(999_999);
    let threads = jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let mut whole: Vec<blake3::Hasher> = programs.iter().map(|_| blake3::Hasher::new()).collect();
    // A panic of the converter is one program's result, and counts as such.
    std::panic::set_hook(Box::new(|_| {}));
    for (name, nvidia, amd, lanes, rays) in HOSTS {
        emit::set_host_nvidia(nvidia);
        emit::set_host_amd(amd);
        emit::set_host_max_wave(lanes);
        emit::set_host_ray_queries(rays);
        let began = std::time::Instant::now();
        let next = AtomicUsize::new(0);
        let made = Mutex::new(vec![([0u8; 32], None); programs.len()]);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while let Some((n, (_, bytes))) = {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        programs.get(n).map(|p| (n, p))
                    } {
                        let print = darner_gpu::shader_cache::print(bytes, nvidia);
                        made.lock().unwrap_or_else(|e| e.into_inner())[n] = print;
                    }
                });
            }
        });
        let mut faults = Vec::new();
        for ((whole, (hash, _)), (made, fault)) in
            whole.iter_mut().zip(&programs).zip(made.into_inner().unwrap_or_else(|e| e.into_inner()))
        {
            whole.update(&made);
            faults.extend(fault.map(|why| format!("  {hash:016x}: {why}")));
        }
        println!("{name}: {} programs in {:.0} s, {} do not convert", programs.len(), began.elapsed().as_secs_f64(), faults.len());
        faults.iter().take(20).for_each(|f| println!("{f}"));
    }
    let _ = std::panic::take_hook();
    let now: Prints = programs.iter().zip(&whole).map(|((hash, _), of)| (*hash, of.finalize().to_hex()[..32].to_owned())).collect();
    let text: String = now.iter().map(|(hash, print)| format!("{hash:016x} {print}\n")).collect();
    std::fs::write(out, text).with_context(|| format!("writing {}", out.display()))?;
    let changed = before.as_ref().map(|before| changed(before, &now));
    if let (Some(before), Some(changed)) = (&before, &changed) {
        println!("{} of {} programs come out changed", changed.len(), before.len());
    }
    if let Some(kept) = kept {
        settle(&kept, changed.as_deref(), now.len())?;
    }
    Ok(())
}

fn read(path: &Path) -> Result<Prints> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.lines()
        .map(|l| {
            let (hash, print) = l.split_once(' ').context("not a file of prints")?;
            Ok((u64::from_str_radix(hash, 16)?, print.to_owned()))
        })
        .collect()
}

/// The programs in both whose prints differ.
fn changed(before: &Prints, now: &Prints) -> Vec<u64> {
    now.iter().filter(|(hash, print)| before.get(hash).is_some_and(|b| b != *print)).map(|(hash, _)| *hash).collect()
}

/// Writes the numbers in `kept`: with [`revision::CONVERTER`] raised since, none by program (all
/// are made again); else one more for each program `changed`.
fn settle(kept: &Path, changed: Option<&[u64]>, of: usize) -> Result<()> {
    let (list, source) = (kept.join("programs.txt"), kept.join("converter.txt"));
    let old = std::fs::read_to_string(&list)?;
    let settled = std::fs::read_to_string(&source).unwrap_or_default();
    let raised = !settled.lines().any(|l| l.split(' ').next() == Some(&revision::CONVERTER.to_string()));
    let new = if raised {
        with_numbers(&old, &BTreeMap::new())
    } else {
        let Some(changed) = changed else { bail!("--kept needs --against, the prints before the change") };
        if changed.len() as f64 > of as f64 * MANY {
            bail!("most programs changed: raise CONVERTER in crates/darner-shader/src/revision.rs instead, and run this again");
        }
        let mut numbers: BTreeMap<u64, u32> = revision::parse(&old).context("programs.txt has a fault")?.into_iter().collect();
        for hash in changed {
            *numbers.entry(*hash).or_insert(0) += 1;
        }
        with_numbers(&old, &numbers)
    };
    std::fs::write(&list, new)?;
    std::fs::write(
        &source,
        format!(
            "# The converter's number and the digest of its source kept translations were settled for (src/revision.rs).\n{} {}\n",
            revision::CONVERTER,
            revision::source_digest()
        ),
    )?;
    println!("settled in {}", kept.display());
    Ok(())
}

/// The comments of `old`, then `numbers`.
fn with_numbers(old: &str, numbers: &BTreeMap<u64, u32>) -> String {
    let comments = old.lines().filter(|l| l.starts_with('#')).map(|l| format!("{l}\n"));
    comments.chain(numbers.iter().map(|(hash, n)| format!("{hash:016x} {n}\n"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_that_come_out_otherwise_are_named() {
        let of = |v: &[(u64, &str)]| v.iter().map(|&(h, p)| (h, p.to_owned())).collect::<Prints>();
        // 3 is new and 4 is gone: neither has a kept translation that is wrong.
        assert_eq!(changed(&of(&[(1, "a"), (2, "b"), (4, "d")]), &of(&[(1, "a"), (2, "c"), (3, "e")])), [2]);
    }

    #[test]
    fn a_list_written_reads_back_with_its_comments() {
        let text = with_numbers("# says\n0000000000000001 1\n", &BTreeMap::from([(1, 2), (255, 1)]));
        assert_eq!(text, "# says\n0000000000000001 2\n00000000000000ff 1\n");
        assert_eq!(revision::parse(&text).map(|p| p.len()), Some(2));
    }
}
