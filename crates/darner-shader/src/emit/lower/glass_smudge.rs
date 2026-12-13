//! Unbaking glass smudges from forward RT-reflective glass pixel shaders for DLSS Ray
//! Reconstruction (`DLSS.TransparencyLayer` and `DLSS.TransparencyLayerMvecs`).
//!
//! Forward glass pixel shaders compute both the diffuse surface smudges/dust (`diffuse_lit *
//! smudge_alpha * albedo`) and the RT glass reflection (`specular_rt`) inside the same dual-source
//! pixel shader, baking the smudges straight into HDR `Color`. In motion, reflected trees move
//! with the virtual specular motion vectors while the smudges move with the glass pane, so DLSS-RR
//! blurs the reflected trees wherever smudges cover the glass.
//!
//! When `DARNER_RR=1`, this pass matches two structural families of dual-source forward RT glass
//! pixel shaders:
//! 1. Standard forward glass (`v_fma_f32(dmul, albedo, spec)` followed by `v_mul_legacy_f32` fade).
//! 2. Breakable / crack-capable glass (`v_mul_legacy_f32(dmul, albedo)` accumulated by `v_fmac_f32`,
//!    followed by `v_fma_mix_f32` half-float fade and an optional broken-glass `v_cndmask_b32` phi).
//!
//! Both families guard the `0x001340` alpha reflection texture sample (`image_sample*`) with
//! `v_cmpx_eq_u32 exec, -1, v_rt_flag`. When the host supplies a non-zero UAV descriptor word via
//! [`USER_GLASS_SMUDGE_UAV`] and the pixel's `rt_flag == -1`, the diffuse smudge term is omitted
//! from `mrt0` and the exact post-fog, post-exposure HDR smudge radiance is blended into the
//! host's render-resolution `RWTexture2D<float4>` UAV. When [`GLASS_SMUDGE_FULL_BIT`] is set,
//! `1.0 - smudge_alpha` is removed from `mrt1` transmittance and `saturate(smudge_alpha * fade)`
//! is written to the UAV alpha channel.

use std::collections::HashMap;

use super::*;
use crate::emit::{GLASS_SMUDGE_FULL_BIT, GLASS_SMUDGE_SLOT_MASK, USER_GLASS_SMUDGE_UAV};
use crate::gfx10::{Fields, Operand};
use crate::io::Target;
use crate::ir::{Exit, Inst, Program, Reg, Value};

/// How the smudge-diffuse term is removed from `mrt0`.
#[derive(Clone, Copy, Debug)]
pub(super) enum StripSites {
    /// Standard forward glass: three `v_fma_f32(dmul, albedo, spec)` sites; replace with `spec`.
    FmaAdd([(usize, usize); 3]),
    /// Breakable glass: three `v_mul_legacy_f32(dmul, albedo)` sites before `v_fmac_f32`
    /// accumulation; replace with `0.0`.
    MulZero([(usize, usize); 3]),
}

/// How the per-pixel opacity fade multiplier is encoded in the shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FadeVal {
    F32(Value),
    F16Lo(Value),
    F16Hi(Value),
}

impl FadeVal {
    fn value(self) -> Value {
        match self {
            FadeVal::F32(v) | FadeVal::F16Lo(v) | FadeVal::F16Hi(v) => v,
        }
    }
}

/// Matched SSA sites and values for splitting glass smudges out of one pixel shader.
#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    /// SSA value tested against `-1` before sampling the RT alpha reflection texture.
    pub rt_flag: Value,
    /// Sites where the diffuse smudge term is stripped from `mrt0`.
    pub strip_sites: StripSites,
    /// Optional `(block, inst, op_idx)` of the three `mrt1` `v_fma_f32(trans, 1 - smudge_alpha, -1)`
    /// instructions for `[R, G, B]`, where `op_idx` (`0` or `1`) names the `1 - smudge_alpha` src.
    pub mrt1_trans_sites: Option<[(usize, usize, usize); 3]>,
    /// SSA values needed at `mrt0_site` to compute `dmul * albedo * fade * fog_t * exposure`.
    pub dmul: [Value; 3],
    pub albedo: [Value; 3],
    pub fade: FadeVal,
    pub fog_t: [Value; 3],
    pub exposure: Value,
    pub smudge_alpha: Value,
    /// When breakable-glass masking is present, skip UAV store on shattered holes (`mrt0 == 0` and
    /// `mrt1.r == 1.0`).
    pub broken_hole_check: Option<([Value; 3], Value)>,
    /// `(block, inst)` of `exp mrt0`.
    pub mrt0_site: (usize, usize),
}

fn operand_value(inst: &Inst, op: Operand) -> Option<Value> {
    match op {
        Operand::Vector { reg, .. } => inst.read(Reg::V(reg)),
        Operand::Scalar { code, .. } => inst.read(Reg::S(code)),
        _ => None,
    }
}

