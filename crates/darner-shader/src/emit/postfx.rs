//! The PostFX effects left out on request (F1 > Screen effects), each off
//! without its switch: the composite's vignette (`DARNER_NO_VIGNETTE=1`),
//! its whole-screen overlay (`DARNER_NO_SCREEN_OVERLAY=1`), the screen
//! gradient behind the dark edges (`DARNER_NO_SCREEN_GRADIENT=1`), depth
//! of field (`DARNER_NO_DOF=1`: the circle of confusion each depth of field
//! program works out is made 0) and heat haze (`DARNER_NO_HEAT_HAZE=1`: the
//! programs that shimmer the picture take their own no-haze path). Darner's,
//! from its translator; the vignette and overlay after a player's custom
//! build, the gradient after a contributor's PS5 patch ("No Dark Edges"),
//! the heat haze after an earlier fork's (NOTICE.md).
//!
//! The console code is patched before translation ([`super::translate`]),
//! and only where a program has exactly the shape looked for; any other is
//! left as it is. A program changed so is kept on disk under a key of its
//! own ([`postfx_key`], `darner-gpu`'s `shader_cache`): no other program's
//! key changes, so a switch turned on or off translates again only the few
//! programs it changes.

use std::sync::OnceLock;

use super::Container;
use crate::dxbc::FourCC;
use crate::gfx10::{self, Fields, Operand};
use crate::native::{HwStage, NativeProgram};

fn strength() -> Option<u8> {
    static SETTING: OnceLock<Option<u8>> = OnceLock::new();
    *SETTING.get_or_init(|| std::env::var("DARNER_DARKENING_STRENGTH").ok()?.parse().ok()
        .filter(|v| matches!(v, 0 | 25 | 50 | 75 | 100)))
}

/// Which effects a translation leaves out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Strips {
    pub vignette: bool,
    pub overlay: bool,
    pub gradient: bool,
    pub dof: bool,
    pub heat_haze: bool,
}

impl Strips {
    pub fn any(self) -> bool {
        self != Strips::default()
    }
}

thread_local! {
    /// What this thread's translations leave out.
    static STRIPS: std::cell::Cell<Strips> = const { std::cell::Cell::new(Strips { vignette: false, overlay: false, gradient: false, dof: false, heat_haze: false }) };
}

/// `s_cbranch_scc1 +83` and the `s_branch +83` that replaces it.
const GUARD: u32 = 0xbf85_0053;
const ALWAYS: u32 = 0xbf82_0053;

/// Runs `f` with `strips` left out of what it translates.
pub fn with_postfx_strips<R>(strips: Strips, f: impl FnOnce() -> R) -> R {
    let before = STRIPS.replace(strips);
    let out = f();
    STRIPS.set(before);
    out
}

/// The effects the switches ask to leave out (`DARNER_NO_VIGNETTE`,
/// `DARNER_NO_SCREEN_OVERLAY`, `DARNER_NO_SCREEN_GRADIENT`, `DARNER_NO_DOF`,
/// `DARNER_NO_HEAT_HAZE`: `1` leaves the effect out), read once.
pub fn postfx_asked() -> Strips {
    static ASKED: OnceLock<Strips> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let on = |name: &str| std::env::var_os(name).is_some_and(|v| v == "1");
        Strips {
            vignette: on("DARNER_NO_VIGNETTE"),
            overlay: strength().map_or_else(|| on("DARNER_NO_SCREEN_OVERLAY"), |s| s < 100),
            gradient: strength().map_or_else(|| on("DARNER_NO_SCREEN_GRADIENT"), |s| s < 100),
            dof: on("DARNER_NO_DOF"),
            heat_haze: on("DARNER_NO_HEAT_HAZE"),
        }
    })
}

/// The F1 screen effects a hand-written replacement leaves out, packed in
/// [`crate::emit::USER_POSTFX_STRIPS`]: bit 0 the screen gradient, bit 1 the
/// screen overlay, bit 2 the vignette. With `DARNER_DARKENING_STRENGTH` set
/// (`scaled`: its percent) the gradient and the overlay are scaled during
/// lowering instead: their bits stay clear and bits 3..10 hold the percent
/// plus one, so the replacement scales them by the same amount. Without it
/// the composite kept them whole while the translated composites and the
/// exposure grid scaled theirs, and the grid's lookup no longer matched:
/// square patches on shaded surfaces against a low sun.
fn strip_flags(asked: Strips, scaled: Option<u8>) -> u32 {
    let mut flags = 0;
    match scaled {
        None => {
            flags |= u32::from(asked.gradient);
            flags |= u32::from(asked.overlay) << 1;
        }
        Some(percent) if asked.gradient || asked.overlay => flags |= (u32::from(percent) + 1) << 3,
        Some(_) => {}
    }
    flags |= u32::from(asked.vignette) << 2;
    flags
}

pub fn postfx_strip_flags() -> u32 {
    let asked = postfx_asked();
    let mut flags = strip_flags(asked, strength());
    if guide_console() && (asked.gradient || asked.overlay) {
        flags |= GUIDE_CONSOLE;
    }
    flags
}

/// Bit 11 of [`crate::emit::USER_POSTFX_STRIPS`]: the hand-written composite looks its local
/// exposure up by the console's colour (gradient kept) and only the drawn colour loses it.
const GUIDE_CONSOLE: u32 = 1 << 11;

/// On unless `DARNER_POSTFX_GUIDE=0` (2026-12-16): with F1's screen gradient or overlay
/// off or scaled, the local-exposure grid is built as on the console and the composite's
/// lookup keeps the console's gradient; only the drawn colour changes. With both left out of
/// the grid and the lookup (the previous release) players still saw grid-sized blocks in the sky and
/// on trunks against the sun, gone at 100% with both on.
pub fn guide_console() -> bool {
    std::env::var_os("DARNER_POSTFX_GUIDE").is_none_or(|v| v != "0")
}

/// The rules digest of a program translated without some of its effects
/// (`rules`: [`super::rules_for`]'s): apart from the plain one, which stays
/// as it was, and with this file's source in it (a scoped source,
/// `crate::scoped_sources`), so a change here translates again only the
/// programs it applies to.
pub fn postfx_key(rules: [u8; 32], strips: Strips) -> [u8; 32] {
    if !strips.any() {
        return rules;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&rules);
    hasher.update(b"postfx strips");
    if strips.overlay || strips.gradient {
        hasher.update(&[strength().unwrap_or(255)]);
    }
    hasher.update(&[
        u8::from(strips.vignette),
        u8::from(strips.overlay),
        u8::from(strips.gradient),
        u8::from(strips.dof),
        u8::from(strips.heat_haze),
    ]);
    hasher.update(&(crate::SCOPED_POSTFX.len() as u64).to_le_bytes());
    hasher.update(crate::SCOPED_POSTFX.as_bytes());
    *hasher.finalize().as_bytes()
}

