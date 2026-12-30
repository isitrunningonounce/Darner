//! The start-up offer as a window (`darner-setup`): what there is, what is missing, and the downloads with their bars. Native Windows only; under
//! Wine, and where no window can be made, the questions of `sdk_offer.rs` are asked as before.
//!
//! The downloads are those of [`portable_fetch`]: the makers' own archives, whose SHA-256 is known, so nothing that differs from what was tested gets in.

use super::*;
use darner_setup::{End, Item, State};
use std::sync::Arc;

/// NVIDIA's files under `home` are all there, Ray Reconstruction's too (which `fetched_nvidia` does not ask for).
pub(super) fn all_of_nvidias(home: &Path) -> bool {
    let bin = fetched::nvidia_bin(&fetched::nvidia_home_in(home));
    fetched::fetched_nvidia(&bin) && bin.join(fetched::DLSSD_MODEL).is_file()
}

/// What only the player can put there, and its file.
const BY_HAND: [(&str, &str); 2] = [("DLSS 5", "nvngx_dlssnr.dll"), ("Frame Warp", "nvngx_latewarp.dll")];

/// What this PC has.
#[derive(Clone, Copy, Debug, Default)]
struct There {
    /// Where Direct3D's runtime comes from: carried in this program (`Some(true)`), beside it, or nowhere.
    direct3d: Option<bool>,
    /// DLSS, Ray Reconstruction, frame generation, Streamline.
    nvidia: [bool; 4],
    amd: bool,
    intel: bool,
    sdl: bool,
    /// DLSS 5's file and Frame Warp's, which NVIDIA offers nobody for download.
    by_hand: [bool; 2],
    rtx: bool,
}

fn there(home: &Path, rtx: bool) -> There {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default();
    let model = darner_gpu::dlss::model_folder().map(PathBuf::from);
    let all = all_of_nvidias(home);
    let has = |file: &str| all || model.as_ref().is_some_and(|m| m.join(file).is_file());
    let named = std::env::var_os("DARNER_DLSS_PATH").filter(|v| !v.is_empty()).map(PathBuf::from);
    // (Where `darner-pc`'s `render/nvidia_files.rs` looks.)
    let folders: Vec<_> = named.into_iter().chain([beside.join("dlss"), beside.join("native").join("dlss"), beside.clone(), beside.join("native"), fetched::nvidia_bin(&fetched::nvidia_home_in(home))]).collect();
    // (Where `darner-input`'s `sdl.rs` looks.)
    let pads = std::env::var_os("DARNER_SDL_PATH").filter(|v| !v.is_empty()).map(PathBuf::from);
    let sdl = pads.into_iter().chain([beside.clone(), beside.join("native"), Kind::Sdl.folder(home)]).any(|folder| folder.join("SDL3.dll").is_file());
    There {
        sdl,
        direct3d: match crate::agility::carried() {
            Ok(Some(_)) => Some(true),
            _ => beside.join("D3D12/D3D12Core.dll").is_file().then_some(false),
        },
        nvidia: [has(fetched::DLSS_MODEL), has(fetched::DLSSD_MODEL), has(fetched::DLSSG_MODEL), all || darner_gpu::slfg::find_runtime().is_ok()],
        amd: !amd_missing(darner_gpu::ffx::amd_folder().as_deref()),
        intel: has_intels(&fetched::INTEL_FILES),
        by_hand: BY_HAND.map(|(_, file)| folders.iter().any(|folder| folder.join(file).is_file())),
        rtx,
    }
}