fn is_neg_one_int(op: Operand) -> bool {
    matches!(op, Operand::Const(193) | Operand::Literal(0xFFFF_FFFF))
}

fn is_zero_const(op: Operand) -> bool {
    matches!(op, Operand::Const(128) | Operand::Literal(0))
}

fn is_pos_one_f32(op: Operand, neg: bool) -> bool {
    !neg && matches!(op, Operand::Const(242) | Operand::Literal(0x3F80_0000))
}

fn is_neg_one_f32(op: Operand, neg: bool) -> bool {
    if neg {
        matches!(op, Operand::Const(242) | Operand::Literal(0x3F80_0000))
    } else {
        matches!(op, Operand::Const(243) | Operand::Literal(0xBF80_0000))
    }
}

/// Computes `dom[b][d] == true` iff block `d` dominates block `b` in `p`.
fn dominators(p: &Program) -> Vec<Vec<bool>> {
    let n = p.blocks.len();
    let mut dom = vec![vec![true; n]; n];
    if n == 0 {
        return dom;
    }
    dom[0] = vec![false; n];
    dom[0][0] = true;
    let mut changed = true;
    while changed {
        changed = false;
        for b in 1..n {
            let preds = &p.blocks[b].preds;
            if preds.is_empty() {
                continue;
            }
            let mut next = vec![true; n];
            for &pred in preds {
                for (dst, &src) in next.iter_mut().zip(&dom[pred]) {
                    *dst &= src;
                }
            }
            next[b] = true;
            if next != dom[b] {
                dom[b] = next;
                changed = true;
            }
        }
    }
    dom
}

/// Returns the block defining SSA value `v`, or `0` for shader entry inputs.
fn def_block(p: &Program, defs: &HashMap<Value, (usize, usize)>, phis: &HashMap<Value, usize>, v: Value) -> Option<usize> {
    if let Some(&(b, _)) = defs.get(&v) {
        return Some(b);
    }
    if let Some(&b) = phis.get(&v) {
        return Some(b);
    }
    p.inputs.iter().any(|&(_, iv)| iv == v).then_some(0)
}

fn dominates(
    p: &Program,
    dom: &[Vec<bool>],
    defs: &HashMap<Value, (usize, usize)>,
    phis: &HashMap<Value, usize>,
    v: Value,
    use_site: (usize, usize),
) -> bool {
    if let Some(&(db, di)) = defs.get(&v) {
        return if db == use_site.0 { di < use_site.1 } else { dom[use_site.0][db] };
    }
    let Some(db) = def_block(p, defs, phis, v) else {
        return false;
    };
    dom[use_site.0][db]
}

fn is_mul_f32(inst: &Inst) -> Option<(Value, Value)> {
    if !matches!(inst.name(), "v_mul_legacy_f32" | "v_mul_f32") {
        return None;
    }
    let Fields::Valu(v) = &inst.fields else {
        return None;
    };
    if v.src.len() != 2 || v.neg != 0 || v.abs != 0 || v.clamp || v.omod != 0 {
        return None;
    }
    Some((operand_value(inst, v.src[0])?, operand_value(inst, v.src[1])?))
}

/// Matches a fade scale multiply: either `v_mul_legacy_f32(a, b)` or
/// `v_fma_mix_f32(tot, sel_lo/hi(fade_f16), 0)`.
fn fade_mul_pairs(inst: &Inst) -> Vec<(FadeVal, Value)> {
    if let Some((a, b)) = is_mul_f32(inst) {
        return vec![(FadeVal::F32(a), b), (FadeVal::F32(b), a)];
    }
    if inst.name() != "v_fma_mix_f32" {
        return Vec::new();
    }
    let Fields::Valu(v) = &inst.fields else {
        return Vec::new();
    };
    if v.src.len() != 3 || v.neg != 0 || v.neg_hi != 0 || v.clamp || v.omod != 0 || !is_zero_const(v.src[2]) {
        return Vec::new();
    }
    let (Some(v0), Some(v1)) = (operand_value(inst, v.src[0]), operand_value(inst, v.src[1])) else {
        return Vec::new();
    };
    let f16_0 = (v.opsel_hi & 1) != 0;
    let f16_1 = (v.opsel_hi & 2) != 0;
    let mut out = Vec::new();
    if !f16_0 {
        let fade1 = if f16_1 {
            if (v.opsel & 2) != 0 { FadeVal::F16Hi(v1) } else { FadeVal::F16Lo(v1) }
        } else {
            FadeVal::F32(v1)
        };
        out.push((fade1, v0));
    }
    if !f16_1 {
        let fade0 = if f16_0 {
            if (v.opsel & 1) != 0 { FadeVal::F16Hi(v0) } else { FadeVal::F16Lo(v0) }
        } else {
            FadeVal::F32(v0)
        };
        out.push((fade0, v1));
    }
    out
}

