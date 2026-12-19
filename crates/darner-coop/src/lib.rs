//! F1 > Online's multiplayer: Menyoo DX12 v4.3.2's co-op engine by joeplenty (MIT; see
//! LICENSE-MIT and NOTICE.md). `coop` is its `src/coop.rs`; `hook`, `trainer`, `config` and
//! `names` hold the items of its files that the multiplayer reaches, unchanged; `shim` stands in
//! for the parts of Menyoo left out (its menu, overlay, plugins and scripts).
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_code, clippy::all)]

pub mod config;
pub mod coop;
pub mod hook;
pub mod names;
pub mod trainer;
mod shim;
pub use shim::*;
