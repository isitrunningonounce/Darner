//! Packs two adjacent `f32` linear-interpolated vertex attributes whose values
//! are all unpacked `f16` halves (`legacyF16ToF32(w)` and `legacyF16ToF32(w >> 16)`)
//! into one `i32` constant-interpolated attribute holding the four packed words.
//!
//! On the pixel side, the eight floats are recovered per corner with
//! `attributeAtVertex.i32` + `legacyF16ToF32` and mixed with `SV_Barycentrics`
//! (`fmul` + two `FMad`s), placed right before the earliest original read so
//! early `discard` paths skip the work.
//!
//! Pure structural rule with no shader hashes or game data: returns `false`
//! without modifying the module whenever any precondition does not hold.

use std::collections::HashSet;

use super::super::super::map_operands;
use super::{Attr, Bin, Inst, Module, Op, Ty, V, for_each_operand};

const DXOP_LOAD_INPUT: i64 = 4;
const DXOP_TERTIARY_FMAD: i64 = 46;
const DXOP_EVAL_SNAPPED: i64 = 87;
const DXOP_EVAL_SAMPLE_INDEX: i64 = 88;
const DXOP_EVAL_CENTROID: i64 = 89;
const DXOP_LEGACY_F16_TO_F32: i64 = 131;
const DXOP_ATTRIBUTE_AT_VERTEX: i64 = 137;
const DXOP_STORE_VERTEX_OUTPUT: i64 = 171;

impl Module {
    /// Emits an instruction into `self.insts` and appends its id to `buf`
    /// without mutating any block body yet.
    fn push_detached(&mut self, buf: &mut Vec<u32>, ty: Ty, op: Op) -> V {
        let id = self.insts.len() as u32;
        self.insts.push(Inst { ty, op });
        buf.push(id);
        V::Inst(id)
    }

    fn call_detached(&mut self, buf: &mut Vec<u32>, f: V, args: Vec<V>) -> V {
        let V::Func(fi) = f else {
            panic!("call of a non-function")
        };
        let super::TypeDef::Func(ret, _) = self.types[self.funcs[fi as usize].ty.0 as usize] else {
            unreachable!()
        };
        self.push_detached(buf, ret, Op::Call(fi, args))
    }

    fn pack_dx_func(&mut self, name: &str, ret: Ty, params: Vec<Ty>, attr: Attr) -> V {
        let fty = self.func_ty(ret, params);
        self.ptr(fty);
        self.function(name, fty, Some(attr), false)
    }

    /// If `v` is `dx.op.legacyF16ToF32(131, src)`, returns `src`.
    fn unpack_f16(&self, v: V) -> Option<(u32, V)> {
        let V::Inst(id) = v else { return None };
        if self.lean_code(id) != Some(DXOP_LEGACY_F16_TO_F32) {
            return None;
        }
        let Op::Call(_, args) = &self.insts[id as usize].op else { return None };
        Some((id, *args.get(1)?))
    }

    /// If `v` is `lshr i32 src, 16`, returns `src`.
    fn unpack_lshr16(&self, v: V) -> Option<(u32, V)> {
        let V::Inst(id) = v else { return None };
        let Op::Bin(Bin::LShr, src, by) = self.insts[id as usize].op else { return None };
        (self.int_value(by) == Some(16)).then_some((id, src))
    }