/// Unwraps a breakable-glass `Phi(x, v_cndmask_b32(x, const, cond))` back to `x`.
/// Returns `(unwrapped, was_unwrapped)`.
fn unwrap_cndmask_phi(
    p: &Program,
    defs: &HashMap<Value, (usize, usize)>,
    phis: &HashMap<Value, usize>,
    v: Value,
) -> (Value, bool) {
    let Some(&pb) = phis.get(&v) else {
        return (v, false);
    };
    let Some(phi) = p.blocks[pb].phis.iter().find(|ph| ph.value == v) else {
        return (v, false);
    };
    if phi.args.len() != 2 {
        return (v, false);
    }
    for (keep_idx, mask_idx) in [(0, 1), (1, 0)] {
        let keep = phi.args[keep_idx];
        let masked = phi.args[mask_idx];
        let Some(&(mb, mi)) = defs.get(&masked) else {
            continue;
        };
        let inst = &p.blocks[mb].insts[mi];
        if inst.name() != "v_cndmask_b32" {
            continue;
        }
        let Fields::Valu(fv) = &inst.fields else {
            continue;
        };
        if fv.src.len() >= 2 && operand_value(inst, fv.src[0]) == Some(keep) {
            return (keep, true);
        }
    }
    (v, false)
}

/// Walks backwards through `v_fmac_f32` accumulator reads (`dst_in + a * b`) to the initial
/// `v_mul_legacy_f32` value (used by breakable-glass shaders where `dmul * albedo` is computed
/// first and refraction + specular are accumulated on top via `v_fmac_f32`).
fn unwind_fmac_base(p: &Program, defs: &HashMap<Value, (usize, usize)>, mut v: Value) -> Option<(usize, usize)> {
    let mut steps = 0usize;
    loop {
        let &(b, i) = defs.get(&v)?;
        let inst = &p.blocks[b].insts[i];
        if inst.name() == "v_fmac_f32" {
            if steps >= 4 {
                return None;
            }
            let Fields::Valu(fv) = &inst.fields else {
                return None;
            };
            let Operand::Vector { reg, .. } = fv.dst? else {
                return None;
            };
            // `v_fmac_f32` reads the previous accumulator value from its destination VGPR.
            v = inst.read(Reg::V(reg))?;
            steps += 1;
            continue;
        }
        return (steps > 0 && is_mul_f32(inst).is_some()).then_some((b, i));
    }
}

fn is_exposure_load(inst: &Inst) -> bool {
    inst.name() == "s_buffer_load_dword"
        && matches!(inst.fields, Fields::Smem { offset: 4, .. })
}

fn find_rt_flag(p: &Program) -> Option<Value> {
    for block in &p.blocks {
        let Exit::Branch { not_taken, .. } = block.exit else {
            continue;
        };
        let target = p.blocks.get(not_taken)?;
        let has_rt_desc = target.insts.iter().any(|inst| {
            inst.name() == "s_load_dwordx8" && matches!(inst.fields, Fields::Smem { offset: 0x1340, .. })
        });
        let has_sample = target.insts.iter().any(|inst| inst.name().starts_with("image_sample"));
        if !has_rt_desc || !has_sample {
            continue;
        }
        // Look for `v_cmpx_eq_u32 exec[_lo], -1, v_rt_flag` right before the branch.
        for inst in block.insts.iter().rev().take(4) {
            if inst.name() != "v_cmpx_eq_u32" {
                continue;
            }
            let Fields::Valu(v) = &inst.fields else {
                continue;
            };
            if v.src.len() != 2 {
                continue;
            }
            if is_neg_one_int(v.src[0])
                && let Operand::Vector { reg, .. } = v.src[1]
                && let Some(val) = inst.read(Reg::V(reg))
            {
                return Some(val);
            }
            if is_neg_one_int(v.src[1])
                && let Operand::Vector { reg, .. } = v.src[0]
                && let Some(val) = inst.read(Reg::V(reg))
            {
                return Some(val);
            }
        }
    }
    None
}

/// Checks if `mrt1_fade` matches the `fade` used for `mrt0` (either identical `Value` or
/// `v_cvt_f32_f16` of the same half-float source).
fn fade_matches(p: &Program, defs: &HashMap<Value, (usize, usize)>, fade: FadeVal, mrt1_fade: Value) -> bool {
    if fade == FadeVal::F32(mrt1_fade) {
        return true;
    }
    let Some(&(b, i)) = defs.get(&mrt1_fade) else {
        return false;
    };
    let inst = &p.blocks[b].insts[i];
    if inst.name() != "v_cvt_f32_f16" {
        return false;
    }
    let Fields::Valu(v) = &inst.fields else {
        return false;
    };
    if v.src.len() != 1 {
        return false;
    }
    operand_value(inst, v.src[0]) == Some(fade.value())
}