/// The window's list, and which download each row is. What this card can use is ticked.
fn list(there: There) -> (Vec<Item>, Vec<Option<Kind>>) {
    let (mut items, mut kinds) = (Vec::new(), Vec::new());
    let mut row = |name: &str, from: &str, kind: Option<Kind>, state: State, picked: bool, with: Option<usize>| {
        items.push(Item { name: name.into(), from: from.into(), bytes: kind.map_or(0, portable_fetch::size), state, picked, with, put: None });
        kinds.push(kind);
        items.len() - 1
    };
    let state = |has: bool| if has { State::Ready } else { State::Missing };
    if let Some(carried) = there.direct3d {
        row("DirectX 12", if carried { tr("setup.dx12") } else { r"D3D12\D3D12Core.dll" }, None, State::Ready, false, None);
    }
    // One download brings all four: the first that is missing stands for the others.
    let mut first = None;
    for (name, has) in ["DLSS", "Ray Reconstruction", "Frame Generation", "Streamline + Reflex"].into_iter().zip(there.nvidia) {
        let with = first.filter(|_| !has);
        let at = row(name, "github.com/NVIDIA-RTX/Streamline", Some(Kind::Nvidia), state(has), !has && there.rtx, with);
        first = first.or((!has).then_some(at));
    }
    row("AMD FSR", "github.com/GPUOpen-LibrariesAndSDKs", Some(Kind::Amd), state(there.amd), !there.amd, None);
    row("Intel XeSS", "github.com/intel/xess", Some(Kind::Intel), state(there.intel), !there.intel, None);
    row("SDL3 controllers", "github.com/libsdl-org/SDL", Some(Kind::Sdl), state(there.sdl), !there.sdl, None);
    let mut places = Vec::new();
    if there.rtx {
        for ((name, file), has) in BY_HAND.into_iter().zip(there.by_hand) {
            let at = row(name, if has { file } else { tr("setup.dlss5") }, None, if has { State::Ready } else { State::ByHand }, false, None);
            places.push((at, file));
        }
    }
    // (A click asks for the player's own file, which goes into `dlss` beside this program.)
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("dlss")));
    for (at, file) in places {
        items[at].put = beside.as_ref().map(|dlss| dlss.join(file));
    }
    (items, kinds)
}

/// What a download the start wanted came to.
#[derive(Debug, PartialEq)]
enum Came {
    Here,
    Failed(String),
    /// The player goes on without it: not asked again.
    Declined,
    /// They gave no answer: asked at the next start.
    Open,
}

fn came(end: End, state: &State) -> Came {
    match (state, end) {
        (State::Ready | State::Done, _) => Came::Here,
        (_, End::Closed) => Came::Open,
        (State::Failed(why), _) => Came::Failed(why.clone()),
        // (Skipped in the middle of a download: that was a yes, so it is offered again.)
        (State::Working(_) | State::Waiting, _) => Came::Open,
        _ => Came::Declined,
    }
}

/// Shows the window. `wanted`: what the start would use and lacks, and whether it was picked in the settings; `game`: the game starts after it.
/// `false`: there was no window, so nobody was asked.
pub(super) fn show(home: &Path, rtx: bool, wanted: &[(Kind, bool)], game: bool) -> bool {
    let (items, kinds) = list(there(home, rtx));
    let (folder, which) = (home.to_path_buf(), kinds.clone());
    let get: darner_setup::Get = Arc::new(move |n, far| {
        let kind = which[n].ok_or("nothing to download")?;
        let _ = std::fs::remove_file(kind.folder(&folder).join(DECLINED));
        portable_fetch::fetch_showing(kind, &kind.folder(&folder), far).map(drop).map_err(|e| format!("{e:#}"))
    });
    let Some((end, items)) = darner_setup::run(items, get, true, game) else { return false };
    for kind in [Kind::Nvidia, Kind::Amd, Kind::Intel, Kind::Sdl] {
        // The row that stands for the download: one that was missing.
        let Some(item) = items.iter().zip(&kinds).filter(|(i, k)| **k == Some(kind) && i.with.is_none()).map(|(i, _)| i).max_by_key(|i| i.state != State::Ready) else { continue };
        let to = kind.folder(home);
        let want = wanted.iter().find(|(k, _)| *k == kind);
        match came(end, &item.state) {
            Came::Here if item.state == State::Done => say_ready(kind, &if kind == Kind::Nvidia { fetched::nvidia_bin(&to) } else { to }),
            Came::Failed(why) => println!("{why}\n{}", by_hand(kind, &to)),
            Came::Declined if let Some((_, picked)) = want => {
                let _ = std::fs::create_dir_all(&to);
                let _ = std::fs::write(to.join(DECLINED), declined_text(kind.command(), *picked));
                println!("{}", tr(kind.text("skipped")));
            }
            Came::Open if want.is_some() => println!("{}", tr(kind.text("missing"))),
            _ => {}
        }
    }
    true
}

