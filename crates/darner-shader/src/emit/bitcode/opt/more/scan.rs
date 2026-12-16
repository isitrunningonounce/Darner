//! [`super::super::SCAN`]: a lookup loop shared out over the wave's lanes.

use super::super::super::{Attr, Bin, Cast, Inst, Module, Op, Term, V, for_each_operand, pred, successors};
use super::super::Effect;

/// A loop [`Module::rewrite_interval_scan_loops`] takes.
struct Match {
    pre_blk: usize,
    hdr: usize,
    latch_blk: usize,
    found_blk: usize,
    miss_blk: usize,
    join_blk: usize,
    res_phi: u32,
    handle: V,
    base: V,
    count: V,
    cap: Option<u32>,
    tid: V,
    /// The record's address under the host's 2 GiB clamp (`UMin(x, 0x7fff_ffc0)`, as
    /// `Shader::op` makes every raw read's): the shared read's is clamped alike.
    clamped: bool,
}

impl Module {
    /// [`super::super::SCAN`], in a compute program that requires waves of 32 lanes: the
    /// loop
    ///
    /// ```text
    /// i = 0
    /// do { r = record[base + i] (176 bytes each; start and length at byte 64)
    ///      if (r.start <= tid && tid < r.start + r.length) { found = base + i; break }
    /// } while (++i < count && i < cap)   (cap: when there is one)
    /// found = -1 otherwise
    /// ```
    ///
    /// over a buffer, base and count every lane holds alike, as a scan of the records
    /// shared out over the lanes that run: each round each lane reads one record, a ballot
    /// names those that hold the number of any lane, and the lanes take them in order of
    /// record, each its first. The same record for every lane: the first in order that
    /// holds its number, or -1. The records are shared over the lanes that
    /// run (by their number among them, not their lane number: a group smaller than the
    /// wave, or lanes a branch left, leave no record unread) and reads the first record
    /// also with a count of 0, as the `do` loop did.
    pub(super) fn rewrite_interval_scan_loops(&mut self) -> bool {
        if self.blocks.len() < 5 || !self.funcs.iter().any(|f| f.name.starts_with("dx.op.rawBufferLoad.")) {
            return false;
        }
        let uni = self.wave_uniform_set();
        let places = self.places();
        let effects = self.effects();
        let tree = self.dominator_tree();
        let n = self.blocks.len();
        let uses = self.use_counts();

        let match_add_one = |insts: &[Inst], v: V| -> Option<u32> {
            let V::Inst(id) = v else { return None };
            let Op::Bin(Bin::Add, a, b) = insts[id as usize].op else {
                return None;
            };
            if self.int_k(b) == Some((32, 1))
                && let V::Inst(p) = a
            {
                Some(p)
            } else if self.int_k(a) == Some((32, 1))
                && let V::Inst(p) = b
            {
                Some(p)
            } else {
                None
            }
        };
        let match_exit_cmp = |insts: &[Inst], v: V| -> Option<(u32, V)> {
            let V::Inst(id) = v else { return None };
            let Op::Cmp(p, a, b) = insts[id as usize].op else {
                return None;
            };
            match p {
                pred::IUGE => Some((match_add_one(insts, a)?, b)),
                pred::IULE => Some((match_add_one(insts, b)?, a)),
                _ => None,
            }
        };
        // (start <= tid: `(true, start, tid)`; tid < end: `(false, end, tid)`)
        let match_bound_cmp = |insts: &[Inst], v: V| -> Option<(bool, V, V)> {
            let V::Inst(id) = v else { return None };
            let Op::Cmp(p, a, b) = insts[id as usize].op else {
                return None;
            };
            match p {
                pred::IULE => Some((true, a, b)),
                pred::IUGE => Some((true, b, a)),
                pred::IUGT => Some((false, a, b)),
                pred::IULT => Some((false, b, a)),
                _ => None,
            }
        };

        let mut matches = Vec::new();
        for hdr in 0..n {
            if tree.preds.get(hdr).is_none_or(|p| p.len() != 2) {
                continue;
            }
            let Some(Term::CondBr(V::Inst(hit_id), found_blk, latch_blk)) = self.blocks[hdr].term else {
                continue;
            };
            if found_blk >= n
                || latch_blk >= n
                || found_blk == hdr
                || latch_blk == hdr
                || found_blk == latch_blk
                || tree.preds[latch_blk] != [hdr]
                || tree.preds[found_blk] != [hdr]
            {
                continue;
            }
            let Some(Term::CondBr(V::Inst(exit_id), miss_blk, back)) = self.blocks[latch_blk].term else {
                continue;
            };
            if back != hdr || miss_blk >= n || tree.preds[miss_blk] != [latch_blk] {
                continue;
            }
            if !self.blocks[found_blk].body.is_empty() || !self.blocks[miss_blk].body.is_empty() {
                continue;
            }
            if !self.blocks[found_blk].phis.is_empty() || !self.blocks[miss_blk].phis.is_empty() {
                continue;
            }
            let (Some(Term::Br(j1)), Some(Term::Br(j2))) = (self.blocks[found_blk].term, self.blocks[miss_blk].term) else {
                continue;
            };
            if j1 != j2 || j1 >= n || (tree.preds[j1] != [found_blk, miss_blk] && tree.preds[j1] != [miss_blk, found_blk]) {
                continue;
            }
            let join_blk = j1;
            if self.blocks[join_blk].phis.len() != 1 {
                continue;
            }
            // Nothing written in the loop (it goes, and with it what it wrote).
            if [hdr, latch_blk]
                .iter()
                .any(|&b| self.blocks[b].body.iter().any(|&i| self.class(&effects, i) == Effect::Writes))
            {
                continue;
            }
            let res_phi = self.blocks[join_blk].phis[0];
            let Op::Phi(ref join_inc) = self.insts[res_phi as usize].op else {
                continue;
            };
            let mut found_v = None;
            let mut miss_is_neg1 = false;
            for &(v, b) in join_inc {
                if b == found_blk {
                    found_v = Some(v);
                } else if b == miss_blk {
                    miss_is_neg1 = self.int_k(v) == Some((32, 0xffff_ffff));
                }
            }
            let Some(V::Inst(match_id)) = found_v else {
                continue;
            };
            if !miss_is_neg1 || self.int_bits(self.insts[res_phi as usize].ty) != Some(32) {
                continue;
            }
            let pre_blk = if tree.preds[hdr][0] == latch_blk { tree.preds[hdr][1] } else { tree.preds[hdr][0] };
            if !matches!(self.blocks[pre_blk].term, Some(Term::Br(b)) if b == hdr) {
                continue;
            }
            let Op::Bin(Bin::Add, ma, mb) = self.insts[match_id as usize].op else {
                continue;
            };
            let is_zero_inc_phi = |p: u32| -> bool {
                if !self.blocks[hdr].phis.contains(&p) {
                    return false;
                }
                let Op::Phi(ref inc) = self.insts[p as usize].op else {
                    return false;
                };
                let (mut z, mut s) = (false, false);
                for &(v, b) in inc {
                    if b == pre_blk && self.int_k(v) == Some((32, 0)) {
                        z = true;
                    } else if b == latch_blk && match_add_one(&self.insts, v) == Some(p) {
                        s = true;
                    }
                }
                z && s && inc.len() == 2
            };
            let (idx_phi, base) = if let V::Inst(pa) = ma
                && is_zero_inc_phi(pa)
            {
                (pa, mb)
            } else if let V::Inst(pb) = mb
                && is_zero_inc_phi(pb)
            {
                (pb, ma)
            } else {
                continue;
            };
            let mut exit_terms = Vec::new();
            match &self.insts[exit_id as usize].op {
                Op::Bin(Bin::Or, ea, eb) => {
                    if let Some(t) = match_exit_cmp(&self.insts, *ea) {
                        exit_terms.push(t);
                    }
                    if let Some(t) = match_exit_cmp(&self.insts, *eb) {
                        exit_terms.push(t);
                    }
                    if exit_terms.len() != 2 {
                        continue;
                    }
                }
                _ => {
                    if let Some(t) = match_exit_cmp(&self.insts, V::Inst(exit_id)) {
                        exit_terms.push(t);
                    }
                }
            }
            let Some(&(_, count)) = exit_terms.iter().find(|&&(p, lim)| p == idx_phi && self.int_k(lim).is_none()) else {
                continue;
            };
            let cap = match exit_terms.len() {
                2 => {
                    // (a round count of its own, from 0 by 1 alongside the index: the same)
                    let other = exit_terms.iter().find(|&&(p, lim)| is_zero_inc_phi(p) && self.int_k(lim).is_some());
                    let Some(&(_, lim)) = other else { continue };
                    let Some((32, cap_v)) = self.int_k(lim) else {
                        continue;
                    };
                    Some(cap_v as u32)
                }
                1 => None,
                _ => continue,
            };
            let Op::Bin(Bin::And, hc1, hc2) = self.insts[hit_id as usize].op else {
                continue;
            };
            let Some((b1_le, v1, tid1)) = match_bound_cmp(&self.insts, hc1) else {
                continue;
            };
            let Some((b2_le, v2, tid2)) = match_bound_cmp(&self.insts, hc2) else {
                continue;
            };
            if tid1 != tid2 || b1_le == b2_le {
                continue;
            }
            let tid = tid1;
            let (start_v, end_v) = if b1_le { (v1, v2) } else { (v2, v1) };
            let (V::Inst(start_cast), V::Inst(end_add)) = (start_v, end_v) else {
                continue;
            };
            let Op::Bin(Bin::Add, ea, eb) = self.insts[end_add as usize].op else {
                continue;
            };
            let len_v = if ea == start_v {
                eb
            } else if eb == start_v {
                ea
            } else {
                continue;
            };
            let V::Inst(len_cast) = len_v else { continue };
            let (Op::Cast(Cast::Bitcast, f_start), Op::Cast(Cast::Bitcast, f_len)) =
                (&self.insts[start_cast as usize].op, &self.insts[len_cast as usize].op)
            else {
                continue;
            };
            let (V::Inst(ex0), V::Inst(ex1)) = (*f_start, *f_len) else {
                continue;
            };
            let (&Op::Extract(raw0, 0), &Op::Extract(raw1, 1)) = (&self.insts[ex0 as usize].op, &self.insts[ex1 as usize].op)
            else {
                continue;
            };
            if raw0 != raw1 {
                continue;
            }
            let V::Inst(raw_id) = raw0 else { continue };
            let Op::Call(raw_f, ref raw_args) = self.insts[raw_id as usize].op else {
                continue;
            };
            if self.funcs[raw_f as usize].name != "dx.op.rawBufferLoad.f32"
                || raw_args.len() != 6
                || self.int_k(raw_args[4]) != Some((8, 3))
                || !self.undef_value(raw_args[3])
            {
                continue;
            }
            let handle = raw_args[1];
            let (address, clamped) = match self.op_of(raw_args[2]).and_then(|op| self.umin_limit(op)) {
                Some((inner, 0x7fff_ffc0)) => (inner, true),
                _ => (raw_args[2], false),
            };
            let V::Inst(off_add) = address else {
                continue;
            };
            let Op::Bin(Bin::Add, oa, ob) = self.insts[off_add as usize].op else {
                continue;
            };
            let mul_v = if self.int_k(ob) == Some((32, 64)) {
                oa
            } else if self.int_k(oa) == Some((32, 64)) {
                ob
            } else {
                continue;
            };
            let V::Inst(mul_id) = mul_v else { continue };
            let Op::Bin(Bin::Mul, ma2, mb2) = self.insts[mul_id as usize].op else {
                continue;
            };
            let mul_ok = (ma2 == V::Inst(match_id) && self.int_k(mb2) == Some((32, 176)))
                || (mb2 == V::Inst(match_id) && self.int_k(ma2) == Some((32, 176)));
            if !mul_ok {
                continue;
            }
            // Buffer, base and count alike in every lane, made before the loop.
            let alike = |v: V| self.uniform_at(&uni, &places, v, pre_blk);
            if !alike(handle) || !alike(base) || !alike(count) {
                continue;
            }
            let in_loop = |v: V| -> bool {
                let V::Inst(i) = v else { return false };
                self.blocks[hdr].phis.contains(&i)
                    || self.blocks[hdr].body.contains(&i)
                    || self.blocks[latch_blk].body.contains(&i)
            };
            if in_loop(handle) || in_loop(base) || in_loop(count) || in_loop(tid) {
                continue;
            }
            // No value of the loop read after it but the record found.
            let mut internal_uses = vec![0u32; self.insts.len()];
            for b in [hdr, latch_blk] {
                for &id in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            internal_uses[u as usize] += 1;
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(c), _, _)) = self.blocks[b].term {
                    internal_uses[c as usize] += 1;
                }
            }
            let leaks = [hdr, latch_blk].iter().any(|&b| {
                self.blocks[b].phis.iter().chain(&self.blocks[b].body).any(|&id| {
                    let allowed_extra = u32::from(id == match_id);
                    uses[id as usize] > internal_uses[id as usize] + allowed_extra
                })
            });
            if leaks {
                continue;
            }
            // The block before the loop reached by the lanes without a branch they may
            // take apart.
            let pre_uniform = {
                let mut ok = pre_blk == 0 || tree.idom[pre_blk] != usize::MAX;
                if ok && pre_blk != 0 {
                    let mut visited = vec![false; n];
                    let mut region = vec![pre_blk];
                    let mut stack = vec![pre_blk];
                    visited[pre_blk] = true;
                    while let Some(x) = stack.pop() {
                        if x == 0 {
                            continue;
                        }
                        for &p in &tree.preds[x] {
                            if !visited[p] {
                                visited[p] = true;
                                region.push(p);
                                stack.push(p);
                            }
                        }
                    }
                    if !visited[0] {
                        ok = false;
                    } else {
                        let mut can_escape = vec![false; n];
                        let mut changed_esc = true;
                        while changed_esc {
                            changed_esc = false;
                            for &u in &region {
                                if u == pre_blk || can_escape[u] {
                                    continue;
                                }
                                let escapes = successors(self.blocks[u].term)
                                    .iter()
                                    .any(|&s| !visited[s] || (s != pre_blk && can_escape[s]));
                                if escapes {
                                    can_escape[u] = true;
                                    changed_esc = true;
                                }
                            }
                        }
                        for &x in &region {
                            if x == pre_blk {
                                continue;
                            }
                            if let Some(Term::CondBr(c, t, f)) = self.blocks[x].term
                                && !self.uniform_at(&uni, &places, c, x)
                                && (!visited[t] || !visited[f] || can_escape[t] || can_escape[f])
                            {
                                ok = false;
                                break;
                            }
                        }
                    }
                }
                ok
            };
            if !pre_uniform {
                continue;
            }
            matches.push(Match {
                pre_blk,
                hdr,
                latch_blk,
                found_blk,
                miss_blk,
                join_blk,
                res_phi,
                handle,
                base,
                count,
                cap,
                tid,
                clamped,
            });
        }
        if matches.is_empty() {
            return false;
        }

        let i32t = self.int(32);
        let i1t = self.int(1);
        let i8t = self.int(8);
        let fouri32 = self.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let f32t = self.float();
        let ret_load_ty = self.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
        for m in matches {
            let k0 = self.i32(0);
            let k1 = self.i32(1);
            let k176 = self.i32(176);
            let k64 = self.i32(64);
            let kneg1 = self.i32(u32::MAX);
            let u32_undef = self.undef(i32t);
            let mask3 = self.i8(3);
            let align4 = self.i32(4);
            let yes = self.bool(true);
            let p = m.pre_blk;

            // The records looked at: as many as the loop's rounds, at least one.
            let limit = match m.cap {
                Some(cap_v) => {
                    let kcap = self.i32(cap_v);
                    self.emit_dx_op(p, "binary.i32", Attr::ReadNone, i32t, 40, &[m.count, kcap])
                }
                None => m.count,
            };
            let eff_limit = self.emit_dx_op(p, "binary.i32", Attr::ReadNone, i32t, 39, &[limit, k1]);
            // Each lane's number among the lanes that run, and how many run.
            let all = self.emit_dx_op(p, "waveActiveBallot", Attr::NoUnwind, fouri32, 116, &[yes]);
            let running = self.extract(p, all, 0);
            let lane = self.emit_dx_op(p, "waveGetLaneIndex", Attr::ReadOnly, i32t, 111, &[]);
            let bit_of_lane = self.bin(p, Bin::Shl, k1, lane);
            let below_mask = self.bin(p, Bin::Sub, bit_of_lane, k1);
            let below = self.bin(p, Bin::And, running, below_mask);
            let rank = self.emit_dx_op(p, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[below]);
            let stride = self.emit_dx_op(p, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[running]);
            let op_min = self.k(i8t, 8, 2);
            let op_max = self.k(i8t, 8, 3);
            let op_unsigned = self.k(i8t, 8, 1);
            let lo_tid = self.emit_dx_op(p, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[m.tid, op_min, op_unsigned]);
            let hi_tid = self.emit_dx_op(p, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[m.tid, op_max, op_unsigned]);

            let coop_hdr = self.new_block();
            let coop_inner = self.new_block();
            let coop_inner_latch = self.new_block();
            let coop_next = self.new_block();
            let coop_exit = self.new_block();
            self.terminate(p, Term::Br(coop_hdr));

            // A round: each lane reads the record of its number past `iter_k`.
            let iter_k = self.phi(coop_hdr, i32t);
            let cur_match = self.phi(coop_hdr, i32t);
            let my_i = self.bin(coop_hdr, Bin::Add, iter_k, rank);
            let in_range = self.cmp(coop_hdr, pred::IULT, my_i, eff_limit);
            let safe_i = self.select(coop_hdr, in_range, my_i, k0);
            let safe_idx = self.bin(coop_hdr, Bin::Add, safe_i, m.base);
            let scaled = self.bin(coop_hdr, Bin::Mul, safe_idx, k176);
            let addr = self.bin(coop_hdr, Bin::Add, scaled, k64);
            let addr = if m.clamped {
                let limit = self.i32(0x7fff_ffc0);
                self.emit_dx_op(coop_hdr, "binary.i32", Attr::ReadNone, i32t, 40, &[addr, limit])
            } else {
                addr
            };
            let raw = self.emit_dx_op(
                coop_hdr,
                "rawBufferLoad.f32",
                Attr::ReadOnly,
                ret_load_ty,
                139,
                &[m.handle, addr, u32_undef, mask3, align4],
            );
            let f_s = self.extract(coop_hdr, raw, 0);
            let start = self.cast(coop_hdr, Cast::Bitcast, f_s, i32t);
            let f_l = self.extract(coop_hdr, raw, 1);
            let len = self.cast(coop_hdr, Cast::Bitcast, f_l, i32t);
            let end = self.bin(coop_hdr, Bin::Add, start, len);
            // A record that may hold the number of any lane.
            let hit_lo = self.cmp(coop_hdr, pred::IULE, start, hi_tid);
            let hit_hi = self.cmp(coop_hdr, pred::IUGT, end, lo_tid);
            let hit_nonempty = self.cmp(coop_hdr, pred::NE, len, k0);
            let hit_both = self.bin(coop_hdr, Bin::And, hit_lo, hit_hi);
            let hit_ne_both = self.bin(coop_hdr, Bin::And, hit_nonempty, hit_both);
            let hit_wave = self.bin(coop_hdr, Bin::And, in_range, hit_ne_both);
            let ballot = self.emit_dx_op(coop_hdr, "waveActiveBallot", Attr::NoUnwind, fouri32, 116, &[hit_wave]);
            let init_mask = self.extract(coop_hdr, ballot, 0);
            let any_hit = self.cmp(coop_hdr, pred::NE, init_mask, k0);
            self.terminate(coop_hdr, Term::CondBr(any_hit, coop_inner, coop_next));

            // Those records in order (lower lane, lower record): each lane takes its first.
            let cur_mask = self.phi(coop_inner, i32t);
            let in_match = self.phi(coop_inner, i32t);
            let b = self.emit_dx_op(coop_inner, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[cur_mask]);
            let s = self.emit_dx_op(coop_inner, "waveReadLaneAt.i32", Attr::NoUnwind, i32t, 117, &[start, b]);
            let e = self.emit_dx_op(coop_inner, "waveReadLaneAt.i32", Attr::NoUnwind, i32t, 117, &[end, b]);
            let its_i = self.emit_dx_op(coop_inner, "waveReadLaneAt.i32", Attr::NoUnwind, i32t, 117, &[my_i, b]);
            let unmatched = self.cmp(coop_inner, pred::EQ, in_match, kneg1);
            let ge_s = self.cmp(coop_inner, pred::IULE, s, m.tid);
            let lt_e = self.cmp(coop_inner, pred::IUGT, e, m.tid);
            let in_span = self.bin(coop_inner, Bin::And, ge_s, lt_e);
            let hit_me = self.bin(coop_inner, Bin::And, unmatched, in_span);
            let cand_idx = self.bin(coop_inner, Bin::Add, its_i, m.base);
            let upd_match = self.select(coop_inner, hit_me, cand_idx, in_match);
            let bit = self.bin(coop_inner, Bin::Shl, k1, b);
            let rem_mask = self.bin(coop_inner, Bin::Xor, cur_mask, bit);
            self.terminate(coop_inner, Term::Br(coop_inner_latch));

            let have_bits = self.cmp(coop_inner_latch, pred::NE, rem_mask, k0);
            let still_need = self.cmp(coop_inner_latch, pred::EQ, upd_match, kneg1);
            let any_need = self.emit_dx_op(coop_inner_latch, "waveAnyTrue", Attr::NoUnwind, i1t, 113, &[still_need]);
            let keep_inner = self.bin(coop_inner_latch, Bin::And, have_bits, any_need);
            self.terminate(coop_inner_latch, Term::CondBr(keep_inner, coop_inner, coop_next));

            // The next round while a lane has none and records are left.
            let next_match_outer = self.phi(coop_next, i32t);
            let next_k = self.bin(coop_next, Bin::Add, iter_k, stride);
            let more_items = self.cmp(coop_next, pred::IULT, next_k, eff_limit);
            let outer_need = self.cmp(coop_next, pred::EQ, next_match_outer, kneg1);
            let outer_any_need = self.emit_dx_op(coop_next, "waveAnyTrue", Attr::NoUnwind, i1t, 113, &[outer_need]);
            let keep_outer = self.bin(coop_next, Bin::And, more_items, outer_any_need);
            self.terminate(coop_next, Term::CondBr(keep_outer, coop_hdr, coop_exit));
            self.terminate(coop_exit, Term::Br(m.join_blk));

            self.set_phi(iter_k, vec![(k0, p), (next_k, coop_next)]);
            self.set_phi(cur_match, vec![(kneg1, p), (next_match_outer, coop_next)]);
            self.set_phi(cur_mask, vec![(init_mask, coop_hdr), (rem_mask, coop_inner_latch)]);
            self.set_phi(in_match, vec![(cur_match, coop_hdr), (upd_match, coop_inner_latch)]);
            self.set_phi(next_match_outer, vec![(cur_match, coop_hdr), (upd_match, coop_inner_latch)]);
            self.set_phi(V::Inst(m.res_phi), vec![(next_match_outer, coop_exit)]);
            for old in [m.hdr, m.latch_blk, m.found_blk, m.miss_blk] {
                self.blocks[old].term = Some(Term::Ret);
                self.blocks[old].phis.clear();
                self.blocks[old].body.clear();
            }
        }
        true
    }
}