/// Detects a forward dual-source RT glass pixel shader and returns its smudge-split plan.
pub(super) fn detect(parts: &Parts) -> Option<Plan> {
    if parts.native.stage != HwStage::Ps || !super::super::rr_enabled() {
        return None;
    }
    let mrt0 = parts.io.exports.iter().find(|e| e.target == Target::Color(0) && !e.compressed)?;
    let mrt1 = parts
        .io
        .exports
        .iter()
        .find(|e| e.target == Target::Color(1) && !e.compressed && e.site.0 == mrt0.site.0)?;
    let hdr = [mrt0.values[0]?, mrt0.values[1]?, mrt0.values[2]?];

    let p = parts.p;
    let rt_flag = find_rt_flag(p)?;

    let mut defs: HashMap<Value, (usize, usize)> = HashMap::new();
    let mut phis: HashMap<Value, usize> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for phi in &block.phis {
            phis.insert(phi.value, b);
        }
        for (i, inst) in block.insts.iter().enumerate() {
            for &(_, v) in &inst.writes {
                defs.insert(v, (b, i));
            }
        }
    }

    // 1. Exposure multiply: `hdr[ch] = exposure * maybe_broken[ch]` with shared SGPR exposure at offset 4.
    let mut exp_pairs = [(Value(0), Value(0)); 3];
    for ch in 0..3 {
        let &(b, i) = defs.get(&hdr[ch])?;
        exp_pairs[ch] = is_mul_f32(&p.blocks[b].insts[i])?;
    }
    let mut exposure = None;
    let mut pre_exp = [Value(0); 3];
    for cand in [exp_pairs[0].0, exp_pairs[0].1] {
        let Some(&(eb, ei)) = defs.get(&cand) else {
            continue;
        };
        if !is_exposure_load(&p.blocks[eb].insts[ei]) {
            continue;
        }
        let mut outs = [Value(0); 3];
        let mut ok = true;
        for ch in 0..3 {
            if exp_pairs[ch].0 == cand {
                outs[ch] = exp_pairs[ch].1;
            } else if exp_pairs[ch].1 == cand {
                outs[ch] = exp_pairs[ch].0;
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            exposure = Some(cand);
            pre_exp = outs;
            break;
        }
    }
    let exposure = exposure?;

    // Unwrap optional breakable-glass `Phi(fog_out, cndmask(fog_out, 0, broken))`.
    let mut fog_out = [Value(0); 3];
    let mut any_broken_phi = false;
    for ch in 0..3 {
        let (unwrapped, was) = unwrap_cndmask_phi(p, &defs, &phis, pre_exp[ch]);
        fog_out[ch] = unwrapped;
        any_broken_phi |= was;
    }

    // 2. Fog FMA: `fog_out[ch] = c_scaled[ch] * fog_t[ch] - fog_in[ch]`.
    let mut fog_cands: [[(Value, Value); 2]; 3] = [[(Value(0), Value(0)); 2]; 3];
    for ch in 0..3 {
        let &(b, i) = defs.get(&fog_out[ch])?;
        let inst = &p.blocks[b].insts[i];
        if inst.name() != "v_fma_f32" {
            return None;
        }
        let Fields::Valu(v) = &inst.fields else {
            return None;
        };
        if v.src.len() != 3 || (v.neg & 0b011) != 0 || (v.abs & 0b011) != 0 || v.clamp || v.omod != 0 {
            return None;
        }
        let s0 = operand_value(inst, v.src[0])?;
        let s1 = operand_value(inst, v.src[1])?;
        fog_cands[ch] = [(s0, s1), (s1, s0)];
    }

    // 3. Fade multiply: `c_scaled[ch] = fade * c_tot[ch]` (either `v_mul_legacy_f32` or `v_fma_mix_f32`).
    let mut matched_fade = None;
    'fade: for o0 in 0..2 {
        let (sc0, ft0) = fog_cands[0][o0];
        let Some(&(b0, i0)) = defs.get(&sc0) else {
            continue;
        };
        for (fade_cand, tot0) in fade_mul_pairs(&p.blocks[b0].insts[i0]) {
            let mut tots = [tot0, Value(0), Value(0)];
            let mut fts = [ft0, Value(0), Value(0)];
            let mut ok = true;
            for ch in 1..3 {
                let mut found_ch = None;
                'ch_loop: for ox in 0..2 {
                    let (scx, ftx) = fog_cands[ch][ox];
                    let Some(&(bx, ix)) = defs.get(&scx) else {
                        continue;
                    };
                    for (fx, totx) in fade_mul_pairs(&p.blocks[bx].insts[ix]) {
                        if fx == fade_cand {
                            found_ch = Some((totx, ftx));
                            break 'ch_loop;
                        }
                    }
                }
                let Some((totx, ftx)) = found_ch else {
                    ok = false;
                    break;
                };
                tots[ch] = totx;
                fts[ch] = ftx;
            }
            if ok {
                matched_fade = Some((fade_cand, tots, fts));
                break 'fade;
            }
        }
    }
    let (fade, c_tot, fog_t) = matched_fade?;

    // 4. Smudge diffuse term:
    //    - Family 1 (`FmaAdd`): `c_tot[ch] = v_fma_f32(dmul[ch], albedo[ch], spec[ch])`
    //    - Family 2 (`MulZero`): `c_tot[ch]` unwinds through `v_fmac_f32` to `v_mul_legacy_f32(dmul[ch], albedo[ch])`
    let match_shared_alpha = |pairs: [[(Value, Value); 2]; 3]| -> Option<(Value, [Value; 3], [Value; 3])> {
        for o0 in 0..2 {
            let (dm0, alb0) = pairs[0][o0];
            let Some(&(b0, i0)) = defs.get(&dm0) else {
                continue;
            };
            let Some((a0, b0v)) = is_mul_f32(&p.blocks[b0].insts[i0]) else {
                continue;
            };
            for alpha_cand in [a0, b0v] {
                let mut dmuls = [dm0, Value(0), Value(0)];
                let mut albedos = [alb0, Value(0), Value(0)];
                let mut ok = true;
                for ch in 1..3 {
                    let mut found_ch = None;
                    for ox in 0..2 {
                        let (dmx, albx) = pairs[ch][ox];
                        let Some(&(bx, ix)) = defs.get(&dmx) else {
                            continue;
                        };
                        let Some((ax, bxv)) = is_mul_f32(&p.blocks[bx].insts[ix]) else {
                            continue;
                        };
                        if ax == alpha_cand || bxv == alpha_cand {
                            found_ch = Some((dmx, albx));
                            break;
                        }
                    }
                    let Some((dmx, albx)) = found_ch else {
                        ok = false;
                        break;
                    };
                    dmuls[ch] = dmx;
                    albedos[ch] = albx;
                }
                if ok {
                    return Some((alpha_cand, dmuls, albedos));
                }
            }
        }
        None
    };

    let fma_match = (|| -> Option<(StripSites, Value, [Value; 3], [Value; 3])> {
        let mut sites = [(0usize, 0usize); 3];
        let mut pairs: [[(Value, Value); 2]; 3] = [[(Value(0), Value(0)); 2]; 3];
        for ch in 0..3 {
            let &(b, i) = defs.get(&c_tot[ch])?;
            let inst = &p.blocks[b].insts[i];
            if inst.name() != "v_fma_f32" {
                return None;
            }
            let Fields::Valu(v) = &inst.fields else {
                return None;
            };
            if v.src.len() != 3 || v.neg != 0 || v.abs != 0 || v.clamp || v.omod != 0 {
                return None;
            }
            let s0 = operand_value(inst, v.src[0])?;
            let s1 = operand_value(inst, v.src[1])?;
            let _spec = operand_value(inst, v.src[2])?;
            sites[ch] = (b, i);
            pairs[ch] = [(s0, s1), (s1, s0)];
        }
        let (alpha, dmuls, albs) = match_shared_alpha(pairs)?;
        Some((StripSites::FmaAdd(sites), alpha, dmuls, albs))
    })();

    let mul_match = || -> Option<(StripSites, Value, [Value; 3], [Value; 3])> {
        let mut sites = [(0usize, 0usize); 3];
        let mut pairs: [[(Value, Value); 2]; 3] = [[(Value(0), Value(0)); 2]; 3];
        for ch in 0..3 {
            let (b, i) = unwind_fmac_base(p, &defs, c_tot[ch])?;
            let (s0, s1) = is_mul_f32(&p.blocks[b].insts[i])?;
            sites[ch] = (b, i);
            pairs[ch] = [(s0, s1), (s1, s0)];
        }
        let (alpha, dmuls, albs) = match_shared_alpha(pairs)?;
        Some((StripSites::MulZero(sites), alpha, dmuls, albs))
    };

    let (strip_sites, smudge_alpha, dmul, albedo) = fma_match.or_else(mul_match)?;

    // 5. Optional MRT1 transmittance `(1 - smudge_alpha)` sites for full-opacity mode:
    //    `mrt1[ch]` (after optional broken-glass Phi) = `m1[ch] * fade_mrt1 + 1.0`,
    //    `m1[ch] = trans[ch] * one_minus_a - 1.0`, `one_minus_a = 1.0 - smudge_alpha`.
    let mrt1_trans_sites = (|| -> Option<[(usize, usize, usize); 3]> {
        let t_vals = [mrt1.values[0]?, mrt1.values[1]?, mrt1.values[2]?];
        let mut sites = [(0usize, 0usize, 0usize); 3];
        let mut shared_one_minus_a = None;
        for ch in 0..3 {
            let (t_unbroken, _) = unwrap_cndmask_phi(p, &defs, &phis, t_vals[ch]);
            let &(b1, i1) = defs.get(&t_unbroken)?;
            let inst1 = &p.blocks[b1].insts[i1];
            if inst1.name() != "v_fma_f32" {
                return None;
            }
            let Fields::Valu(v1) = &inst1.fields else {
                return None;
            };
            if v1.src.len() != 3 || (v1.neg & 0b011) != 0 || v1.abs != 0 || v1.clamp || v1.omod != 0 {
                return None;
            }
            if !is_pos_one_f32(v1.src[2], (v1.neg & 4) != 0) {
                return None;
            }
            let s0 = operand_value(inst1, v1.src[0])?;
            let s1 = operand_value(inst1, v1.src[1])?;
            let m1 = if fade_matches(p, &defs, fade, s0) {
                s1
            } else if fade_matches(p, &defs, fade, s1) {
                s0
            } else {
                return None;
            };

            let &(b2, i2) = defs.get(&m1)?;
            let inst2 = &p.blocks[b2].insts[i2];
            if inst2.name() != "v_fma_f32" {
                return None;
            }
            let Fields::Valu(v2) = &inst2.fields else {
                return None;
            };
            if v2.src.len() != 3 || (v2.neg & 0b011) != 0 || v2.abs != 0 || v2.clamp || v2.omod != 0 {
                return None;
            }
            if !is_neg_one_f32(v2.src[2], (v2.neg & 4) != 0) {
                return None;
            }
            let mut found = None;
            for op_idx in 0..2 {
                let Some(val) = operand_value(inst2, v2.src[op_idx]) else {
                    continue;
                };
                let Some(&(bs, is_)) = defs.get(&val) else {
                    continue;
                };
                let sub = &p.blocks[bs].insts[is_];
                if sub.name() != "v_sub_f32" {
                    continue;
                }
                let Fields::Valu(vs) = &sub.fields else {
                    continue;
                };
                if vs.src.len() == 2
                    && vs.neg == 0
                    && vs.abs == 0
                    && !vs.clamp
                    && vs.omod == 0
                    && is_pos_one_f32(vs.src[0], false)
                    && operand_value(sub, vs.src[1]) == Some(smudge_alpha)
                {
                    found = Some((val, op_idx));
                    break;
                }
            }
            let (oma, op_idx) = found?;
            if let Some(prev) = shared_one_minus_a
                && prev != oma
            {
                return None;
            }
            shared_one_minus_a = Some(oma);
            sites[ch] = (b2, i2, op_idx);
        }
        Some(sites)
    })();

    // 6. Verify strict SSA dominance for every value read at its rewrite/store site.
    let dom = dominators(p);
    let strip_list = match strip_sites {
        StripSites::FmaAdd(s) | StripSites::MulZero(s) => s,
    };
    for &site in &strip_list {
        if !dominates(p, &dom, &defs, &phis, rt_flag, site) {
            return None;
        }
    }
    let mrt1_trans_sites = mrt1_trans_sites.filter(|sites| {
        sites
            .iter()
            .all(|&(b, i, _)| dominates(p, &dom, &defs, &phis, rt_flag, (b, i)))
    });
    let needed = [
        rt_flag,
        dmul[0],
        dmul[1],
        dmul[2],
        albedo[0],
        albedo[1],
        albedo[2],
        fade.value(),
        fog_t[0],
        fog_t[1],
        fog_t[2],
        exposure,
        smudge_alpha,
    ];
    if !needed
        .into_iter()
        .all(|v| dominates(p, &dom, &defs, &phis, v, mrt0.site))
    {
        return None;
    }

    let broken_hole_check = if any_broken_phi
        && let Some(t0) = mrt1.values[0]
        && dominates(p, &dom, &defs, &phis, t0, mrt0.site)
    {
        Some((pre_exp, t0))
    } else {
        None
    };

    Some(Plan {
        rt_flag,
        strip_sites,
        mrt1_trans_sites,
        dmul,
        albedo,
        fade,
        fog_t,
        exposure,
        smudge_alpha,
        broken_hole_check,
        mrt0_site: mrt0.site,
    })
}