    /// Collects all `V::Inst` ids referenced by any instruction or terminator
    /// in any block (excluding `skip`).
    fn referenced_insts(&self, skip: &HashSet<u32>) -> HashSet<u32> {
        let mut used = HashSet::new();
        for blk in &self.blocks {
            for &id in blk.phis.iter().chain(&blk.body) {
                if skip.contains(&id) {
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(d) = v {
                        used.insert(d);
                    }
                });
            }
            if let Some(super::Term::CondBr(V::Inst(c), _, _)) = blk.term {
                used.insert(c);
            }
        }
        used
    }

    /// Mesh side: packs two adjacent 4-column `f32` vertex outputs `(id_a, id_b)`
    /// into four `i32` words stored in `id_a` when all eight stores live in one
    /// block, share one `vertexIndex`, and come directly from
    /// `legacyF16ToF32(w)` / `legacyF16ToF32(w >> 16)`.
    ///
    /// Shifts `storeVertexOutput*` signature ids `> id_b` down by 1.
    pub(crate) fn lean_pack_half_pair_outputs(&mut self, id_a: u32, id_b: u32, i32t: Ty, voidt: Ty) -> bool {
        if id_b <= id_a {
            return false;
        }
        // Each slot: (inst_id, block, pos, word_src, f16_inst, opt_lshr_inst, vidx)
        let mut slots: [Option<(u32, usize, usize, V, u32, Option<u32>, V)>; 8] = [None; 8];
        let mut store_block: Option<usize> = None;
        let mut store_vidx: Option<V> = None;
        let mut shift_sites: Vec<u32> = Vec::new();

        for (b, blk) in self.blocks.iter().enumerate() {
            for (pos, &id) in blk.body.iter().enumerate() {
                if self.lean_code(id) != Some(DXOP_STORE_VERTEX_OUTPUT) {
                    continue;
                }
                let Op::Call(fi, ref args) = self.insts[id as usize].op else { return false };
                let Some(sig) = args.get(1).and_then(|&v| self.int_value(v)) else { return false };
                if sig == i64::from(id_a) || sig == i64::from(id_b) {
                    if !self.funcs[fi as usize].name.ends_with(".f32") {
                        return false;
                    }
                    let Some(0) = args.get(2).and_then(|&v| self.int_value(v)) else { return false };
                    let Some(col @ 0..=3) = args.get(3).and_then(|&v| self.int_value(v)) else { return false };
                    let (Some(&val), Some(&vidx)) = (args.get(4), args.get(5)) else { return false };
                    let Some((f16_id, src)) = self.unpack_f16(val) else { return false };
                    let slot = (usize::from(sig == i64::from(id_b)) * 4) + col as usize;
                    if slots[slot].is_some() {
                        return false;
                    }
                    let (word, lshr_id) = if col % 2 == 1 {
                        let Some((sh_id, w)) = self.unpack_lshr16(src) else { return false };
                        (w, Some(sh_id))
                    } else {
                        (src, None)
                    };
                    if let Some(prev_b) = store_block && prev_b != b {
                        return false;
                    }
                    if let Some(prev_v) = store_vidx && prev_v != vidx {
                        return false;
                    }
                    store_block = Some(b);
                    store_vidx = Some(vidx);
                    slots[slot] = Some((id, b, pos, word, f16_id, lshr_id, vidx));
                } else if sig > i64::from(id_b) {
                    shift_sites.push(id);
                }
            }
        }

        let Some(target_b) = store_block else { return false };
        let Some(vidx) = store_vidx else { return false };
        let mut pairs = [(V::Const(0), 0u32); 4];
        let mut drop_stores = HashSet::new();
        let mut maybe_dead = HashSet::new();
        for w in 0..4 {
            let (Some(lo), Some(hi)) = (slots[w * 2], slots[w * 2 + 1]) else { return false };
            if lo.3 != hi.3 {
                return false;
            }
            pairs[w] = (lo.3, lo.0);
            drop_stores.insert(hi.0);
            maybe_dead.insert(lo.4);
            maybe_dead.insert(hi.4);
            if let Some(sh) = hi.5 {
                maybe_dead.insert(sh);
            }
        }

        // Preconditions satisfied: rewrite in place.
        let i8t = self.int(8);
        let store_i32 = self.pack_dx_func(
            "dx.op.storeVertexOutput.i32",
            voidt,
            vec![i32t, i32t, i32t, i8t, i32t, i32t],
            Attr::NoUnwind,
        );
        let V::Func(store_fi) = store_i32 else { unreachable!() };
        let op171 = self.i32(DXOP_STORE_VERTEX_OUTPUT as u32);
        let id_a_v = self.i32(id_a);
        let zero = self.i32(0);
        for (w, &(word, store_id)) in pairs.iter().enumerate() {
            let col = self.i8(w as u8);
            self.insts[store_id as usize].op = Op::Call(store_fi, vec![op171, id_a_v, zero, col, word, vidx]);
        }
        self.blocks[target_b].body.retain(|id| !drop_stores.contains(id));

        // Shift later signature ids down by 1.
        for id in shift_sites {
            let sig = match &self.insts[id as usize].op {
                Op::Call(_, args) => self.int_value(args[1]),
                _ => None,
            };
            if let Some(sig) = sig {
                let shifted = self.i32((sig - 1) as u32);
                if let Op::Call(_, ref mut args) = self.insts[id as usize].op {
                    args[1] = shifted;
                }
            }
        }

        // Remove now-dead legacyF16ToF32 / lshr instructions.
        let used = self.referenced_insts(&HashSet::new());
        let dead_f16: HashSet<u32> = maybe_dead.iter().copied().filter(|id| !used.contains(id)).collect();
        if !dead_f16.is_empty() {
            for blk in &mut self.blocks {
                blk.body.retain(|id| !dead_f16.contains(id));
            }
            let used_after = self.referenced_insts(&HashSet::new());
            let dead_sh: HashSet<u32> = maybe_dead.into_iter().filter(|id| !dead_f16.contains(id) && !used_after.contains(id)).collect();
            if !dead_sh.is_empty() {
                for blk in &mut self.blocks {
                    blk.body.retain(|id| !dead_sh.contains(id));
                }
            }
        }
        // Drop external declarations (e.g. `dx.op.legacyF16ToF32`) whose last call was removed.
        self.lean_drop_unused_functions();
        true
    }

    /// Computes whether block `a` dominates block `b` from the CFG terminators.
    fn pack_dominates(&self, a: usize, b: usize) -> bool {
        if a == b {
            return true;
        }
        let n = self.blocks.len();
        // DFS from block 0 skipping `a`: if `b` is still reachable, `a` does not dominate `b`.
        let mut seen = vec![false; n];
        let mut stack = Vec::new();
        if a != 0 && n > 0 {
            seen[0] = true;
            stack.push(0);
        }
        while let Some(cur) = stack.pop() {
            if cur == b {
                return false;
            }
            let Some(term) = &self.blocks[cur].term else { continue };
            let push_next = |next: usize, seen: &mut [bool], stack: &mut Vec<usize>| {
                if next != a && next < seen.len() && !seen[next] {
                    seen[next] = true;
                    stack.push(next);
                }
            };
            match *term {
                super::Term::Br(next) => push_next(next, &mut seen, &mut stack),
                super::Term::CondBr(_, t, f) => {
                    push_next(t, &mut seen, &mut stack);
                    push_next(f, &mut seen, &mut stack);
                }
                super::Term::Ret => {}
            }
        }
        true
    }

    /// Pixel side: replaces `loadInput.f32` of two adjacent 4-column `f32`
    /// attributes `(id_a, id_b)` with per-corner `attributeAtVertex.i32`,
    /// `legacyF16ToF32`, and barycentric interpolation using `bary_id`
    /// (`SV_Barycentrics`).
    ///
    /// Inserts the unpack sequence right before the earliest load so early
    /// `discard` blocks avoid paying for it. Shifts input signature ids `> id_b`
    /// down by 1.
    pub(crate) fn lean_unpack_half_pair_inputs(
        &mut self,
        id_a: u32,
        id_b: u32,
        bary_id: u32,
        i32t: Ty,
        i8t: Ty,
        f32t: Ty,
    ) -> bool {
        if id_b <= id_a {
            return false;
        }
        let mut loads: [Vec<u32>; 8] = Default::default();
        let mut load_blocks: Vec<usize> = Vec::new();
        let mut first_in_block: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut shift_sites: Vec<u32> = Vec::new();
        let mut any_load = false;

        for (b, blk) in self.blocks.iter().enumerate() {
            for (pos, &id) in blk.body.iter().enumerate() {
                let Some(code) = self.lean_code(id) else { continue };
                if !matches!(
                    code,
                    DXOP_LOAD_INPUT | DXOP_ATTRIBUTE_AT_VERTEX | DXOP_EVAL_SNAPPED | DXOP_EVAL_SAMPLE_INDEX | DXOP_EVAL_CENTROID
                ) {
                    continue;
                }
                let Op::Call(fi, ref args) = self.insts[id as usize].op else { return false };
                let Some(sig) = args.get(1).and_then(|&v| self.int_value(v)) else { return false };
                if sig == i64::from(id_a) || sig == i64::from(id_b) {
                    // Only plain loadInput.f32 on row 0, col 0..=3 is supported.
                    if code != DXOP_LOAD_INPUT || !self.funcs[fi as usize].name.ends_with(".f32") {
                        return false;
                    }
                    let Some(0) = args.get(2).and_then(|&v| self.int_value(v)) else { return false };
                    let Some(col @ 0..=3) = args.get(3).and_then(|&v| self.int_value(v)) else { return false };
                    if !load_blocks.contains(&b) {
                        load_blocks.push(b);
                    }
                    first_in_block.entry(b).or_insert(pos);
                    let slot = (usize::from(sig == i64::from(id_b)) * 4) + col as usize;
                    loads[slot].push(id);
                    any_load = true;
                } else if sig > i64::from(id_b) {
                    shift_sites.push(id);
                }
            }
        }

        if !any_load {
            return false;
        }
        // Pick a load block that dominates all other load blocks (never hoist ahead of earlier discards).
        // If none dominates the rest, the program stays as it is.
        let target_b = load_blocks
            .iter()
            .copied()
            .find(|&cand| load_blocks.iter().all(|&other| self.pack_dominates(cand, other)));
        let (target_b, first_pos) = match target_b {
            Some(b) => (b, first_in_block[&b]),
            None => return false,
        };

        // Shift existing input signature ids > id_b down by 1 BEFORE emitting new loads.
        for id in shift_sites {
            let sig = match &self.insts[id as usize].op {
                Op::Call(_, args) => self.int_value(args[1]),
                _ => None,
            };
            if let Some(sig) = sig {
                let shifted = self.i32((sig - 1) as u32);
                if let Op::Call(_, ref mut args) = self.insts[id as usize].op {
                    args[1] = shifted;
                }
            }
        }
        let new_bary_id = bary_id - u32::from(bary_id > id_b);

        // Build detached unpack instructions using the post-shift ids.
        let load_f32 = self.pack_dx_func(
            "dx.op.loadInput.f32",
            f32t,
            vec![i32t, i32t, i32t, i8t, i32t],
            Attr::ReadNone,
        );
        let attr_i32 = self.pack_dx_func(
            "dx.op.attributeAtVertex.i32",
            i32t,
            vec![i32t, i32t, i32t, i8t, i8t],
            Attr::ReadNone,
        );
        let f16_fn = self.pack_dx_func(
            "dx.op.legacyF16ToF32",
            f32t,
            vec![i32t, i32t],
            Attr::ReadNone,
        );
        let fmad_fn = self.pack_dx_func(
            "dx.op.tertiary.f32",
            f32t,
            vec![i32t, f32t, f32t, f32t],
            Attr::ReadNone,
        );

        let op4 = self.i32(DXOP_LOAD_INPUT as u32);
        let op46 = self.i32(DXOP_TERTIARY_FMAD as u32);
        let op131 = self.i32(DXOP_LEGACY_F16_TO_F32 as u32);
        let op137 = self.i32(DXOP_ATTRIBUTE_AT_VERTEX as u32);
        let bary_v = self.i32(new_bary_id);
        let id_a_v = self.i32(id_a);
        let zero = self.i32(0);
        let sixteen = self.i32(16);
        let undef = self.undef(i32t);

        let mut inserted = Vec::new();
        let mut bcoords = [V::Const(0); 3];
        for k in 0..3u8 {
            let col = self.i8(k);
            bcoords[k as usize] = self.call_detached(&mut inserted, load_f32, vec![op4, bary_v, zero, col, undef]);
        }

        let mut replacements: [Option<V>; 8] = [None; 8];
        for w in 0..4usize {
            let need_lo = !loads[w * 2].is_empty();
            let need_hi = !loads[w * 2 + 1].is_empty();
            if !need_lo && !need_hi {
                continue;
            }
            let w_col = self.i8(w as u8);
            let mut lo = [V::Const(0); 3];
            let mut hi = [V::Const(0); 3];
            for k in 0..3u8 {
                let vk = self.i8(k);
                let packed = self.call_detached(&mut inserted, attr_i32, vec![op137, id_a_v, zero, w_col, vk]);
                if need_lo {
                    lo[k as usize] = self.call_detached(&mut inserted, f16_fn, vec![op131, packed]);
                }
                if need_hi {
                    let upper = self.push_detached(&mut inserted, i32t, Op::Bin(Bin::LShr, packed, sixteen));
                    hi[k as usize] = self.call_detached(&mut inserted, f16_fn, vec![op131, upper]);
                }
            }
            for (h, (needed, vals)) in [(need_lo, lo), (need_hi, hi)].into_iter().enumerate() {
                if !needed {
                    continue;
                }
                let m0 = self.push_detached(&mut inserted, f32t, Op::Bin(Bin::Mul, vals[0], bcoords[0]));
                let m1 = self.call_detached(&mut inserted, fmad_fn, vec![op46, vals[1], bcoords[1], m0]);
                let m2 = self.call_detached(&mut inserted, fmad_fn, vec![op46, vals[2], bcoords[2], m1]);
                replacements[w * 2 + h] = Some(m2);
            }
        }

        let mut drop_map: HashSet<u32> = HashSet::new();
        let mut subst: std::collections::HashMap<u32, V> = std::collections::HashMap::new();
        for (slot, ids) in loads.iter().enumerate() {
            let Some(rep) = replacements[slot] else { continue };
            for &id in ids {
                drop_map.insert(id);
                subst.insert(id, rep);
            }
        }

        // Insert right before the earliest replaced load, then rewrite uses and drop old loads.
        self.blocks[target_b].body.splice(first_pos..first_pos, inserted);
        for blk in &mut self.blocks {
            blk.body.retain(|id| !drop_map.contains(id));
            if let Some(super::Term::CondBr(ref mut c, _, _)) = blk.term
                && let V::Inst(orig) = *c
                && let Some(&rep) = subst.get(&orig)
            {
                *c = rep;
            }
        }
        for inst in &mut self.insts {
            map_operands(&mut inst.op, |v| {
                if let V::Inst(orig) = *v
                    && let Some(&rep) = subst.get(&orig)
                {
                    *v = rep;
                }
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh_module(unpack_all: bool) -> (Module, Ty, Ty) {
        let mut m = Module::default();
        let voidt = m.void();
        let i32t = m.int(32);
        let i8t = m.int(8);
        let f32t = m.float();
        let b = m.new_block();
        let f16_fn = m.pack_dx_func("dx.op.legacyF16ToF32", f32t, vec![i32t, i32t], Attr::ReadNone);
        let st_f32 = m.pack_dx_func(
            "dx.op.storeVertexOutput.f32",
            voidt,
            vec![i32t, i32t, i32t, i8t, f32t, i32t],
            Attr::NoUnwind,
        );
        let op131 = m.i32(131);
        let op171 = m.i32(171);
        let zero = m.i32(0);
        let vidx = m.i32(7);
        let sixteen = m.i32(16);
        let words = [m.i32(0x1111_2222), m.i32(0x3333_4444), m.i32(0x5555_6666), m.i32(0x7777_8888)];
        for w in 0..4 {
            let sig = m.i32(3 + (w / 2) as u32);
            let lo_col = m.i8(((w % 2) * 2) as u8);
            let hi_col = m.i8(((w % 2) * 2 + 1) as u8);
            let lo_val = if unpack_all || w != 3 {
                m.call(b, f16_fn, vec![op131, words[w]])
            } else {
                m.f32(0x3f80_0000)
            };
            m.call(b, st_f32, vec![op171, sig, zero, lo_col, lo_val, vidx]);
            let upper = m.bin(b, Bin::LShr, words[w], sixteen);
            let hi_val = m.call(b, f16_fn, vec![op131, upper]);
            m.call(b, st_f32, vec![op171, sig, zero, hi_col, hi_val, vidx]);
        }
        // Later element id=5 must shift down to id=4.
        let sig5 = m.i32(5);
        let c0 = m.i8(0);
        let fone = m.f32(0x3f80_0000);
        m.call(b, st_f32, vec![op171, sig5, zero, c0, fone, vidx]);
        m.terminate(b, super::super::Term::Ret);
        (m, i32t, voidt)
    }

    #[test]
    fn packs_four_half_pairs_and_shifts_later_ids() {
        let (mut m, i32t, voidt) = mesh_module(true);
        assert!(m.lean_pack_half_pair_outputs(3, 4, i32t, voidt));
        let mut stores = Vec::new();
        for &id in &m.blocks[0].body {
            if m.lean_code(id) == Some(DXOP_STORE_VERTEX_OUTPUT)
                && let Op::Call(fi, ref args) = m.insts[id as usize].op
            {
                stores.push((m.funcs[fi as usize].name.clone(), m.int_value(args[1]).unwrap(), m.int_value(args[3]).unwrap()));
            }
        }
        assert_eq!(stores.len(), 5);
        assert_eq!(stores[0], ("dx.op.storeVertexOutput.i32".into(), 3, 0));
        assert_eq!(stores[1], ("dx.op.storeVertexOutput.i32".into(), 3, 1));
        assert_eq!(stores[2], ("dx.op.storeVertexOutput.i32".into(), 3, 2));
        assert_eq!(stores[3], ("dx.op.storeVertexOutput.i32".into(), 3, 3));
        assert_eq!(stores[4], ("dx.op.storeVertexOutput.f32".into(), 4, 0));
    }

    #[test]
    fn refuses_mesh_when_any_output_is_not_an_unpacked_half() {
        let (mut m, i32t, voidt) = mesh_module(false);
        assert!(!m.lean_pack_half_pair_outputs(3, 4, i32t, voidt));
    }

    #[test]
    fn unpacks_pixel_inputs_and_shifts_barycentrics_id() {
        let mut m = Module::default();
        let i32t = m.int(32);
        let i8t = m.int(8);
        let f32t = m.float();
        let b = m.new_block();
        let ld = m.pack_dx_func("dx.op.loadInput.f32", f32t, vec![i32t, i32t, i32t, i8t, i32t], Attr::ReadNone);
        let op4 = m.i32(4);
        let zero = m.i32(0);
        let undef = m.undef(i32t);
        let s3 = m.i32(3);
        let s4 = m.i32(4);
        let s5 = m.i32(5);
        let c0 = m.i8(0);
        let c1 = m.i8(1);
        let v_lo = m.call(b, ld, vec![op4, s3, zero, c0, undef]);
        let v_hi = m.call(b, ld, vec![op4, s4, zero, c1, undef]);
        let v_keep = m.call(b, ld, vec![op4, s5, zero, c0, undef]);
        // Unrelated rawBufferLoad (opcode 139) with non-constant second arg must not block unpacking.
        let rbl = m.pack_dx_func("dx.op.rawBufferLoad.i32", i32t, vec![i32t, i32t, i32t], Attr::ReadOnly);
        let op139 = m.i32(139);
        let dyn_off = m.bin(b, Bin::Add, zero, s3);
        let _raw = m.call(b, rbl, vec![op139, dyn_off, undef]);
        let sum = m.bin(b, Bin::Add, v_lo, v_hi);
        let _all = m.bin(b, Bin::Add, sum, v_keep);
        m.terminate(b, super::super::Term::Ret);

        assert!(m.lean_unpack_half_pair_inputs(3, 4, 10, i32t, i8t, f32t));
        let mut attr_calls = 0usize;
        let mut bary_loads = Vec::new();
        let mut shifted_5 = false;
        for &id in &m.blocks[0].body {
            if let Op::Call(_, ref args) = m.insts[id as usize].op {
                match m.lean_code(id) {
                    Some(DXOP_ATTRIBUTE_AT_VERTEX) => {
                        assert_eq!(m.int_value(args[1]), Some(3));
                        attr_calls += 1;
                    }
                    Some(DXOP_LOAD_INPUT) if m.int_value(args[1]) == Some(9) => {
                        bary_loads.push(m.int_value(args[3]).unwrap());
                    }
                    Some(DXOP_LOAD_INPUT) if m.int_value(args[1]) == Some(4) => {
                        shifted_5 = true;
                    }
                    _ => {}
                }
            }
        }
        // Only words 0 (id=3 col 0) and 2 (id=4 col 1) were read: 2 words * 3 vertices = 6 loads.
        assert_eq!(attr_calls, 6);
        assert_eq!(bary_loads, vec![0, 1, 2]);
        assert!(shifted_5);
    }
}
