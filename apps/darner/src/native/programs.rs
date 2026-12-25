//! The step that makes `render.pack` ([`super::making`]): every shader container out of the player's own game files (`darner_archive`), as PC programs
//! for the card of this PC (`darner_pack`; `native/docs/MAKING_THE_PACK.md`). It needs no list of the engine's pipelines, so a first start makes the
//! whole pack. A program that cannot be made is left out: the native program leaves out what is drawn with it and says so in its log.

use std::fmt::Write as _;

use anyhow::{Context, Result, anyhow, ensure};

use super::making::Task;

/// The programs that could not be made, each with its reason; beside the pack, for a report of a fault.
const MISSING: &str = "render.pack.missing.txt";

pub(super) fn make(task: &Task) -> Result<()> {
    darner_hle::runtime::keep_full_speed();
    let card = task.card.parse().map_err(|()| anyhow!("no kind of card to make programs for: `{}`", task.card))?;
    // (One thread is left to the window, and to whatever else the player does meanwhile.)
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1);
    let containers = darner_pack::of_game(task.game.parent().context("the game's folder")?, threads).context("reading the game's shaders")?;
    ensure!(!containers.is_empty(), "the game's files hold no shaders that can be read");
    let went = darner_pack::make(&containers, card, task.before, task.work, task.out, threads, &|_| Ok(()), task.tell).map_err(|why| anyhow!(why))?;
    let made: usize = went.made.iter().sum();
    ensure!(made > 0, "none of the game's {} shaders could be converted, such as {}", containers.len(), went.missing.first().map_or("", |m| &m.why));
    let mut text = format!("{made} programs and {} halves of pairs made for {card}, {} not\n", went.joined, went.missing.len());
    println!("native         {}", text.trim());
    if went.taken > 0 {
        println!("native         {} of them as the pack before had them", went.taken);
    }
    for m in &went.missing {
        let _ = writeln!(text, "{:016x} {:?}: {}", m.hash, m.stage, m.why);
    }
    // (Only told: the pack is as good without it.)
    let _ = std::fs::write(task.made.join(MISSING), text);
    Ok(())
}

/// The step that makes `render.raw.pack`: the raw forms of the few programs that have one ([`darner_pack::has_raw`]).
pub(super) fn make_raw(task: &Task) -> Result<()> {
    let card = task.card.parse().map_err(|()| anyhow!("no kind of card to make programs for: `{}`", task.card))?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1);
    let containers = darner_pack::of_game_raw(task.game.parent().context("the game's folder")?, threads).context("reading the game's shaders")?;
    let went = darner_pack::make_raw(&containers, card, task.work, task.out, threads, &|_| Ok(()), task.tell).map_err(|why| anyhow!(why))?;
    for m in &went.missing {
        println!("native         no raw form of {:016x}: {}", m.hash, m.why);
    }
    let made: usize = went.made.iter().sum();
    ensure!(made > 0, "none of the {} programs with a raw form could be converted", containers.len());
    println!("native         {made} programs for raw reflections made for {card}");
    Ok(())
}