/// `darner setup`: the window at any time, and no game after it.
pub(crate) fn setup() -> Result<()> {
    anyhow::ensure!(!on_wine(), "the window is for Windows; `darner get-dlss`, `get-fsr` and `get-xess` fetch the files here");
    let home = darner_core::folders::home().context("no %LOCALAPPDATA% (or DARNER_HOME) to keep the files in")?;
    let rtx = darner_hle::rig::detect().gpu.as_ref().and_then(darner_hle::rig::Gpu::rtx).is_some();
    anyhow::ensure!(show(&home, rtx, &[], false), "no window could be made; `darner get-dlss`, `get-fsr` and `get-xess` fetch the files too");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_every_file_and_ticks_what_the_card_can_use() {
        darner_core::i18n::initialize(None);
        let (items, kinds) = list(There { direct3d: Some(true), rtx: true, ..There::default() });
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["DirectX 12", "DLSS", "Ray Reconstruction", "Frame Generation", "Streamline + Reflex", "AMD FSR", "Intel XeSS", "SDL3 controllers", "DLSS 5", "Frame Warp"]);
        assert!(items[1..8].iter().all(|i| i.picked && i.state == State::Missing));
        // One download for NVIDIA's four, counted once.
        assert_eq!(items.iter().map(|i| i.with).collect::<Vec<_>>(), [None, None, Some(1), Some(1), Some(1), None, None, None, None, None]);
        assert_eq!((kinds[1], kinds[5], kinds[6], kinds[7], kinds[8]), (Some(Kind::Nvidia), Some(Kind::Amd), Some(Kind::Intel), Some(Kind::Sdl), None));
        // Nobody offers DLSS 5's file and Frame Warp's: they are never ticked.
        assert!(items[8..].iter().all(|i| i.state == State::ByHand && !i.picked && i.put.is_some()));
        // Another card: NVIDIA's are shown, not ticked, and DLSS 5 is not spoken of.
        let (items, _) = list(There::default());
        assert!(items[..4].iter().all(|i| !i.picked) && items[4..].iter().all(|i| i.picked) && items.len() == 7);
    }

    #[test]
    fn a_part_that_is_there_is_ready_and_the_first_missing_one_brings_the_rest() {
        let (items, _) = list(There { nvidia: [true, false, true, false], amd: true, rtx: true, ..There::default() });
        assert_eq!(items.iter().map(|i| i.with).collect::<Vec<_>>(), [None, None, None, Some(1), None, None, None, None, None]);
        assert_eq!((&items[0].state, &items[1].state, &items[2].state, &items[4].state), (&State::Ready, &State::Missing, &State::Ready, &State::Ready));
    }

    #[test]
    fn only_going_on_without_a_download_is_a_no() {
        assert_eq!(came(End::Done, &State::Done), Came::Here);
        assert_eq!(came(End::Skipped, &State::Missing), Came::Declined);
        // Unticked, and on to the game.
        assert_eq!(came(End::Done, &State::Missing), Came::Declined);
        // Closed, or skipped while it came: the next start asks again.
        assert_eq!(came(End::Closed, &State::Missing), Came::Open);
        assert_eq!(came(End::Skipped, &State::Working(0.4)), Came::Open);
        assert_eq!(came(End::Skipped, &State::Failed("lost".into())), Came::Failed("lost".into()));
    }
}