impl Lower<'_> {
    /// Returns `(uav_slot, active, full_mode)` for the glass smudge split.
    fn glass_smudge_flags(&mut self, plan: Plan) -> Result<(V, V, V), Why> {
        let c = self.cur;
        let word = self.host_word(RootType::Other(USER_GLASS_SMUDGE_UAV), 0, 0);
        let mask = self.s.m.i32(GLASS_SMUDGE_SLOT_MASK);
        let slot = self.s.m.bin(c, Bin::And, word, mask);
        let zero = self.s.m.i32(0);
        let has_slot = self.s.m.cmp(c, pred::NE, slot, zero);
        let rt_val = self.i32_of(plan.rt_flag)?;
        let neg_one = self.s.m.i32(0xFFFF_FFFF);
        let is_rt = self.s.m.cmp(c, pred::EQ, rt_val, neg_one);
        let active = self.s.m.bin(c, Bin::And, has_slot, is_rt);
        let full_bit = self.s.m.i32(GLASS_SMUDGE_FULL_BIT);
        let full_masked = self.s.m.bin(c, Bin::And, word, full_bit);
        let full_asked = self.s.m.cmp(c, pred::NE, full_masked, zero);
        let full_mode = self.s.m.bin(c, Bin::And, active, full_asked);
        Ok((slot, active, full_mode))
    }

    /// Rewrites `v_mul_legacy_f32` / `v_mul_f32` at a matched breakable-glass smudge multiply site.
    pub(super) fn glass_smudge_mul(&mut self, b: usize, i: usize, r: V) -> Result<V, Why> {
        let Some(plan) = self.glass_smudge else {
            return Ok(r);
        };
        if let StripSites::MulZero(sites) = plan.strip_sites
            && sites.contains(&(b, i))
        {
            let (_, active, _) = self.glass_smudge_flags(plan)?;
            let zero_f = self.s.m.f32(0.0f32.to_bits());
            return Ok(self.s.m.select(self.cur, active, zero_f, r));
        }
        Ok(r)
    }

    /// Rewrites `v_fma_f32` at a matched smudge-add or `mrt1` transmittance site.
    pub(super) fn glass_smudge_fma(&mut self, b: usize, i: usize, a: V, bb: V, cc: V) -> Result<Option<V>, Why> {
        let Some(plan) = self.glass_smudge else {
            return Ok(None);
        };
        if let StripSites::FmaAdd(sites) = plan.strip_sites
            && sites.contains(&(b, i))
        {
            let (_, active, _) = self.glass_smudge_flags(plan)?;
            let orig = self.fmad(a, bb, cc);
            return Ok(Some(self.s.m.select(self.cur, active, cc, orig)));
        }
        if let Some(sites) = plan.mrt1_trans_sites
            && let Some(&(_, _, op_idx)) = sites.iter().find(|&&(sb, si, _)| sb == b && si == i)
        {
            let (_, _, full_mode) = self.glass_smudge_flags(plan)?;
            let one = self.s.m.f32(1.0f32.to_bits());
            let (a, bb) = if op_idx == 0 {
                (self.s.m.select(self.cur, full_mode, one, a), bb)
            } else {
                (a, self.s.m.select(self.cur, full_mode, one, bb))
            };
            return Ok(Some(self.fmad(a, bb, cc)));
        }
        Ok(None)
    }

    fn glass_smudge_fade(&mut self, fade: FadeVal) -> Result<V, Why> {
        let c = self.cur;
        match fade {
            FadeVal::F32(v) => self.float_of(v),
            FadeVal::F16Lo(v) => {
                let x = self.i32_of(v)?;
                Ok(self.s.op(c, "legacyF16ToF32", Attr::ReadNone, self.s.t.f32, 131, &[x]))
            }
            FadeVal::F16Hi(v) => {
                let x = self.i32_of(v)?;
                let k16 = self.s.m.i32(16);
                let hi = self.s.m.bin(c, Bin::LShr, x, k16);
                Ok(self.s.op(c, "legacyF16ToF32", Attr::ReadNone, self.s.t.f32, 131, &[hi]))
            }
        }
    }

    /// Writes the extracted HDR glass smudge radiance (and optional smudge alpha) into the host's
    /// bindless `RWTexture2D<float4>` UAV right after `exp mrt0`.
    pub(super) fn emit_glass_smudge_store(&mut self, b: usize, i: usize, export_guard: Option<V>) -> Result<(), Why> {
        let Some(plan) = self.glass_smudge else {
            return Ok(());
        };
        if plan.mrt0_site != (b, i) {
            return Ok(());
        }
        let Some(pos_input) = self.s.inputs.iter().position(|e| e.kind == 3) else {
            return Err("glass smudge store without SV_Position");
        };
        let (slot, active, full_mode) = self.glass_smudge_flags(plan)?;
        let c = self.cur;
        let zero_f = self.s.m.f32(0.0f32.to_bits());
        let one_f = self.s.m.f32(1.0f32.to_bits());
        let fade = self.glass_smudge_fade(plan.fade)?;
        let exposure = self.float_of(plan.exposure)?;
        let smudge_alpha = self.float_of(plan.smudge_alpha)?;
        let scale = self.s.m.bin(c, Bin::Mul, fade, exposure);
        let mut hdr = [zero_f; 3];
        for ch in 0..3 {
            let dm = self.float_of(plan.dmul[ch])?;
            let alb = self.float_of(plan.albedo[ch])?;
            let ft = self.float_of(plan.fog_t[ch])?;
            let diffuse = self.s.m.bin(c, Bin::Mul, dm, alb);
            let fogged = self.s.m.bin(c, Bin::Mul, diffuse, ft);
            let val = self.s.m.bin(c, Bin::Mul, fogged, scale);
            hdr[ch] = self.max_min(true, val, zero_f);
        }
        let raw_a = self.s.m.bin(c, Bin::Mul, smudge_alpha, fade);
        let raw_a = self.max_min(true, raw_a, zero_f);
        let raw_a = self.max_min(false, raw_a, one_f);
        let use_full = if plan.mrt1_trans_sites.is_some() {
            full_mode
        } else {
            self.s.m.bool(false)
        };
        let out_a = self.s.m.select(c, use_full, raw_a, zero_f);

        let pos_r = self.s.m.cmp(c, pred::OGT, hdr[0], zero_f);
        let pos_g = self.s.m.cmp(c, pred::OGT, hdr[1], zero_f);
        let pos_b = self.s.m.cmp(c, pred::OGT, hdr[2], zero_f);
        let pos_a = self.s.m.cmp(c, pred::OGT, out_a, zero_f);
        let any_rg = self.s.m.bin(c, Bin::Or, pos_r, pos_g);
        let any_ba = self.s.m.bin(c, Bin::Or, pos_b, pos_a);
        let any_pos = self.s.m.bin(c, Bin::Or, any_rg, any_ba);
        let mut guard = self.s.m.bin(c, Bin::And, active, any_pos);
        if let Some((pre_exp, t0)) = plan.broken_hole_check {
            // Broken-glass mask sets pre-exposure RGB to 0.0 and mrt1 transmittance to 1.0.
            let c0 = self.float_of(pre_exp[0])?;
            let c1 = self.float_of(pre_exp[1])?;
            let c2 = self.float_of(pre_exp[2])?;
            let tr = self.float_of(t0)?;
            let z0 = self.s.m.cmp(c, pred::OEQ, c0, zero_f);
            let z1 = self.s.m.cmp(c, pred::OEQ, c1, zero_f);
            let z2 = self.s.m.cmp(c, pred::OEQ, c2, zero_f);
            let t1 = self.s.m.cmp(c, pred::OEQ, tr, one_f);
            let z01 = self.s.m.bin(c, Bin::And, z0, z1);
            let z2t = self.s.m.bin(c, Bin::And, z2, t1);
            let is_hole = self.s.m.bin(c, Bin::And, z01, z2t);
            let yes = self.s.m.bool(true);
            let not_hole = self.s.m.bin(c, Bin::Xor, is_hole, yes);
            guard = self.s.m.bin(c, Bin::And, guard, not_hole);
        }
        if let Some(eg) = export_guard {
            guard = self.s.m.bin(c, Bin::And, guard, eg);
        }

        let at = self.begin_guarded(Some(guard));
        let cur = self.cur;
        self.s.inputs[pos_input].usage |= 0b11;
        let iu = self.s.m.undef(self.s.t.i32);
        let zero_i = self.s.m.i32(0);
        let pos_id = self.s.m.i32(pos_input as u32);
        let mut coord = [zero_i; 2];
        for col in 0..2u8 {
            let col_i8 = self.s.m.i8(col);
            let f = self.s.op(cur, "loadInput.f32", Attr::ReadNone, self.s.t.f32, 4, &[pos_id, zero_i, col_i8, iu]);
            coord[usize::from(col)] = self.s.m.cast(cur, Cast::FpToUi, f, self.s.t.i32);
        }

        let h = self.s.heap_handle(cur, slot, false, false, (2 | 0x1000, 0x409));
        self.s.flags |= flags::TYPED_UAV_LOADS;
        let prev = self.s.op(
            cur,
            "textureLoad.f32",
            Attr::ReadOnly,
            self.s.t.res_ret,
            66,
            &[h, iu, coord[0], coord[1], iu, iu, iu, iu],
        );
        let inv_a = self.s.m.bin(cur, Bin::Sub, one_f, out_a);
        let mut blended = [zero_f; 4];
        for ch in 0..3 {
            let p_ch = self.s.m.extract(cur, prev, ch as u32);
            let keep = self.s.m.bin(cur, Bin::Mul, p_ch, inv_a);
            blended[ch] = self.s.m.bin(cur, Bin::Add, hdr[ch], keep);
        }
        let p_a = self.s.m.extract(cur, prev, 3);
        let keep_a = self.s.m.bin(cur, Bin::Mul, p_a, inv_a);
        let sum_a = self.s.m.bin(cur, Bin::Add, out_a, keep_a);
        blended[3] = self.max_min(false, sum_a, one_f);

        let void = self.s.t.void;
        let mask = self.s.m.i8(0xF);
        self.s.op(
            cur,
            "textureStore.f32",
            Attr::NoUnwind,
            void,
            67,
            &[h, coord[0], coord[1], iu, blended[0], blended[1], blended[2], blended[3], mask],
        );
        self.end_guarded(at, &[]);
        Ok(())
    }
}
