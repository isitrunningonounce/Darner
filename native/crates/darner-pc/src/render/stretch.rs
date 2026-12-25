//! The engine's picture stretched to the size of the screen from one frame alone (`shaders/stretch.hlsl`).
//!
//! With Ray Reconstruction on, the engine now and then draws a picture that lacks something it needs. DLSS alone can make such a picture, but
//! has to be made first, which takes up to half a gigabyte at 3840x2160. On a card that was nearly full, one such picture took a second. So the
//! first few in a row are made like this.
use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::*;

use super::passes::{Is, Pass, Seen, turn};

/// So many in a row, a quarter of a second at 30 a second. Whatever lasts longer is worth its DLSS.
const FEW: u32 = 8;

/// Whether the next picture is to be made like this, after `missed` in a row that Ray Reconstruction could not make.
pub(super) fn wanted(missed: u32) -> bool {
    missed < FEW
}

const PROGRAM: &[u8] = include_bytes!("../../shaders/stretch.dxil");
static PASS: Mutex<Option<Pass>> = Mutex::new(None);

/// Records it: the first `from` pixels of `color`, which is at home before and after, drawn `jitter` beside their middles, over the first `to` pixels
/// of `into`, which programs write.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, color: Seen, from: [u32; 2], into: Seen, to: [u32; 2], jitter: [f32; 2]) -> Result<(), String> {
    let mut pass = PASS.lock().unwrap_or_else(|e| e.into_inner());
    if pass.is_none() {
        *pass = Some(Pass::new(device, PROGRAM, 6, 1, 1)?);
        tracing::info!("upscaler: up to {FEW} pictures in a row that Ray Reconstruction lacks something for are stretched, without a DLSS of their own");
    }
    let pass = pass.as_mut().ok_or("no program for it")?;
    turn(list, color.0, Is::Home, Is::Read);
    pass.run(device, list, &[from[0], from[1], to[0], to[1], jitter[0].to_bits(), jitter[1].to_bits()], &[Some(color)], &[into], to.map(|s| s.div_ceil(8)));
    turn(list, color.0, Is::Read, Is::Home);
    Ok(())
}

#[cfg(test)]
#[path = "stretch_tests.rs"]
mod tests;