/// The vignette's guard (the composite and the late composite share an
/// inline vignette block behind one constant): `s_buffer_load_dwordx4 s[d:d+3], _, 544` ; `s_waitcnt` ;
/// `s_cmp_eq_u32 s[d+3], 0` ; `s_cbranch_scc1 +83`. The branch's byte offset.
fn vignette_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(4).find_map(|w| {
        let [load, wait, cmp, branch] = w else { return None };
        if load.name() != Some("s_buffer_load_dwordx4")
            || wait.name() != Some("s_waitcnt")
            || cmp.name() != Some("s_cmp_eq_u32")
            || branch.name() != Some("s_cbranch_scc1")
            || branch.words.first().copied() != Some(GUARD)
        {
            return None;
        }
        let Fields::Smem { data: Some(Operand::Scalar { code: d, dwords: 4 }), offset: 544, .. } = load.fields(native.wave64)
        else {
            return None;
        };
        let Fields::Sop { src, .. } = cmp.fields(native.wave64) else { return None };
        let weight = [Operand::Scalar { code: d.saturating_add(3), dwords: 1 }, Operand::Const(128)];
        (src.as_slice() == weight).then_some((branch.offset, ALWAYS))
    })
}

/// The PostFX composite's screen overlay (`DARNER_NO_SCREEN_OVERLAY=1`): in
/// the composite `97148495`, after the night tint, a whole-screen texture is
/// sampled at the pixel's place (its window from the constants at 1168,
/// 0x490) and blended over the colour by the weight at 1164 (0x48c), whose
/// dword it loads with the three before it at 1152 (0x480):
/// `s_buffer_load_dwordx4 s[d:d+3], _, offset=1152` ... `s_cmp_eq_u32
/// s[d+3], 0` ... `s_cbranch_scc1` over the blend. Returns the branch's byte
/// offset and an unconditional `s_branch` to the same place, so the blend
/// is always left out (as when the title's weight is 0). Between the compare
/// and the branch only vector instructions and waits may come (nothing else
/// writes SCC).
fn find_postfx_overlay_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let load = insns.iter().position(|i| {
        i.name() == Some("s_buffer_load_dwordx4")
            && matches!(i.fields(native.wave64), Fields::Smem { data: Some(Operand::Scalar { dwords: 4, .. }), offset: 1152, .. })
    })?;
    let Fields::Smem { data: Some(Operand::Scalar { code: d, .. }), .. } = insns[load].fields(native.wave64) else {
        return None;
    };
    let weight = [Operand::Scalar { code: d.saturating_add(3), dwords: 1 }, Operand::Const(128)];
    let cmp = load
        + insns[load..].iter().position(|i| {
            i.name() == Some("s_cmp_eq_u32") && matches!(i.fields(native.wave64), Fields::Sop { ref src, .. } if src.as_slice() == weight)
        })?;
    for i in &insns[cmp + 1..] {
        match i.name() {
            Some("s_cbranch_scc1") => {
                let word = *i.words.first()?;
                return Some((i.offset, 0xbf82_0000 | (word & 0xffff)));
            }
            Some(name) if name.starts_with("v_") || name == "s_waitcnt" || name == "s_nop" => {}
            _ => return None,
        }
    }
    None
}

/// The PostFX composite's screen gradient (`DARNER_NO_SCREEN_GRADIENT=1`,
/// the timecycle's `postfx_grad_*`: at night its top is multiplied by 0.1
/// and its bottom by 0.3, with a part the card works out from the picture;
/// the "dark edges" a PS5 patch takes away). In
/// the composites `97148495` a colour from top to bottom (constants from
/// 0x290, sixteen dwords; lerps on the pixel's height, `v_fmac_f32 g, x,
/// v5`) and one from left to right (from 0x2d0; lerps on its width, `...,
/// v4`) are made at the pixel's place, and before the first
/// `s_cbranch_scc1` after the second load the scene's colour is multiplied
/// by both, a channel at a time, in six one-word `v_mul_legacy_f32` (in a
/// row in some variants, among other instructions in others): `a = gv * c`
/// (`gv` last written by a lerp on v5, `c` not) and `a' = a * gh` (`a` last
/// written by one of those, `gh` by a lerp on v4). Returns the six
/// instructions' byte offsets and their replacements, the same multiplies
/// by 1.0 (`a = 1.0 * c`, `a' = 1.0 * a`), so the colour goes on unchanged.
/// Anything else (not three of each, a product taken twice) is left alone.
fn find_postfx_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    // The pixel's height and width the lerps are on: v5 and v4 in most
    // variants, other registers in those with more inputs (seen: six of the
    // thirteen composites of a run, whose gradient stayed while the grid's
    // went, and the sky showed the grid's blocks). Those of v5 and v4 first,
    // then every other pair of registers a one-word `v_fmac_f32` lerps on.
    let mut on: Vec<u32> = insns
        .iter()
        .filter_map(|i| match i.words.as_slice() {
            &[w] if w >> 25 == 0x2b => Some((w >> 9) & 0xff),
            _ => None,
        })
        .collect();
    on.sort_unstable();
    on.dedup();
    let mut pairs = vec![(5, 4)];
    pairs.extend(on.iter().flat_map(|&v| on.iter().map(move |&h| (v, h))).filter(|&(v, h)| v != h && (v, h) != (5, 4)));
    pairs.into_iter().find_map(|(v, h)| gradient_muls_on(native, &insns, v, h))
}

