//! The window with a make-believe download (nothing is fetched): `cargo run --release --example show`. With a folder after it: pictures of it.
use darner_setup::{Item, State, run};
use std::{sync::Arc, time::Duration};

fn main() {
    darner_core::i18n::initialize(None);
    let item = |name: &str, from: &str, bytes, state: State| Item { name: name.into(), from: from.into(), bytes, picked: state == State::Missing, state, with: None, put: None };
    let items = |working: bool| {
        let mut all = vec![
            item("DirectX 12", "Microsoft, inside darner.exe", 0, State::Ready),
            item("DLSS upscaling", "github.com/NVIDIA-RTX/Streamline", 276_016_170, State::Missing),
            item("Ray Reconstruction", "github.com/NVIDIA-RTX/Streamline", 0, State::Missing),
            item("Frame Generation", "github.com/NVIDIA-RTX/Streamline", 0, State::Missing),
            item("Streamline + Reflex", "github.com/NVIDIA-RTX/Streamline", 0, State::Missing),
            item("AMD FSR", "github.com/GPUOpen-LibrariesAndSDKs", 87_448_602, State::Missing),
            item("Intel XeSS", "github.com/intel/xess", 76_839_749, State::Missing),
            item("SDL3 controllers", "github.com/libsdl-org/SDL", 1_168_379, State::Missing),
            item("DLSS 5", darner_core::i18n::text("setup.dlss5"), 0, State::ByHand),
            item("Frame Warp", darner_core::i18n::text("setup.dlss5"), 0, State::ByHand),
        ];
        (2..5).for_each(|n| all[n].with = Some(1));
        all[6].picked = false;
        if working {
            (all[1].state, all[5].state) = (State::Working(0.33), State::Waiting);
        }
        all
    };
    if let Some(folder) = std::env::args().nth(1) {
        darner_setup::pictures(items(false), folder.as_ref(), false, &[("a-start", 0, 3.0), ("b-nfo", 1, 5.0), ("c-credits", 2, 13.0), ("d-credits", 2, 33.0)]);
        darner_setup::pictures(items(true), folder.as_ref(), true, &[("e-busy", 0, 7.4)]);
        let done = items(false).into_iter().map(|i| Item { state: if i.state == State::Missing && i.picked { State::Done } else { i.state.clone() }, ..i }).collect();
        darner_setup::pictures(done, folder.as_ref(), false, &[("f-done", 0, 12.0)]);
        return;
    }
    let sizes: Vec<u64> = items(false).iter().map(|i| i.bytes).collect();
    let end = run(items(false), Arc::new(move |n, far| {
        for k in 0..=120 {
            std::thread::sleep(Duration::from_millis(60));
            if !far(sizes[n] * k / 120, sizes[n]) {
                return Err("stopped".into());
            }
        }
        Ok(())
    }), true, true);
    println!("{:?}", end.map(|e| e.0));
}
