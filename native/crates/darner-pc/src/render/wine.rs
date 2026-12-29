//! What vkd3d-proton is told under Wine before it begins.
//!
//! It lets a program have no more than a sixteenth of the card's memory where the processor can write (640 MiB of 10 GiB), and gives ordinary memory
//! beyond that. All buffers lie in such memory here, so most of them left the card: 8 frames a second in the place of 29 on an RTX 3080 (found by
//! Pepengero). Its own word `no_upload_hvv` takes the limit away. The other thing that word does, no such memory for plain upload heaps, it does by
//! itself as soon as a program asks for `GPU_UPLOAD` heaps, as this one does.
//!
//! And whether the queues are told more of each other there ([`queues_in_step`]): Windows' drivers have what one queue wrote in sight of the others once
//! the processor saw it done, and Vulkan says nothing of that before a queue has waited for it. Nor may a view change under lists that are under way.
//! Textures flashed green (found by StayPRO, whose way of showing them this is: `Views::due`).

const CONFIG: &str = "VKD3D_CONFIG";
const NO_LIMIT: &str = "no_upload_hvv";

/// The words with ours among them; `None` if it is there already.
fn with_ours(words: &str) -> Option<String> {
    if words.split([',', ';']).any(|word| word.trim() == NO_LIMIT) {
        return None;
    }
    Some(if words.trim().is_empty() { NO_LIMIT.to_owned() } else { format!("{},{NO_LIMIT}", words.trim().trim_end_matches([',', ';'])) })
}

/// Tells it, before the first device is made. `DARNER_PC_RENDER_WINE_LIMIT=1`: its limit stays.
///
/// # Safety
/// No other thread reads or changes the environment now.
pub(crate) unsafe fn tells_vkd3d() {
    if !crate::panels::on_wine() || std::env::var("DARNER_PC_RENDER_WINE_LIMIT").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    if let Some(words) = with_ours(&std::env::var(CONFIG).unwrap_or_default()) {
        tracing::info!("PC renderer: under Wine, no limit for the card's memory the processor writes to: {CONFIG}={words}");
        // SAFETY: as asked of the caller.
        unsafe { std::env::set_var(CONFIG, words) };
    }
}

/// Whether whoever draws waits on the card for textures that are there by what the processor knows (it never stands still for one), and textures are shown
/// only when lists go out. `DARNER_PC_RENDER_WINE_SYNC`: `0` not under Wine either, `1` on Windows too.
pub(crate) fn queues_in_step() -> bool {
    in_step(std::env::var("DARNER_PC_RENDER_WINE_SYNC").ok().as_deref(), crate::panels::on_wine())
}

fn in_step(said: Option<&str>, wine: bool) -> bool {
    match said.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => wine,
    }
}

#[cfg(test)]
mod tests {
    use super::{in_step, with_ours};

    #[test]
    fn the_queues_are_in_step_under_wine_unless_the_player_says_otherwise() {
        assert_eq!([None, Some("0"), Some("1"), Some("")].map(|said| [in_step(said, true), in_step(said, false)]), [[true, false], [false; 2], [true; 2], [true, false]]);
    }

    #[test]
    fn our_word_joins_the_players() {
        assert_eq!(with_ours("").as_deref(), Some("no_upload_hvv"));
        assert_eq!(with_ours("log_memory_budget, ").as_deref(), Some("log_memory_budget,no_upload_hvv"));
        assert_eq!(with_ours("fault,no_upload_hvv"), None);
        assert_eq!(with_ours("no_upload_hvv2").as_deref(), Some("no_upload_hvv2,no_upload_hvv"));
    }
}