/// [`find_postfx_gradient_muls`] with the height's lerps on `v` and the
/// width's on `h`.
fn gradient_muls_on(native: &NativeProgram, insns: &[gfx10::Instruction], v: u32, h: u32) -> Option<[(usize, u32); 6]> {
    let load16 = |i: &gfx10::Instruction, at: i32| {
        i.name() == Some("s_buffer_load_dwordx16")
            && matches!(i.fields(native.wave64), Fields::Smem { data: Some(Operand::Scalar { dwords: 16, .. }), offset, .. } if offset == at)
    };
    // The two loads in either order (0x2d0 first in a variant seen), the
    // multiplies after the later one.
    let top = insns.iter().position(|i| load16(i, 0x290))?;
    let side = insns.iter().position(|i| load16(i, 0x2d0))?;
    let (start, horizontal) = (top.min(side), top.max(side));
    let end = horizontal + insns[horizontal..].iter().position(|i| i.name() == Some("s_cbranch_scc1"))?;
    let last_writer = |k: usize, r: u32| (start..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    let lerp_on = |k: usize, r: u32, uv: u32| {
        last_writer(k, r).is_some_and(|j| matches!(insns[j].words.as_slice(), &[w] if w >> 25 == 0x2b && (w >> 9) & 0xff == uv))
    };
    // (vdst, vsrc1, src0 as a VGPR) of a one-word VOP2 v_mul_legacy_f32.
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else { return None };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256).then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    let mut firsts: Vec<(usize, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize)> = Vec::new();
    for k in horizontal..end {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some(&(_, c)) = pair.iter().find(|&&(g, c)| lerp_on(k, g, v) && !lerp_on(k, c, v)) {
            firsts.push((k, d, c));
        } else if let Some((a, j)) = pair.iter().find_map(|&(a, w)| {
            let j = last_writer(k, a)?;
            (lerp_on(k, w, h) && firsts.iter().any(|f| f.0 == j)).then_some((a, j))
        }) {
            seconds.push((k, d, a, j));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2; // the inline constant 1.0
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts.iter().copied().chain(seconds.iter().map(|&(k, d, a, _)| (k, d, a))).enumerate() {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

/// The local-exposure grid's copy of the screen gradient, taken out with the
/// composites' ([`postfx_strips_for`]): the PostFX
/// composite picks its local exposure out of a bilateral grid by the
/// brightness of its colour after the gradient, and
/// the luminance grid program `fd055897` builds that grid
/// from the scene multiplied by the same gradient (worked out again from the
/// same constants and lerped on the pixel's place). With the gradient taken
/// out of the composite alone the brightness looked up is not the one the
/// grid was built from: blocks of the grid's size, lighter or darker, show
/// wherever bright and dark meet (the sky at trees, poles, clouds and the
/// sun; seen 2026-11-30). The grid also carries the composite's screen overlay
/// ([`find_grid_overlay_branch`]), which was left in it until 2026-12-11: with the
/// overlay off too, taking the gradient out of the grid alone still left a mismatch
/// (blocks in the sky), and leaving it in showed blocks at treetops. Both go now
/// with the composites' so the brightness the composite looks up is the one the
/// grid was built from (the old grid translation stays available with
/// `DARNER_POSTFX_GRID=0` for A/B). Taken out, it is: three
/// `v_mul_legacy_f32 a = g * c` (`c` last written by an image sample, `g` by
/// a one-word `v_fmac_f32` lerp on one register) and three `a' = a * h` (`a`
/// one of those products, `h` a lerp on another register) in the program,
/// made multiplies by 1.0 as in [`find_postfx_gradient_muls`]. Anything else
/// is left alone.
fn find_grid_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let last_writer = |k: usize, r: u32| (0..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    // The register a one-word `v_fmac_f32` that last wrote `r` lerps on.
    let lerp_on = |k: usize, r: u32| {
        last_writer(k, r).and_then(|j| match insns[j].words.as_slice() {
            &[w] if w >> 25 == 0x2b => Some((w >> 9) & 0xff),
            _ => None,
        })
    };
    let sampled = |k: usize, r: u32| last_writer(k, r).is_some_and(|j| insns[j].words.first().is_some_and(|w| w >> 26 == 0x3c));
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else { return None };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256).then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    // (index, vdst, colour, lerp register) and (index, vdst, product, its first's index, lerp register).
    let mut firsts: Vec<(usize, u32, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize, u32)> = Vec::new();
    for k in 0..insns.len() {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some((c, x)) = pair.iter().find_map(|&(g, c)| Some((c, lerp_on(k, g).filter(|_| sampled(k, c))?))) {
            firsts.push((k, d, c, x));
        } else if let Some((a, j, y)) = pair.iter().find_map(|&(a, h)| {
            let j = last_writer(k, a)?;
            firsts.iter().any(|f| f.0 == j).then_some(())?;
            Some((a, j, lerp_on(k, h)?))
        }) {
            seconds.push((k, d, a, j, y));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let (x, y) = (firsts[0].3, seconds[0].4);
    if x == y || firsts.iter().any(|f| f.3 != x) || seconds.iter().any(|s| s.4 != y) {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2; // the inline constant 1.0
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts
        .iter()
        .map(|&(k, d, c, _)| (k, d, c))
        .chain(seconds.iter().map(|&(k, d, a, _, _)| (k, d, a)))
        .enumerate()
    {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

/// The local-exposure grid's copy of the screen overlay (`DARNER_NO_SCREEN_OVERLAY=1`):
/// right after its gradient multiplies ([`find_grid_gradient_muls`]) the grid `fd055897`
/// blends the same whole-screen texture over the colour as the composite does (its
/// weight with the same radial falloff, an `image_sample_lz`, three `v_fmac_f32`
/// lerps toward it), behind an `s_cbranch_vccnz` over the whole blend. The composite
/// picks its local exposure by the brightness of its colour after the overlay, so with
/// the overlay taken out of the composite alone, blocks of the grid's size show where
/// bright meets dark (the sky at treetops; 2026-12-11). Returns the branch's byte offset
/// and an unconditional `s_branch` to the same place. Anything else is left alone.
fn find_grid_overlay_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    let muls = find_grid_gradient_muls(native)?;
    let last = muls.iter().map(|&(at, _)| at).max()?;
    let insns = gfx10::decode(&native.code).ok()?;
    let k = insns.iter().position(|i| i.offset == last)?;
    let branch = insns.get(k + 1)?;
    let &[w] = branch.words.as_slice() else { return None };
    if w >> 16 != 0xbf87 {
        return None;
    }
    let target = branch.offset as i64 + 4 + 4 * i64::from(w as u16 as i16);
    let over: Vec<&gfx10::Instruction> = insns[k + 2..].iter().take_while(|i| (i.offset as i64) < target).collect();
    if over.last().is_none_or(|i| i.offset as i64 + 4 * i.words.len() as i64 != target) {
        return None;
    }
    let samples = over.iter().filter(|i| i.name() == Some("image_sample_lz")).count();
    let lerps = over.iter().filter(|i| i.name() == Some("v_fmac_f32")).count();
    let exps = over.iter().filter(|i| i.name() == Some("v_exp_f32")).count();
    (samples == 1 && lerps >= 3 && exps == 2).then(|| (branch.offset, 0xbf82_0000 | (w & 0xffff)))
}

/// Whether `i` may write VGPR `r` (by encoding; memory loads counted as
/// writing four registers, so that a doubt never makes a match).
fn writes_vgpr(i: &gfx10::Instruction, r: u32) -> bool {
    let Some(&w) = i.words.first() else {
        return false;
    };
    let w1 = i.words.get(1).copied().unwrap_or(0);
    let span = |base: u32, n: u32| (base..base + n).contains(&r);
    if w >> 31 == 0 {
        // VOP2, VOP1 (0x3f; v_readfirstlane writes an SGPR), VOPC (0x3e: VCC).
        return match w >> 25 {
            0x3e => false,
            0x3f => (w >> 9) & 0xff != 2 && (w >> 17) & 0xff == r,
            _ => (w >> 17) & 0xff == r,
        };
    }
    match w >> 26 {
        0x35 => (w >> 16) & 0x3ff >= 0x100 && w & 0xff == r, // VOP3 (compares write SGPRs)
        0x33 => w & 0xff == r,                               // VOP3P
        0x32 => (w >> 18) & 0xff == r,                       // VINTRP
        0x3c => span((w1 >> 8) & 0xff, ((w >> 8) & 0xf).count_ones().max(1)), // MIMG
        0x38 => span((w1 >> 8) & 0xff, 4),                   // MUBUF / MTBUF
        0x36 | 0x37 => span(w1 >> 24, 4),                    // DS, FLAT / GLOBAL
        _ => false,
    }
}

/// Original colour operand for each of the six edge multiplies, and
/// the three RGB accumulates within the overlay branch.
#[derive(Default)]
pub(super) struct Darkening {
    pub factor: f32,
    pub gradient: Option<[(usize, u32); 6]>,
    pub overlay: Option<[usize; 3]>,
}

impl Darkening {
    pub fn for_program(native: &NativeProgram) -> Self {
        let strips = STRIPS.get();
        if !strips.gradient && !strips.overlay {
            return Self::default();
        }
        let Some(percent) = strength() else { return Self::default() };
        Self {
            factor: f32::from(percent) / 100.0,
            gradient: strips.gradient.then(|| gradient_muls(native)).flatten(),
            overlay: strips.overlay.then(|| overlay_accumulates(native)).flatten(),
        }
    }

    pub fn color_first(&self, inst: &gfx10::Instruction) -> Option<bool> {
        let &(_, neutral) = self.gradient.as_ref()?.iter().find(|(offset, _)| *offset == inst.offset)?;
        // The existing neutral patch puts the colour in source 1, even
        // when the compiler swapped the operands in the original program.
        let color = (neutral >> 9) & 255;
        let word = inst.words[0];
        if word & 511 == 256 + color {
            Some(true)
        } else if (word >> 9) & 255 == color {
            Some(false)
        } else {
            None
        }
    }
}

fn overlay_accumulates(native: &NativeProgram) -> Option<[usize; 3]> {
    let (at, branch) = find_postfx_overlay_branch(native).or_else(|| find_grid_overlay_branch(native))?;
    let end = at + 4 + 4 * usize::try_from(branch as u16 as i16).ok()?;
    let code = gfx10::decode(&native.code).ok()?;
    let sample = code.iter().rposition(|i| i.offset > at && i.offset < end &&
        i.name().is_some_and(|n| n.starts_with("image_sample")))?;
    let mut rgb = code[sample + 1..].iter().filter(|i| i.offset < end)
        .filter(|i| i.name() == Some("v_fmac_f32")).rev();
    let [b, g, r] = [rgb.next()?, rgb.next()?, rgb.next()?];
    let sources = |i: &gfx10::Instruction| {
        let w = i.words[0];
        [w & 511, 256 + ((w >> 9) & 255)]
    };
    // Require a shared vector blend weight. Leave unrelated FMAs alone.
    sources(r).into_iter().any(|v| v >= 256 && sources(g).contains(&v) && sources(b).contains(&v))
        .then_some([r.offset, g.offset, b.offset])
}

/// The gradient multiplies [`apply`] makes into multiplies by 1.0
/// in `native`: the composite's or the grid's.
fn gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    find_postfx_gradient_muls(native).or_else(|| find_grid_gradient_muls(native))
}

/// Depth of field (`DARNER_NO_DOF=1`): the programs that need a pixel's
/// circle of confusion work it out inline and end with a clamp to 23 pixels,
/// `v_med3_f32 coc, x, low, 23.0`, `low` being -23.0 (`s_mov_b32 low, -23.0`
/// earlier) or, where one side only is wanted, 0. Each such clamp becomes
/// `v_mov_b32 coc, 0` and two `s_nop` (the same three dwords): everything is
/// in focus. The branches that skip the sum already give 0. Seen in
/// the colour and CoC copy and downsample, the tile
/// classifications, the depth-of-field temporal resolves and some composites.
fn dof_clamps(native: &NativeProgram) -> Vec<(usize, u32)> {
    const MAX: u32 = 0x41b8_0000; // 23.0
    const MIN: u32 = 0xc1b8_0000; // -23.0
    const LITERAL: u32 = 0xff;
    const ZERO: u32 = 0x80; // the inline constant 0
    const NOP: u32 = 0xbf80_0000;
    if !matches!(native.stage, HwStage::Ps | HwStage::Cs) {
        return Vec::new();
    }
    let Ok(insns) = gfx10::decode(&native.code) else {
        return Vec::new();
    };
    let mut lows: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for i in &insns {
        match *i.words.as_slice() {
            // s_mov_b32 s<d>, -23.0
            [w, MIN] if w & 0xff80_ffff == 0xbe80_03ff => lows.push((w >> 16) & 0x7f),
            // v_med3_f32, no abs, clamp or output modifiers
            [w0, w1, MAX] if w0 >> 8 == 0x00d5_5700 && w1 >> 27 == 0 => {
                let (low, high) = ((w1 >> 9) & 0x1ff, (w1 >> 18) & 0x1ff);
                if high == LITERAL && (low == ZERO || lows.contains(&low)) {
                    let mov = 0x7e00_0200 | ((w0 & 0xff) << 17) | ZERO;
                    out.extend([(i.offset, mov), (i.offset + 4, NOP), (i.offset + 8, NOP)]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Heat haze (`DARNER_NO_HEAT_HAZE=1`) in the early composites that shimmer
/// the picture (`PS_EarlyComposite_HeatHaze_*`: simple, double and their
/// downsampling forms). Each tests the haze's strength (the two dwords at
/// 0x118 of its constants), puts the undistorted place of the pixel into the
/// registers it exports, and guards its whole distortion (eight samples of
/// spherical noise moving the place) with `s_cbranch_vccnz` over it:
/// `s_buffer_load_dwordx2 _, _, 0x118` ; `s_waitcnt` ; `s_or_b32` ;
/// `s_cmp_lg_u32` ; `s_cselect_b32` ; `v_mov_b32` ; `v_cmp_eq_u32` ;
/// `v_mov_b32` ; `v_mov_b32` ; `s_andn2_b64` ; `s_cbranch_vccnz`. That
/// branch becomes an `s_branch` to the same place: the program's own path
/// for a strength of 0, the rest of the early composite as it was.
fn early_composite_haze_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    const SHAPE: [&str; 11] = [
        "s_buffer_load_dwordx2",
        "s_waitcnt",
        "s_or_b32",
        "s_cmp_lg_u32",
        "s_cselect_b32",
        "v_mov_b32",
        "v_cmp_eq_u32",
        "v_mov_b32",
        "v_mov_b32",
        "s_andn2_b64",
        "s_cbranch_vccnz",
    ];
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(SHAPE.len()).find_map(|w| {
        if w.iter().zip(SHAPE).any(|(i, name)| i.name() != Some(name)) {
            return None;
        }
        let (load, branch) = (&w[0], &w[10]);
        let Fields::Smem { data: Some(Operand::Scalar { dwords: 2, .. }), offset: 0x118, .. } = load.fields(native.wave64)
        else {
            return None;
        };
        let &[word] = branch.words.as_slice() else { return None };
        // A forward branch (`s_cbranch_vccnz` is 0xbf87).
        let rel = word & 0xffff;
        (word >> 16 == 0xbf87 && rel != 0 && rel < 0x8000).then_some((branch.offset, 0xbf82_0000 | rel))
    })
}

/// Heat haze (`DARNER_NO_HEAT_HAZE=1`) in the scattering programs that
/// shimmer the sky (`CS_ApplyDiffusionInScattering_HeatHaze` and its
/// indirect form). Their lanes split into a no-haze `if` (`v_mov_b32 v<h>,
/// 0` ; `s_waitcnt`) and a haze `else` (`s_andn2_b64 exec, s[save], exec` ;
/// `s_cbranch_execz` over six samples of spherical noise, under the haze's
/// least amplitude, 1e-5, which `v_cmpx_lt_f32` tests), and both go on to
/// the atmosphere's in-scattering. The guard that sends lanes to the `if`
/// is made to send every lane there: `s_and_saveexec_b64 s[d:d+1], vcc`
/// becomes `s_mov_b64 s[d:d+1], exec` (vcc stays as it was), and
/// `v_cmpx_eq_u32 exec, 0, v<m>` becomes `s_nop` (exec already holds the
/// saved lanes). The haze is 0, its distortion is skipped, and the sky's
/// scattering stays.
fn scattering_haze_guard(native: &NativeProgram) -> Option<(usize, u32)> {
    const THRESHOLD: u32 = 0x3727_c5ac; // 1e-5
    const NOP: u32 = 0xbf80_0000;
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    if !insns.iter().any(|i| i.name() == Some("v_cmpx_lt_f32") && matches!(i.words.as_slice(), [_, THRESHOLD])) {
        return None;
    }
    insns.windows(6).find_map(|w| {
        let [guard, skip_if, zero, wait, flip, skip_else] = w else { return None };
        if skip_if.name() != Some("s_cbranch_execz")
            || skip_if.words.first().copied() != Some(0xbf88_0002)
            || zero.name() != Some("v_mov_b32")
            || !matches!(zero.words.as_slice(), &[z] if z & 0xfe01_ffff == 0x7e00_0280)
            || wait.name() != Some("s_waitcnt")
            || flip.name() != Some("s_andn2_b64")
            || skip_else.name() != Some("s_cbranch_execz")
        {
            return None;
        }
        // The `else` skips the noise: a long forward branch.
        let &[else_word] = skip_else.words.as_slice() else { return None };
        let rel = else_word & 0xffff;
        if else_word >> 16 != 0xbf88 || !(0x100..0x8000).contains(&rel) {
            return None;
        }
        let &[g] = guard.words.as_slice() else { return None };
        if guard.name() == Some("s_and_saveexec_b64") && g & 0xff80_ffff == 0xbe80_246a {
            // s_mov_b64 s[d:d+1], exec
            return Some((guard.offset, 0xbe80_047e | (((g >> 16) & 0x7f) << 16)));
        }
        if guard.name() == Some("v_cmpx_eq_u32") && g & 0xfffe_00ff == 0x7da4_0080 {
            return Some((guard.offset, NOP));
        }
        None
    })
}

/// The heat haze's one change in `native`: the early composite's or the
/// scattering program's.
fn haze_patch(native: &NativeProgram) -> Option<(usize, u32)> {
    early_composite_haze_branch(native).or_else(|| scattering_haze_guard(native))
}

/// Every word `strips` changes in `native`: byte offset and replacement.
/// All are found in the program as it was.
fn patches(native: &NativeProgram, strips: Strips) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    if strips.vignette {
        out.extend(vignette_branch(native));
    }
    if strips.overlay {
        out.extend(find_postfx_overlay_branch(native).or_else(|| find_grid_overlay_branch(native)));
    }
    if strips.gradient {
        out.extend(gradient_muls(native).into_iter().flatten());
    }
    if strips.dof {
        out.extend(dof_clamps(native));
    }
    if strips.heat_haze {
        out.extend(haze_patch(native));
    }
    out
}

/// Patches `native` with what [`with_postfx_strips`] asks.
pub(super) fn apply(native: &mut NativeProgram) {
    let mut strips = STRIPS.get();
    if strength().is_some() {
        // Keep the original instructions and scale their operands during lowering.
        strips.gradient = false;
        strips.overlay = false;
    }
    for (at, word) in patches(native, strips) {
        native.code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// Which of `asked` change something in the program of `container`: the
/// composite's, or for the gradient also the local-exposure grid's compute
/// program that carries a copy of it.
pub fn postfx_strips_for(container: &[u8], asked: Strips) -> Strips {
    const GRID: &[u8] = b"ComputeLuminanceBilateralGrid";
    let none = Strips::default();
    // (cheap tests first: this is asked of every shader while a switch is on)
    let composite = container.len() <= 16_384 && container.windows(9).any(|w| w == b"Composite");
    // The grid loses what the composites lose (its copies of the gradient and the overlay),
    // so the brightness the composite looks it up by is the one it was built from. Without
    // this, turning off F1's dark screen edges and screen overlay leaves square grid-sized
    // blocks in the sky around treetops and birds. `DARNER_POSTFX_GRID=0` keeps the old
    // grid translation for A/B.
    let grid_on =
        strength().is_some() || std::env::var_os("DARNER_POSTFX_GRID").is_none_or(|v| v != "0");
    let grid = (asked.gradient || asked.overlay)
        && grid_on
        && !guide_console()
        && container.len() <= 65_536
        && container.windows(GRID.len()).any(|w| w == GRID);
    // (the names of the programs that work out a circle of confusion)
    const DOF: [&[u8]; 5] = [b"CoC", b"DOF", b"Composite", b"TileDownsample", b"Downsample8x8"];
    let dof = asked.dof && container.len() <= 16_384 && DOF.iter().any(|n| container.windows(n.len()).any(|w| w == *n));
    let haze = asked.heat_haze && container.len() <= 16_384 && container.windows(8).any(|w| w == b"HeatHaze");
    if !asked.any() || !composite && !grid && !dof && !haze {
        return none;
    }
    let Ok(c) = Container::parse(container) else { return none };
    let Some(dxil) = c.part(FourCC::DXIL) else { return none };
    let Ok(programs) = crate::native_programs(dxil.data) else { return none };
    let has = |find: &dyn Fn(&NativeProgram) -> bool| programs.iter().any(find);
    // With the guide (`guide_console`) the grid keeps the console's gradient and overlay, and
    // only the hand-written composite (`shaders/replace/7c649c422f6208e4`) looks its exposure
    // up by that colour while drawing its own without them. A translated composite cannot
    // split the two: losing (or scaling) them there looked the exposure up by another colour
    // than the grid's and brought the sky's blocks back around wires and treetops (#1140).
    // Translated composites keep both, as the grid does.
    let composite_colour = composite && !guide_console();
    Strips {
        vignette: asked.vignette && composite && has(&|p| vignette_branch(p).is_some()),
        overlay: asked.overlay
            && has(&|p| {
                if strength().is_some() {
                    return (composite_colour && p.stage == HwStage::Ps || grid && p.stage == HwStage::Cs)
                        && overlay_accumulates(p).is_some();
                }
                composite_colour && find_postfx_overlay_branch(p).is_some() || grid && find_grid_overlay_branch(p).is_some()
            }),
        gradient: asked.gradient
            && has(&|p| composite_colour && find_postfx_gradient_muls(p).is_some() || grid && find_grid_gradient_muls(p).is_some()),
        dof: dof && has(&|p| !dof_clamps(p).is_empty()),
        heat_haze: haze && has(&|p| haze_patch(p).is_some()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written programs of the shapes looked for.
    const ENDPGM: u32 = 0xbf81_0000;
    const NOP: u32 = 0xbf80_0000;
    const WAIT: u32 = 0xbf8c_0000;
    const SCC1: u32 = 0xbf85_0000;
    const VIGNETTE: Strips = Strips { vignette: true, overlay: false, gradient: false, dof: false, heat_haze: false };
    const OVERLAY: Strips = Strips { vignette: false, overlay: true, gradient: false, dof: false, heat_haze: false };
    const GRADIENT: Strips = Strips { vignette: false, overlay: false, gradient: true, dof: false, heat_haze: false };
    const DOF: Strips = Strips { vignette: false, overlay: false, gradient: false, dof: true, heat_haze: false };
    const HEAT_HAZE: Strips = Strips { vignette: false, overlay: false, gradient: false, dof: false, heat_haze: true };
    const ALL: Strips = Strips { vignette: true, overlay: true, gradient: true, dof: true, heat_haze: true };

    #[test]
    fn replacement_flags_follow_the_f1_switches() {
        assert_eq!(strip_flags(ALL, None), 0b111);
        assert_eq!(strip_flags(VIGNETTE, None), 0b100);
        assert_eq!(strip_flags(OVERLAY, None), 0b010);
        assert_eq!(strip_flags(GRADIENT, None), 0b001);
        // Scaled: the percent plus one in bits 3..10, the strip bits clear.
        assert_eq!(strip_flags(ALL, Some(0)), 0b100 | (1 << 3));
        assert_eq!(strip_flags(ALL, Some(50)), 0b100 | (51 << 3));
        assert_eq!(strip_flags(VIGNETTE, Some(100)), 0b100, "at 100 nothing is scaled");
    }

    #[test]
    fn the_circle_of_confusion_clamps_become_zero() {
        // `s_mov_b32 s8, -23.0` ; `v_med3_f32 v1, v2, s8, 23.0` ;
        // `v_med3_f32 v7, v7, 0, 23.0` ; one from s9, which holds no -23.0.
        let words = [
            0xbe88_03ff, 0xc1b8_0000,
            0xd557_0001, 0x03fc_1102, 0x41b8_0000,
            0xd557_0007, 0x03fd_0107, 0x41b8_0000,
            0xd557_0002, 0x03fc_1302, 0x41b8_0000,
            ENDPGM,
        ];
        let mut p = program(HwStage::Ps, &words);
        let found = patches(&p, DOF);
        assert_eq!(found, [(8, 0x7e02_0280), (12, NOP), (16, NOP), (20, 0x7e0e_0280), (24, NOP), (28, NOP)]);
        assert!(patches(&p, VIGNETTE).is_empty());
        with_postfx_strips(DOF, || apply(&mut p));
        assert_eq!(names(&p, &[found[0], found[3]]), ["v_mov_b32"; 2]);
    }

    fn program(stage: HwStage, words: &[u32]) -> NativeProgram {
        NativeProgram {
            stage,
            wave64: true,
            vgprs: 64,
            layout: Vec::new(),
            used: Vec::new(),
            io: Default::default(),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    /// `s_buffer_load_dwordx4` (op 10) or `x16` (op 12) into `s[sdata..]`.
    fn load(op: u32, sdata: u32, offset: u32) -> [u32; 2] {
        [0xf400_0000 | op << 18 | sdata << 6, 0xfa00_0000 | offset]
    }

    /// A guard: the load, the wait, `s_cmp_eq_u32 s11, 0`, a branch of
    /// `skip` dwords, and room for it to land in.
    fn guarded(offset: u32, skip: u32) -> NativeProgram {
        let mut words = load(10, 8, offset).to_vec();
        words.extend([WAIT, 0xbf06_800b, SCC1 | skip]);
        words.resize(words.len() + skip as usize, NOP);
        words.push(ENDPGM);
        program(HwStage::Ps, &words)
    }

    /// One-word VOP2 with a VGPR `src0`: `v_mul_legacy_f32` 7, `v_fmac_f32` 43.
    fn vop2(op: u32, vdst: u32, src0: u32, vsrc1: u32) -> u32 {
        op << 25 | vdst << 17 | vsrc1 << 9 | (256 + src0)
    }

    /// The composite's gradient: lerps on v5 into v10..13 and on v4 into
    /// v13..16, the colour v0..3 multiplied by both.
    fn composite() -> NativeProgram {
        composite_on(5, 4)
    }

    /// As [`composite`], the height's lerps on `v` and the width's on `h`.
    fn composite_on(v: u32, h: u32) -> NativeProgram {
        let mut words = load(12, 16, 0x290).to_vec();
        words.extend(load(12, 32, 0x2d0));
        words.push(WAIT);
        for c in 0..3 {
            words.push(vop2(43, 10 + c, 20, v));
            words.push(vop2(43, 13 + c, 21, h));
        }
        for c in 0..3 {
            words.push(vop2(7, 30 + c, 10 + c, c));
            words.push(vop2(7, 33 + c, 30 + c, 13 + c));
        }
        words.extend([SCC1, ENDPGM]);
        program(HwStage::Ps, &words)
    }

    /// The grid's copy: the colour sampled into v0..3 (`image_sample`),
    /// lerps on v40 and v41.
    fn grid() -> NativeProgram {
        let mut words = vec![0xf080_0708, 0x0000_0008, WAIT];
        for c in 0..3 {
            words.push(vop2(43, 10 + c, 20, 40));
            words.push(vop2(43, 13 + c, 21, 41));
        }
        for c in 0..3 {
            words.push(vop2(7, 30 + c, 10 + c, c));
            words.push(vop2(7, 33 + c, 30 + c, 13 + c));
        }
        words.push(ENDPGM);
        program(HwStage::Cs, &words)
    }

    #[test]
    fn only_scale_overlay_rgb_with_a_shared_weight() {
        let mut p = guarded(0x480, 6);
        let words = [0xf080_0708, 0x0000_0008, WAIT, vop2(43, 0, 10, 20), vop2(43, 1, 11, 20), vop2(43, 2, 12, 20)];
        for (i, word) in words.iter().enumerate() {
            let at = 20 + 4 * i;
            p.code[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(overlay_accumulates(&p), Some([32, 36, 40]));
        p.code[40..44].copy_from_slice(&vop2(43, 2, 12, 21).to_le_bytes());
        assert_eq!(overlay_accumulates(&p), None);
    }

    #[test]
    fn both_gradient_stages_preserve_the_color_operand() {
        for native in [composite(), grid()] {
            let sites = Darkening { factor: 0.5, gradient: gradient_muls(&native), overlay: None };
            let code = gfx10::decode(&native.code).unwrap();
            let operands: Vec<_> = code.iter().filter_map(|i| sites.color_first(i)).collect();
            assert_eq!(operands, [false, true, false, true, false, true]);
        }
    }

    fn names(p: &NativeProgram, at: &[(usize, u32)]) -> Vec<&'static str> {
        let insns = gfx10::decode(&p.code).unwrap();
        at.iter().map(|&(a, _)| insns.iter().find(|i| i.offset == a).unwrap().name().unwrap()).collect()
    }

    #[test]
    fn the_vignette_guard_becomes_a_branch_only_when_asked() {
        let mut p = guarded(544, 83);
        let original = p.code.clone();
        apply(&mut p);
        with_postfx_strips(OVERLAY, || apply(&mut p));
        assert_eq!(p.code, original);
        with_postfx_strips(VIGNETTE, || apply(&mut p));
        assert_eq!(p.code[16..20], ALWAYS.to_le_bytes());
        assert_eq!(p.code[..16], original[..16]);
        assert_eq!(p.code[20..], original[20..]);
        assert_eq!(gfx10::decode(&p.code).unwrap()[3].name(), Some("s_branch"));
        assert!(patches(&guarded(540, 83), VIGNETTE).is_empty());
    }

    #[test]
    fn the_overlay_blend_is_branched_over() {
        let p = guarded(1152, 7);
        assert_eq!(patches(&p, OVERLAY), [(16, 0xbf82_0007)]);
        assert!(patches(&p, VIGNETTE).is_empty());
        assert!(patches(&guarded(1156, 7), OVERLAY).is_empty());
    }

    #[test]
    fn the_gradient_multiplies_become_multiplies_by_one() {
        for mut p in [composite(), grid()] {
            let found = patches(&p, GRADIENT);
            assert_eq!(found.len(), 6);
            assert_eq!(names(&p, &found), ["v_mul_legacy_f32"; 6]);
            // src0 is the inline 1.0, vsrc1 what was multiplied.
            assert!(found.iter().all(|&(_, w)| w & 0x1ff == 0xf2));
            let sources: Vec<u32> = found.iter().map(|&(_, w)| (w >> 9) & 0xff).collect();
            assert_eq!(sources, [0, 1, 2, 30, 31, 32]);
            with_postfx_strips(GRADIENT, || apply(&mut p));
            assert_eq!(names(&p, &found), ["v_mul_legacy_f32"; 6]);
        }
    }

    /// A composite with more inputs has the pixel's place in other
    /// registers; its gradient goes too (else the grid's goes alone and the
    /// sky shows the grid's blocks).
    #[test]
    fn the_gradient_is_found_on_any_two_position_registers() {
        for (v, h) in [(9, 6), (4, 5), (40, 41)] {
            let p = composite_on(v, h);
            let found = patches(&p, GRADIENT);
            assert_eq!(found.len(), 6, "lerps on v{v} and v{h}");
            let sources: Vec<u32> = found.iter().map(|&(_, w)| (w >> 9) & 0xff).collect();
            assert_eq!(sources, [0, 1, 2, 30, 31, 32]);
        }
        // The same register for both is no gradient.
        assert!(patches(&composite_on(9, 9), GRADIENT).is_empty());
    }

    #[test]
    fn a_gradient_short_of_three_channels_is_left_alone() {
        let mut p = grid();
        // The last multiply becomes `s_nop`.
        let last = p.code.len() - 8;
        p.code[last..last + 4].copy_from_slice(&NOP.to_le_bytes());
        assert!(patches(&p, GRADIENT).is_empty());
    }

    /// Only a program something is left out of gets a key of its own, and
    /// each effect another one.
    #[test]
    fn the_key_changes_only_for_a_program_with_strips() {
        let rules = [7u8; 32];
        assert_eq!(postfx_key(rules, Strips::default()), rules);
        let keys = [VIGNETTE, OVERLAY, GRADIENT, DOF, HEAT_HAZE].map(|s| postfx_key(rules, s));
        for (i, a) in keys.iter().enumerate() {
            assert_ne!(*a, rules);
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn nothing_is_stripped_from_what_is_no_container() {
        assert_eq!(postfx_strips_for(b"Composite", ALL), Strips::default());
        assert_eq!(postfx_strips_for(b"ComputeLuminanceBilateralGrid", ALL), Strips::default());
        assert_eq!(postfx_strips_for(b"HeatHaze", ALL), Strips::default());
    }

    /// `words` and room after them for a branch of `skip` dwords to land in.
    fn padded(stage: HwStage, words: &[u32], skip: usize) -> NativeProgram {
        let mut words = words.to_vec();
        words.resize(words.len() + skip, NOP);
        words.push(ENDPGM);
        program(stage, &words)
    }

    /// The early composite's guard over its distortion becomes an `s_branch`
    /// to the same place, and only with the heat haze left out.
    #[test]
    fn the_early_composite_takes_its_no_haze_path() {
        let shape = [
            0xf424_0016, 0xfa00_0118, // s_buffer_load_dwordx2 s[0:1], s[44:47], 0x118
            WAIT,
            0x8800_0100, // s_or_b32 s0, s0, s1
            0xbf07_8000, // s_cmp_lg_u32 s0, 0
            0x8500_80c1, // s_cselect_b32 s0, -1, 0
            0x7e0a_0200, // v_mov_b32 v5, s0
            0x7d84_0ac1, // v_cmp_eq_u32 vcc, -1, v5
            0x7e0a_0302, // v_mov_b32 v5, v2
            0x7e0e_0300, // v_mov_b32 v7, v0
            0x8aea_6a7e, // s_andn2_b64 vcc, exec, vcc
            0xbf87_012a, // s_cbranch_vccnz +0x12a
        ];
        let mut p = padded(HwStage::Ps, &shape, 0x12a);
        assert!(patches(&p, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&p, HEAT_HAZE);
        assert_eq!(found, [(44, 0xbf82_012a)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut p));
        assert_eq!(names(&p, &found), ["s_branch"]);
        // Constants elsewhere than 0x118 are some other test.
        let mut other = shape;
        other[1] = 0xfa00_0120;
        assert!(patches(&padded(HwStage::Ps, &other, 0x12a), HEAT_HAZE).is_empty());
        // The same code in a compute program is no early composite.
        assert!(patches(&padded(HwStage::Cs, &shape, 0x12a), HEAT_HAZE).is_empty());
    }

    /// The scattering programs send every lane down their no-haze `if`: the
    /// direct one by `s_mov_b64 s[d:d+1], exec` in place of its
    /// `s_and_saveexec_b64`, the indirect one by `s_nop` in place of its
    /// `v_cmpx_eq_u32`; without the haze's threshold nothing changes.
    #[test]
    fn the_scattering_lanes_all_take_the_no_haze_branch() {
        let tail = [
            0xbf88_0002, // s_cbranch_execz +2
            0x7e12_0280, // v_mov_b32 v9, 0
            0xbf8c_3f70, // s_waitcnt vmcnt(0)
            0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
            0xbf88_015e, // s_cbranch_execz +0x15e
            0x7c22_24ff, 0x3727_c5ac, // v_cmpx_lt_f32 exec, 1e-5, v18
        ];
        let with = |guard: u32| [&[guard][..], &tail].concat();
        // s_and_saveexec_b64 s[74:75], vcc
        let mut direct = padded(HwStage::Cs, &with(0xbeca_246a), 0x15e);
        assert!(patches(&direct, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&direct, HEAT_HAZE);
        assert_eq!(found, [(0, 0xbeca_047e)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut direct));
        assert_eq!(names(&direct, &found), ["s_mov_b64"]);
        // v_cmpx_eq_u32 exec, 0, v8
        let mut indirect = padded(HwStage::Cs, &with(0x7da4_1080), 0x15e);
        let found = patches(&indirect, HEAT_HAZE);
        assert_eq!(found, [(0, NOP)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut indirect));
        assert_eq!(names(&indirect, &found), ["s_nop"]);
        // No 1e-5 threshold: some other program.
        let mut words = with(0xbeca_246a);
        words.truncate(words.len() - 2);
        assert!(patches(&padded(HwStage::Cs, &words, 0x15e), HEAT_HAZE).is_empty());
    }

    /// `DARNER_POSTFX_SAVED=<folder>` (a run's `DARNER_SHADER_SAVE`): every
    /// composite there that loses its vignette loses its gradient too.
    #[test]
    fn saved_composites_lose_their_gradient() {
        let Some(dir) = std::env::var_os("DARNER_POSTFX_SAVED") else { return };
        // (with the guide, on by default, translated composites keep their gradient: #1140)
        if guide_console() {
            return;
        }
        let (mut both, mut missed) = (0, Vec::new());
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".pixel.cdxil") {
                continue;
            }
            let bytes = std::fs::read(e.path()).unwrap();
            // (a composite with no gradient has neither load)
            let s = postfx_strips_for(&bytes, Strips { vignette: true, gradient: true, ..Strips::default() });
            if s.vignette && has_gradient_loads(&bytes) {
                if s.gradient { both += 1 } else { missed.push(name) }
            }
        }
        eprintln!("composites with both: {both}");
        assert!(missed.is_empty(), "the gradient not found in {missed:?}");
    }

    /// The saved local-exposure grid loses both copies the composites lose: its
    /// gradient's six multiplies and the branch over its overlay blend.
    #[test]
    fn the_saved_grid_loses_its_gradient_and_overlay() {
        let Some(dir) = std::env::var_os("DARNER_POSTFX_SAVED") else { return };
        // (`DARNER_POSTFX_GRID=0` keeps the old grid translation; default strips it)
        if std::env::var_os("DARNER_POSTFX_GRID").is_some_and(|v| v == "0") || guide_console() {
            return;
        }
        let bytes = std::fs::read(std::path::Path::new(&dir).join("fd46520032208bed.compute.cdxil")).unwrap();
        let all = Strips { vignette: true, overlay: true, gradient: true, dof: false, heat_haze: false };
        let s = postfx_strips_for(&bytes, all);
        assert!(s.gradient && s.overlay && !s.vignette, "{s:?}");
        let c = Container::parse(&bytes).unwrap();
        let programs = crate::native_programs(c.part(FourCC::DXIL).unwrap().data).unwrap();
        let p = programs.iter().find(|p| p.stage == HwStage::Cs).unwrap();
        let (at, word) = find_grid_overlay_branch(p).unwrap();
        assert_eq!(word >> 16, 0xbf82);
        assert_eq!(patches(p, all).len(), 7, "six multiplies and the branch at {at:#x}");
        // Only the overlay asked: the branch alone.
        assert_eq!(patches(p, OVERLAY), [(at, word)]);
    }

    /// Whether the pixel program in `container` loads both of the gradient's
    /// constant blocks (0x290 and 0x2d0).
    fn has_gradient_loads(container: &[u8]) -> bool {
        let Ok(c) = Container::parse(container) else { return false };
        let Some(part) = c.part(FourCC::DXIL) else { return false };
        let Ok(programs) = crate::native_programs(part.data) else { return false };
        programs.iter().filter(|p| p.stage == HwStage::Ps).any(|p| {
            let Ok(insns) = gfx10::decode(&p.code) else { return false };
            let at = |o: i32| {
                insns.iter().any(|i| i.name() == Some("s_buffer_load_dwordx16") && matches!(i.fields(p.wave64), Fields::Smem { offset, .. } if offset == o))
            };
            at(0x290) && at(0x2d0)
        })
    }
}
