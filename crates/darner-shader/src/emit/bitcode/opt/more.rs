//! More clean-up passes, each behind a pass bit of its own ([`super::WATERFALL`] to
//! [`super::FENCES`]), none of them in [`super::DEFAULT`]: `DARNER_OPT_MORE` (on by
//! default) adds them all. Every one is exact: the module computes the same values and has
//! the same effects for every input. Each asks for proof before it changes anything:
//!
//! - which values every lane holds alike ([`Module::wave_uniform_set`]): not one a loop that
//!   lanes leave at different times made, read after the loop;
//! - [`super::HEAP_HOIST`]: a heap handle marked uniform moves up only when its index is one
//!   every lane holds alike there (a branch's lanes can agree where the block above's do not),
//!   and no division moves;
//! - [`super::WIDE`] and [`super::NARROW`]: address bounds from [`Module::upper_bound`] (no
//!   assumption about the host's tables);
//! - [`super::SCAN`]: only in programs that require waves of 32; the records are shared out
//!   over the lanes that run (not over every lane of the wave), and the first record is looked
//!   at even when the count is 0, as the loop did;
//! - [`super::VALUES`]: the values an integer can have, from the program's constants and what
//!   its branches let through, 16 at most ([`values`]); any more, or one from elsewhere, and
//!   everything made of it stays;
//! - [`super::FENCES`]: only when no UAV read or write, whoever put it there, can run before
//!   any of the program's UAV fences; what the pass does not know counts as a write.
//!
//! [`super::CFG`] has no pass here: [`super::FOLD`]'s own `simplify_cfg` does that work in
//! every round. Credits: `NOTICE.md`.

use super::super::{Attr, Bin, Cast, Const, FxHashMap, Inst, Module, Op, Term, Ty, TypeDef, V, for_each_operand, pred, successors};
use super::{
    BARRIERS, DIAMONDS, Effect, FENCES, HEAP_HOIST, LINEAR, NARROW, SCAN, SELECT_TREES, VALUES, WATERFALL, WAVE_UNIFORM,
    WIDE, map_operands, mask, resolve,
};

mod lanes;
pub(crate) mod road;
mod scan;
#[cfg(test)]
pub(super) mod tests;
mod values;

impl Module {
    /// The passes of [`super::Module::optimise_in`]'s rounds: whether one changed anything.
    pub(super) fn more_round(&mut self, passes: u32, wave32: bool) -> bool {
        let mut changed = false;
        if passes & SELECT_TREES != 0 {
            changed |= self.simplify_select_trees();
        }
        if passes & WIDE != 0 {
            changed |= self.coalesce_raw_loads();
        }
        if passes & HEAP_HOIST != 0 {
            changed |= self.hoist_heap_handles();
        }
        if passes & WAVE_UNIFORM != 0 {
            changed |= self.fold_uniform_wave_reads();
        }
        if passes & WATERFALL != 0 {
            changed |= self.collapse_invariant_wave_waterfalls();
        }
        if passes & SCAN != 0 && wave32 {
            changed |= self.rewrite_interval_scan_loops();
        }
        if passes & VALUES != 0 {
            changed |= self.fold_few_values();
        }
        changed
    }

    /// [`super::DIAMONDS`] and [`super::LINEAR`], after the rounds.
    pub(super) fn more_blocks(&mut self, passes: u32) {
        if self.blocks.is_empty() {
            return;
        }
        if passes & DIAMONDS != 0 {
            self.fold_simple_diamonds();
        }
        if passes & LINEAR != 0 {
            self.merge_linear_blocks();
        }
    }

    /// [`super::NARROW`], [`super::BARRIERS`] and [`super::FENCES`], after dead code.
    pub(super) fn more_last(&mut self, passes: u32) {
        if self.blocks.is_empty() {
            return;
        }
        if passes & NARROW != 0 {
            self.narrow_raw_loads();
            self.drop_idle_clamps();
        }
        if passes & BARRIERS != 0 {
            self.dedup_barriers();
        }
        // (after `dedup_barriers`: a barrier of mode 11 covers more of its neighbours)
        if passes & FENCES != 0 {
            self.drop_idle_uav_fences();
        }
    }

    /// Takes off each `UMin(x, k)` whose `x` is at most `k` anyway ([`Module::upper_bound`]):
    /// most are the 2 GiB clamp of a raw buffer's address. Last, as other passes know an
    /// address by its clamp.
    fn drop_idle_clamps(&mut self) {
        let mut repl = vec![None; self.insts.len()];
        let mut any = false;
        for b in &self.blocks {
            for &i in &b.body {
                if let Some((x, k)) = self.umin_limit(&self.insts[i as usize].op)
                    && self.upper_bound(x, 8) <= k
                {
                    repl[i as usize] = Some(x);
                    any = true;
                }
            }
        }
        if any {
            for b in &mut self.blocks {
                b.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
            // (A declaration without a call is refused by the validator.)
            self.drop_unused_functions();
        }
    }

    /// Takes off the check of each sum that cannot pass 2^32 anyway: `off + shift < shift ? off : off + shift` (`lower.rs` `shifted`) is
    /// the sum where the bounds of both say so, as for a place the code fixes and a shift of 12 bytes at most. Then the clamps idle by it.
    pub(crate) fn drop_idle_wraps(&mut self) {
        let mut repl = vec![None; self.insts.len()];
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let Op::Select(wrapped, off, sum) = self.insts[i as usize].op else { continue };
            let Some(&Op::Cmp(pred::IULT, checked, by)) = self.op_of(wrapped) else { continue };
            let Some(&Op::Bin(Bin::Add, p, q)) = self.op_of(sum) else { continue };
            if checked == sum
                && ((p, q) == (off, by) || (q, p) == (off, by))
                && self.int_bits(self.insts[i as usize].ty) == Some(32)
                && self.upper_bound(off, 8) + self.upper_bound(by, 8) <= u64::from(u32::MAX)
            {
                repl[i as usize] = Some(sum);
            }
        }
        if repl.iter().all(Option::is_none) {
            return;
        }
        for b in &mut self.blocks {
            b.body.retain(|&i| repl[i as usize].is_none());
        }
        self.rewrite_values(&repl);
        let effects = self.effects();
        self.drop_dead_insts(&effects);
        self.drop_idle_clamps();
    }

    /// The reads of one raw view share the bound of their addresses. A read at `off` of a view that begins `shift` bytes early is
    /// `UMin(off + shift < shift ? off : off + shift, L)` (`lower.rs` `shifted`, `shader.rs` `op`): four instructions each. With
    /// `s = UMin(shift, L)` it is `UMin(off, L - s) + s` for every `off` and every `shift` below 2 GiB, and `s` and `L - s` are made
    /// once, behind `shift`. (A sum of such a `shift` wraps only where `off` is past `L` itself.) The host sees to that `shift`
    /// (`emit::set_lean`); with a larger one a small `off` would give `L`. Last, as other passes know an address by its clamp. (After
    /// Vodka's `share_view_shift_bounds`, which asks the program for proof of a small `shift`.)
    pub(crate) fn share_address_bounds(&mut self) {
        const LIMIT: u64 = 0x7fff_ffc0;
        let mut reads: FxHashMap<u32, Vec<(u32, V)>> = FxHashMap::default();
        for b in &self.blocks {
            for &i in &b.body {
                let Some((x, LIMIT)) = self.umin_limit(&self.insts[i as usize].op) else { continue };
                let Some(&Op::Select(wrapped, off, sum)) = self.op_of(x) else { continue };
                let Some(&Op::Cmp(pred::IULT, checked, V::Inst(shift))) = self.op_of(wrapped) else { continue };
                let Some(&Op::Bin(Bin::Add, p, q)) = self.op_of(sum) else { continue };
                let by = V::Inst(shift);
                if checked == sum && ((p, q) == (off, by) || (q, p) == (off, by)) {
                    reads.entry(shift).or_default().push((i, off));
                }
            }
        }
        // (One read alone has as many instructions either way.)
        reads.retain(|_, r| r.len() > 1);
        if reads.is_empty() {
            return;
        }
        let limit = self.i32(LIMIT as u32);
        let i32t = self.int(32);
        let mut bounded: FxHashMap<u32, (V, V)> = FxHashMap::default();
        for b in 0..self.blocks.len() {
            let mut at = 0;
            let phis = self.blocks[b].phis.clone();
            for shift in phis {
                if reads.contains_key(&shift) {
                    bounded.insert(shift, self.bound_shift(b, &mut at, shift, limit, i32t));
                }
            }
            while let Some(&i) = self.blocks[b].body.get(at) {
                at += 1;
                if reads.contains_key(&i) {
                    bounded.insert(i, self.bound_shift(b, &mut at, i, limit, i32t));
                }
            }
        }
        let of_read: FxHashMap<u32, (V, V, V)> = reads
            .iter()
            .filter_map(|(shift, r)| bounded.get(shift).map(|&(s, room)| r.iter().map(move |&(i, off)| (i, (off, s, room)))))
            .flatten()
            .collect();
        for b in 0..self.blocks.len() {
            let mut at = 0;
            while let Some(&i) = self.blocks[b].body.get(at) {
                if let Some(&(off, s, room)) = of_read.get(&i) {
                    let within = self.emit_dx_op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[off, room]);
                    self.place_last(b, &mut at);
                    self.insts[i as usize].op = Op::Bin(Bin::Add, within, s);
                }
                at += 1;
            }
        }
        // (what checked each sum is read by nothing now)
        let effects = self.effects();
        self.drop_dead_insts(&effects);
        self.drop_unused_functions();
    }

    /// `UMin(shift, limit)` and `limit` less that, at place `at` of block `b`.
    fn bound_shift(&mut self, b: usize, at: &mut usize, shift: u32, limit: V, i32t: Ty) -> (V, V) {
        let s = self.emit_dx_op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[V::Inst(shift), limit]);
        self.place_last(b, at);
        let room = self.bin(b, Bin::Sub, limit, s);
        self.place_last(b, at);
        (s, room)
    }

    /// Every place of a pixel program in a heap that all its lanes have together, and that is not fixed in the code, is read from the first of them,
    /// and bounded after that: a view's by `last_view` (nought: not at all), a sampler's by the last a heap can have. AMD's driver can else open a
    /// place far outside the heap, and the card is lost (`emit::set_radeon`).
    pub(crate) fn views_of_the_first_lane(&mut self, last_view: u32) {
        const LAST_SAMPLER: u32 = 2047;
        let i32t = self.int(32);
        let mut any = false;
        for b in 0..self.blocks.len() {
            let mut read: Vec<(V, u32, V)> = Vec::new();
            let mut at = 0;
            while let Some(&i) = self.blocks[b].body.get(at) {
                if let Some((index, sampler)) = self.common_place(i) {
                    let last = if sampler { LAST_SAMPLER } else { last_view };
                    // (Bounded already: by the least of both, and the first lane's comes before that.)
                    let (from, last) = match self.op_of(index).and_then(|op| self.umin_limit(op)) {
                        Some((from, limit)) => (from, if last == 0 { limit as u32 } else { last.min(limit as u32) }),
                        None => (index, last),
                    };
                    let there = read.iter().find(|r| (r.0, r.1) == (from, last)).map(|r| r.2);
                    let place = there.unwrap_or_else(|| {
                        let mut place = self.emit_dx_op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[from]);
                        self.place_last(b, &mut at);
                        if last != 0 {
                            let last = self.i32(last);
                            place = self.emit_dx_op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[place, last]);
                            self.place_last(b, &mut at);
                        }
                        read.push((from, last, place));
                        place
                    });
                    if let Op::Call(_, args) = &mut self.insts[i as usize].op {
                        args[1] = place;
                    }
                    any = true;
                }
                at += 1;
            }
        }
        if any {
            let effects = self.effects();
            self.drop_dead_insts(&effects);
            self.drop_unused_functions();
        }
    }

    /// The place an instruction opens in a heap, if all lanes have it together and the code does not fix it; and whether it is a sampler's.
    fn common_place(&self, i: u32) -> Option<(V, bool)> {
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        let &[_, index, sampler, differs] = &args[..] else { return None };
        let says = |v: V| self.int_value(v).is_some_and(|v| v != 0);
        let ours = self.funcs[*f as usize].name == "dx.op.createHandleFromHeap" && matches!(index, V::Inst(_)) && !says(differs);
        ours.then(|| (index, says(sampler)))
    }

    /// Moves the last instruction of block `b` to place `at`, which is behind it then.
    fn place_last(&mut self, b: usize, at: &mut usize) {
        let body = &mut self.blocks[b].body;
        if let Some(last) = body.pop() {
            body.insert(*at, last);
            *at += 1;
        }
    }

    // ---- shared helpers ----

    pub(super) fn op_of(&self, v: V) -> Option<&Op> {
        let V::Inst(i) = v else { return None };
        Some(&self.insts[i as usize].op)
    }

    fn undef_value(&self, v: V) -> bool {
        matches!(v, V::Const(c) if matches!(self.consts[c as usize].1, Const::Undef))
    }

    /// Whether `a` dominates `b` in the tree of immediate dominators `idom`.
    fn dominates(idom: &[usize], a: usize, mut b: usize) -> bool {
        loop {
            if b == a {
                return true;
            }
            let p = idom[b];
            if p == b || p == usize::MAX {
                return false;
            }
            b = p;
        }
    }

    /// Everything that read a replaced value reads its replacement; replaced joins leave
    /// their blocks.
    pub(in crate::emit::bitcode) fn rewrite_values(&mut self, repl: &[Option<V>]) {
        for blk in &mut self.blocks {
            blk.phis.retain(|&p| repl[p as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(repl, v));
            }
        }
    }

    /// Every instruction's uses by instructions and branches of any block.
    fn use_counts(&self) -> Vec<u32> {
        let mut uses = vec![0u32; self.insts.len()];
        for blk in &self.blocks {
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        uses[u as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), _, _)) = blk.term {
                uses[c as usize] += 1;
            }
        }
        uses
    }

    /// A call of `dx.op.<suffix>` (declared on first use) in `block`.
    pub(super) fn emit_dx_op(&mut self, block: usize, suffix: &str, attr: Attr, ret: Ty, opcode: u32, args: &[V]) -> V {
        let i32t = self.int(32);
        let mut params = Vec::with_capacity(args.len() + 1);
        params.push(i32t);
        for &a in args {
            params.push(self.type_of(a));
        }
        let fty = self.func_ty(ret, params);
        self.ptr(fty);
        let fn_v = self.function(&format!("dx.op.{suffix}"), fty, Some(attr), false);
        let mut call_args = Vec::with_capacity(args.len() + 1);
        call_args.push(self.i32(opcode));
        call_args.extend_from_slice(args);
        self.call(block, fn_v, call_args)
    }

    /// An upper bound on the unsigned value of the 32-bit integer `v` (`u32::MAX` where
    /// none is known), from constants, clamps (`UMin`), masks, bit field extracts, thread
    /// numbers, and the shifts, sums and products of those that cannot wrap; `depth`
    /// instructions deep at most. A join is unknown (its operands may come later); so is a
    /// division by what may be zero (D3D gives all ones).
    pub(crate) fn upper_bound(&self, v: V, depth: u32) -> u64 {
        const ANY: u64 = 0xFFFF_FFFF;
        if let Some((_, k)) = self.int_k(v) {
            return k.min(ANY);
        }
        let (Some(depth), V::Inst(i)) = (depth.checked_sub(1), v) else { return ANY };
        let ub = |x: V| self.upper_bound(x, depth);
        let fit = |b: u64| b.min(ANY);
        let k = |x: V| self.int_k(x).map(|k| k.1);
        let inst = &self.insts[i as usize];
        if self.int_bits(inst.ty) != Some(32) {
            return ANY;
        }
        match &inst.op {
            Op::Bin(op, a, b) => match op {
                Bin::And => ub(*a).min(ub(*b)),
                // (a | b and a ^ b are at most a + b; a bound past 2^32 - 1 is none)
                Bin::Add | Bin::Or | Bin::Xor => fit(ub(*a).saturating_add(ub(*b))),
                Bin::Mul => fit(ub(*a).saturating_mul(ub(*b))),
                Bin::Shl => match k(*b) {
                    Some(s) if s < 32 => fit(ub(*a) << s),
                    _ => ANY,
                },
                Bin::LShr => match k(*b) {
                    Some(s) if s < 32 => ub(*a) >> s,
                    _ => ANY,
                },
                Bin::UDiv => match k(*b) {
                    Some(d) if d > 0 => ub(*a) / d,
                    _ => ANY,
                },
                Bin::URem => match k(*b) {
                    Some(d) if d > 0 => ub(*a).min(d - 1),
                    _ => ANY,
                },
                _ => ANY,
            },
            Op::Select(_, a, b) => ub(*a).max(ub(*b)),
            Op::Cast(Cast::ZExt, x) => self.int_bits(self.type_of(*x)).map_or(ANY, |bits| ub(*x).min(mask(bits))),
            Op::Call(f, args) if self.funcs[*f as usize].name.starts_with("dx.op.") => {
                match args.first().and_then(|a| k(*a)) {
                    // UMax(a, b)
                    Some(39) if args.len() == 3 => ub(args[1]).max(ub(args[2])),
                    // UMin(a, b)
                    Some(40) if args.len() == 3 => ub(args[1]).min(ub(args[2])),
                    // Ubfe(width, offset, value): the width taken mod 32, 0 giving 0
                    Some(52) if args.len() == 4 => k(args[1]).map_or(ANY, |w| (1u64 << (w & 31)) - 1),
                    // ThreadIdInGroup, FlattenedThreadIdInGroup: below a group's 1,024 threads
                    Some(95 | 96) => 1023,
                    // LegacyF32ToF16: the half in the low 16 bits
                    Some(130) => 0xFFFF,
                    _ => ANY,
                }
            }
            _ => ANY,
        }
    }

    // ---- raw buffer reads ([`WIDE`], [`NARROW`], [`WAVE_UNIFORM`]) ----

    /// A `rawBufferLoad` through a read-only raw buffer view (`annotateHandle` kind 11, no
    /// UAV bit): the function, the arguments, and the annotated handle.
    fn raw_srv_load(&self, i: u32) -> Option<(u32, &[V], V)> {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        if !self.funcs[*f as usize].name.starts_with("dx.op.rawBufferLoad.") {
            return None;
        }
        let V::Inst(handle) = *args.get(1)? else {
            return None;
        };
        let Op::Call(annotate, a) = &self.insts[handle as usize].op else {
            return None;
        };
        if self.funcs[*annotate as usize].name != "dx.op.annotateHandle" {
            return None;
        }
        let V::Const(props) = *a.get(2)? else {
            return None;
        };
        let Const::Aggregate(words) = &self.consts[props as usize].1 else {
            return None;
        };
        let src = *a.get(1)?;
        (self.int_k(V::Const(*words.first()?)) == Some((32, 11))).then_some((*f, args.as_slice(), src))
    }

    /// A byte-addressed `rawBufferLoad` (no element, an alignment of 4 or more) of 1 to 4
    /// dwords: the function, the arguments and the dwords.
    fn raw_read_args(&self, v: V) -> Option<(u32, &[V], u32)> {
        let Op::Call(f, args) = self.op_of(v)? else {
            return None;
        };
        if !matches!(self.funcs[*f as usize].name.as_str(), "dx.op.rawBufferLoad.i32" | "dx.op.rawBufferLoad.f32") {
            return None;
        }
        let [_, _, at, element, mask, align] = args[..] else {
            return None;
        };
        // Structured accesses have other bounds (the record's stride).
        if !self.undef_value(element)
            || self.undef_value(at)
            || !self.int_k(align).is_some_and(|(bits, k)| bits == 32 && k >= 4)
        {
            return None;
        }
        let width = match self.int_k(mask) {
            Some((8, 1)) => 1,
            Some((8, 3)) => 2,
            Some((8, 7)) => 3,
            Some((8, 15)) => 4,
            _ => return None,
        };
        Some((*f, args, width))
    }

    /// The operands of a `binary.i32` call of `opcode`.
    fn binary_i32_operands(&self, op: &Op, opcode: i64) -> Option<(V, V)> {
        let Op::Call(f, args) = op else { return None };
        let [code, a, b] = args[..] else {
            return None;
        };
        (self.int_value(code) == Some(opcode) && self.funcs[*f as usize].name == "dx.op.binary.i32").then_some((a, b))
    }

    /// The operand and limit of a `UMin` with a constant operand.
    fn umin_limit(&self, op: &Op) -> Option<(V, u64)> {
        let (a, b) = self.binary_i32_operands(op, 40)?;
        self.int_k(b).map(|(_, limit)| (a, limit)).or_else(|| self.int_k(a).map(|(_, limit)| (b, limit)))
    }

    /// Whether `a + b` (32 bits) cannot wrap, by [`Module::upper_bound`].
    fn add_cannot_wrap(&self, a: V, b: V) -> bool {
        self.upper_bound(a, 8).saturating_add(self.upper_bound(b, 8)) <= 0xFFFF_FFFF
    }

    /// Whether the low `count` bits of `v` are 0.
    fn low_bits_zero(&self, v: V, count: u32, depth: u32) -> bool {
        if count == 0 {
            return true;
        }
        if let Some((_, k)) = self.int_k(v) {
            return k.trailing_zeros() >= count;
        }
        if depth == 0 {
            return false;
        }
        let aligned = |x| self.low_bits_zero(x, count, depth - 1);
        match self.op_of(v) {
            Some(&Op::Bin(Bin::Shl, x, s)) => self.int_k(s).is_some_and(|(bits, s)| {
                s < u64::from(bits) && self.low_bits_zero(x, count.saturating_sub(s as u32), depth - 1)
            }),
            Some(&Op::Bin(Bin::Add | Bin::Sub | Bin::Or | Bin::Xor, a, b)) | Some(&Op::Select(_, a, b)) => {
                aligned(a) && aligned(b)
            }
            Some(&Op::Bin(Bin::And, a, b)) => aligned(a) || aligned(b),
            _ => false,
        }
    }

    /// The low 4 bits of `v` where they are the same whatever the program computes.
    fn low_nibble(&self, v: V, depth: u32) -> Option<u32> {
        if let Some((_, k)) = self.int_k(v) {
            return Some(k as u32 & 15);
        }
        let next = depth.checked_sub(1)?;
        let of = |x| self.low_nibble(x, next);
        let r = match *self.op_of(v)? {
            Op::Bin(Bin::Shl, x, s) => match self.int_k(s)? {
                (32, 4..=31) => 0,
                (32, s @ 0..=3) => of(x)? << s,
                _ => return None,
            },
            Op::Bin(Bin::Add, a, b) => of(a)?.wrapping_add(of(b)?),
            Op::Bin(Bin::Sub, a, b) => of(a)?.wrapping_sub(of(b)?),
            Op::Bin(Bin::Or, a, b) => of(a)? | of(b)?,
            Op::Bin(Bin::Xor, a, b) => of(a)? ^ of(b)?,
            // a 0 on either side is enough
            Op::Bin(Bin::And | Bin::Mul, a, b) if of(a) == Some(0) || of(b) == Some(0) => 0,
            Op::Bin(Bin::And, a, b) => of(a)? & of(b)?,
            Op::Bin(Bin::Mul, a, b) => of(a)? * of(b)?,
            _ => return None,
        };
        Some(r & 15)
    }

    /// For a byte address `at` whose place in its 16-byte row is known: that place, and, of a sum
    /// of `x` and a constant, `x` and the constant that gives the row's first byte.
    pub(in crate::emit) fn row_place(&self, at: V) -> Option<(u32, Option<(V, u32)>)> {
        let place = self.low_nibble(at, 8)?;
        let sum = match self.op_of(at) {
            Some(&Op::Bin(Bin::Add, a, b)) => match (self.int_k(a), self.int_k(b)) {
                (None, Some((32, k))) => Some((a, k)),
                (Some((32, k)), None) => Some((b, k)),
                _ => None,
            },
            _ => None,
        };
        Some((place, sum.map(|(x, k)| (x, (k as u32).wrapping_sub(place)))))
    }

    /// The trailing zero bits `v` surely has (a constant's, or a shift's, product's or
    /// mask's by a constant).
    fn low_zero_bits(&self, v: V) -> u32 {
        if let Some((32, k)) = self.int_k(v) {
            return (k as u32).trailing_zeros();
        }
        let V::Inst(id) = v else {
            return 0;
        };
        match &self.insts[id as usize].op {
            Op::Bin(Bin::Shl, _, s) => self.int_k(*s).map_or(0, |(_, k)| k.min(32) as u32),
            Op::Bin(Bin::Mul | Bin::And, a, b) => {
                let za = self.int_k(*a).map_or(0, |(_, k)| (k as u32).trailing_zeros());
                let zb = self.int_k(*b).map_or(0, |(_, k)| (k as u32).trailing_zeros());
                za.max(zb)
            }
            _ => 0,
        }
    }

    /// The sum in `UMax(sum, term)` when it is at least `term` already (it cannot wrap).
    fn nonwrapping_max_sum(&self, op: &Op) -> Option<V> {
        let (a, b) = self.binary_i32_operands(op, 39)?;
        for (sum, term) in [(a, b), (b, a)] {
            if let Some(&Op::Bin(Bin::Add, x, y)) = self.op_of(sum)
                && (term == x || term == y)
                && self.add_cannot_wrap(x, y)
            {
                return Some(sum);
            }
        }
        None
    }

    /// A byte address as terms and a constant: sums that cannot wrap, ors of a constant into
    /// zero bits, clamps that change nothing.
    fn split_byte_address(&self, at: V, depth: u32, terms: &mut Vec<V>, offset: &mut u32) {
        if let Some((32, k)) = self.int_k(at) {
            *offset = offset.wrapping_add(k as u32);
            return;
        }
        if depth != 0
            && let Some(op) = self.op_of(at)
        {
            let next = depth - 1;
            if let Some((x, limit)) = self.umin_limit(op)
                && self.upper_bound(x, 8) <= limit
            {
                return self.split_byte_address(x, next, terms, offset);
            }
            if let Some(sum) = self.nonwrapping_max_sum(op) {
                return self.split_byte_address(sum, next, terms, offset);
            }
            if let Op::Select(c, _, sum) = *op
                && let Some(&Op::Cmp(pred::IULT, checked_sum, base)) = self.op_of(c)
                && sum == checked_sum
                && let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(sum)
                && (base == a || base == b)
                && self.add_cannot_wrap(a, b)
            {
                return self.split_byte_address(sum, next, terms, offset);
            }
            if let Op::Bin(Bin::Add, a, b) = *op
                && self.add_cannot_wrap(a, b)
            {
                self.split_byte_address(a, next, terms, offset);
                return self.split_byte_address(b, next, terms, offset);
            }
            if let Op::Bin(Bin::Or, a, b) = *op {
                for (base, literal) in [(a, b), (b, a)] {
                    if let Some((32, k)) = self.int_k(literal)
                        && self.low_bits_zero(base, u64::BITS - k.leading_zeros(), 6)
                    {
                        *offset = offset.wrapping_add(k as u32);
                        return self.split_byte_address(base, next, terms, offset);
                    }
                }
            }
        }
        terms.push(at);
    }

    /// A raw read's address as sorted terms, a constant, and whether it was under the
    /// host's 2 GiB clamp (`UMin(x, 0x7fff_ffc0)`, taken off: the read is clamped again).
    fn raw_load_terms_offset(&self, v: V) -> Option<(Vec<V>, u32, bool)> {
        if let Some(op) = self.op_of(v)
            && let Some((inner, 0x7fff_ffc0)) = self.umin_limit(op)
        {
            let mut terms = Vec::new();
            let mut offset = 0u32;
            self.split_byte_address(inner, 6, &mut terms, &mut offset);
            terms.sort_unstable();
            return Some((terms, offset, true));
        }
        let mut terms = Vec::new();
        let mut offset = 0u32;
        self.split_byte_address(v, 6, &mut terms, &mut offset);
        if terms.len() == 1 && terms[0] == v && offset == 0 {
            let (base, off) = self.raw_addr_base_offset(v)?;
            let t = base.into_iter().collect();
            return Some((t, off, false));
        }
        terms.sort_unstable();
        Some((terms, offset, false))
    }

    fn raw_addr_base_offset(&self, v: V) -> Option<(Option<V>, u32)> {
        if let Some((32, k)) = self.int_k(v) {
            return Some((None, k as u32));
        }
        if let V::Inst(id) = v
            && let Op::Bin(Bin::Or, a, b) = &self.insts[id as usize].op
        {
            let (base, k) = if let Some((32, k)) = self.int_k(*b) {
                (*a, k as u32)
            } else if let Some((32, k)) = self.int_k(*a) {
                (*b, k as u32)
            } else {
                return Some((Some(v), 0));
            };
            if k == 0 || self.low_zero_bits(base) >= (32 - k.leading_zeros()) {
                return Some((Some(base), k));
            }
        }
        // (A sum with a constant is not split here: one that may wrap is not two places
        // 4 bytes apart; `split_byte_address` proves it first.)
        Some((Some(v), 0))
    }

    /// [`WIDE`]: reads of consecutive dwords (1, 2 or 3 each) of one read-only raw buffer view
    /// in one block, with no write between them and only their values used, are one read of
    /// up to 4 dwords, placed at the first of them. D3D12 checks each 32-bit component of a
    /// raw read against the view's bounds, so the dwords are those the reads gave.
    fn coalesce_raw_loads(&mut self) -> bool {
        let mut repl_extract: FxHashMap<(u32, u32), (V, u32)> = FxHashMap::default();
        let mut only_extract_uses = vec![true; self.insts.len()];
        for blk in &self.blocks {
            for &p in &blk.phis {
                for_each_operand(&self.insts[p as usize].op, |v| {
                    if let V::Inst(id) = v {
                        only_extract_uses[id as usize] = false;
                    }
                });
            }
            for &id in &blk.body {
                if matches!(self.insts[id as usize].op, Op::Extract(V::Inst(_), 0..=3)) {
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(src) = v {
                        only_extract_uses[src as usize] = false;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(id), _, _)) = blk.term {
                only_extract_uses[id as usize] = false;
            }
        }
        let effects = self.effects();
        let i32_ty = self.int(32);
        let mut def_block = vec![usize::MAX; self.insts.len()];
        let mut def_pos = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &p in &blk.phis {
                def_block[p as usize] = b;
            }
            for (pos, &id) in blk.body.iter().enumerate() {
                def_block[id as usize] = b;
                def_pos[id as usize] = pos;
            }
        }
        let is_before = |v: V, b: usize, pos: usize| -> bool {
            let V::Inst(id) = v else {
                return true;
            };
            (id as usize) < def_block.len() && (def_block[id as usize] != b || def_pos[id as usize] < pos)
        };

        #[derive(Clone)]
        struct Candidate {
            pos: usize,
            inst: u32,
            handle: V,
            terms: Vec<V>,
            clamped_2gb: bool,
            off: u32,
            width: u32,
            addr: V,
        }

        let mut any_changed = false;
        for b in 0..self.blocks.len() {
            let body_len = self.blocks[b].body.len();
            let mut region_id = 0usize;
            let mut by_key: std::collections::BTreeMap<(usize, V, Vec<V>, bool, u32), Vec<Candidate>> =
                std::collections::BTreeMap::new();
            for pos in 0..body_len {
                let id = self.blocks[b].body[pos];
                if self.class(&effects, id) == Effect::Writes {
                    region_id += 1;
                    continue;
                }
                let Some((f, args, _)) = self.raw_srv_load(id) else {
                    continue;
                };
                if !only_extract_uses[id as usize] {
                    continue;
                }
                let [_, handle, index, elem_off, mask_v, align_v] = args else {
                    continue;
                };
                if !self.undef_value(*elem_off) || self.int_k(*align_v) != Some((32, 4)) {
                    continue;
                }
                let width = match self.int_k(*mask_v) {
                    Some((8, 1)) => 1,
                    Some((8, 3)) => 2,
                    Some((8, 7)) => 3,
                    _ => continue,
                };
                let Some((terms, off, clamped_2gb)) = self.raw_load_terms_offset(*index) else {
                    continue;
                };
                if !terms.is_empty() && off >= 0x1000_0000 {
                    continue;
                }
                by_key.entry((region_id, *handle, terms.clone(), clamped_2gb, f)).or_default().push(Candidate {
                    pos,
                    inst: id,
                    handle: *handle,
                    terms,
                    clamped_2gb,
                    off,
                    width,
                    addr: *index,
                });
            }
            if by_key.is_empty() {
                continue;
            }
            let mut removed = vec![false; body_len];
            let mut insertions: Vec<(usize, u32)> = Vec::new();
            for (_, mut cands) in by_key {
                if cands.len() < 2 {
                    continue;
                }
                cands.sort_by_key(|c| (c.off, c.pos));
                let mut i = 0;
                while i < cands.len() {
                    let run_start = cands[i].off;
                    let mut run = vec![cands[i].clone()];
                    let mut cur_end = run_start.saturating_add(4 * cands[i].width);
                    let mut j = i + 1;
                    // (a gap of one dword between two reads is read too, and not used; a read
                    // overlapping the run stays as it is)
                    while j < cands.len() && cur_end - run_start < 16 {
                        if let Some(new_end) = cands[j].off.checked_add(4 * cands[j].width)
                            && cands[j].off >= cur_end
                            && cands[j].off <= cur_end + 4
                            && new_end - run_start <= 16
                        {
                            cur_end = new_end;
                            run.push(cands[j].clone());
                            j += 1;
                        } else if cands[j].off < cur_end {
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    let total_dwords = (cur_end - run_start) / 4;
                    i = if run.len() >= 2 { j } else { i + 1 };
                    if run.len() < 2 {
                        continue;
                    }
                    let first_pos = run.iter().map(|c| c.pos).min().unwrap();
                    let min_cand = &run[0];
                    if !is_before(min_cand.handle, b, first_pos) || !min_cand.terms.iter().all(|&t| is_before(t, b, first_pos)) {
                        continue;
                    }
                    let wide_mask = self.i8(((1u32 << total_dwords) - 1) as u8);
                    let wide_addr = if is_before(min_cand.addr, b, first_pos) {
                        min_cand.addr
                    } else if !min_cand.terms.is_empty() {
                        let mut acc = min_cand.terms[0];
                        for &t in &min_cand.terms[1..] {
                            let add_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i32_ty, op: Op::Bin(Bin::Add, acc, t) });
                            insertions.push((first_pos, add_id));
                            acc = V::Inst(add_id);
                        }
                        if min_cand.off != 0 {
                            let off_c = self.i32(min_cand.off);
                            let add_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i32_ty, op: Op::Bin(Bin::Add, acc, off_c) });
                            insertions.push((first_pos, add_id));
                            acc = V::Inst(add_id);
                        }
                        if min_cand.clamped_2gb {
                            let sig = self.func_ty(i32_ty, vec![i32_ty; 3]);
                            self.ptr(sig);
                            let V::Func(bin_f) = self.function("dx.op.binary.i32", sig, Some(Attr::ReadNone), false) else {
                                unreachable!("a function")
                            };
                            let k40 = self.i32(40);
                            let k_limit = self.i32(0x7fff_ffc0);
                            let umin_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i32_ty, op: Op::Call(bin_f, vec![k40, acc, k_limit]) });
                            insertions.push((first_pos, umin_id));
                            acc = V::Inst(umin_id);
                        }
                        acc
                    } else {
                        continue;
                    };
                    if let Op::Call(_, ref mut args) = self.insts[min_cand.inst as usize].op {
                        args[2] = wide_addr;
                        args[4] = wide_mask;
                    }
                    if min_cand.pos != first_pos {
                        removed[min_cand.pos] = true;
                        insertions.push((first_pos, min_cand.inst));
                    }
                    let wide_v = V::Inst(min_cand.inst);
                    for c in &run {
                        let lane_base = (c.off - run_start) / 4;
                        if c.inst != min_cand.inst {
                            removed[c.pos] = true;
                        }
                        for k in 0..c.width {
                            let dst_lane = lane_base + k;
                            if !(c.inst == min_cand.inst && dst_lane == k) {
                                repl_extract.insert((c.inst, k), (wide_v, dst_lane));
                            }
                        }
                    }
                    any_changed = true;
                }
            }
            if !removed.iter().any(|&r| r) && insertions.is_empty() {
                continue;
            }
            insertions.sort_by_key(|&(pos, _)| pos);
            let old_body = std::mem::take(&mut self.blocks[b].body);
            let mut new_body = Vec::with_capacity(old_body.len() + insertions.len());
            let mut ins_it = insertions.into_iter().peekable();
            for (pos, id) in old_body.into_iter().enumerate() {
                while let Some(&(ins_pos, ins_id)) = ins_it.peek()
                    && ins_pos == pos
                {
                    new_body.push(ins_id);
                    ins_it.next();
                }
                if !removed[pos] {
                    new_body.push(id);
                }
            }
            new_body.extend(ins_it.map(|(_, id)| id));
            self.blocks[b].body = new_body;
        }
        if !repl_extract.is_empty() {
            for inst in &mut self.insts {
                if let Op::Extract(V::Inst(src), k) = inst.op
                    && let Some(&(new_v, new_k)) = repl_extract.get(&(src, k))
                {
                    inst.op = Op::Extract(new_v, new_k);
                }
            }
        }
        any_changed
    }

    /// [`NARROW`]: a raw read whose values are taken only by component, of the components up
    /// to the last one taken: its mask ends there (the components before it stay, the first
    /// with them: D3D checks each against the bounds, so what is left reads the same).
    fn narrow_raw_loads(&mut self) {
        let reached = self.reached();
        // Per instruction: the components 0-3 taken; 0xFF: a use other than one component
        // (the status, a join, an operand).
        let mut used_lanes = vec![0u8; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &p in &blk.phis {
                for_each_operand(&self.insts[p as usize].op, |v| {
                    if let V::Inst(src) = v {
                        used_lanes[src as usize] = 0xFF;
                    }
                });
            }
            for &id in &blk.body {
                if let Op::Extract(V::Inst(src), lane) = self.insts[id as usize].op {
                    if lane <= 3 {
                        if used_lanes[src as usize] != 0xFF {
                            used_lanes[src as usize] |= 1u8 << lane;
                        }
                    } else {
                        used_lanes[src as usize] = 0xFF;
                    }
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(src) = v {
                        used_lanes[src as usize] = 0xFF;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(src), _, _)) = blk.term {
                used_lanes[src as usize] = 0xFF;
            }
        }
        for b in 0..self.blocks.len() {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let id = self.blocks[b].body[pos];
                let lanes = used_lanes[id as usize];
                if lanes == 0 || lanes == 0xFF {
                    continue;
                }
                let Some((_, _, orig_w)) = self.raw_read_args(V::Inst(id)) else {
                    continue;
                };
                let max_lane = 31 - u32::from(lanes).leading_zeros();
                if max_lane + 1 < orig_w {
                    let new_mask = self.i8(((1u32 << (max_lane + 1)) - 1) as u8);
                    if let Op::Call(_, ref mut args) = self.insts[id as usize].op {
                        args[4] = new_mask;
                    }
                }
            }
        }
    }

    // ---- barriers ([`BARRIERS`]) ----

    fn barrier_mode(&self, inst_idx: u32) -> Option<u32> {
        let Op::Call(f, args) = &self.insts[inst_idx as usize].op else {
            return None;
        };
        if self.funcs[*f as usize].name == "dx.op.barrier"
            && let Some(&mode) = args.get(1)
            && let Some((_, bits)) = self.int_k(mode)
        {
            return Some(bits as u32);
        }
        None
    }

    /// [`BARRIERS`]: of two barriers in a row in one block with no memory access or call with
    /// an effect between them, the one whose flags the other's cover is left out.
    fn dedup_barriers(&mut self) {
        let effects = self.effects();
        for b in 0..self.blocks.len() {
            if self.blocks[b].body.len() < 2 {
                continue;
            }
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut keep = vec![true; body.len()];
            let mut last: Option<(usize, u32)> = None;
            let mut changed = false;
            for (pos, &inst_idx) in body.iter().enumerate() {
                if let Some(mode) = self.barrier_mode(inst_idx) {
                    if let Some((prev_pos, prev_mode)) = last {
                        if (prev_mode & mode) == mode {
                            keep[pos] = false;
                            changed = true;
                        } else if (prev_mode & mode) == prev_mode {
                            keep[prev_pos] = false;
                            last = Some((pos, mode));
                            changed = true;
                        } else {
                            last = Some((pos, mode));
                        }
                    } else {
                        last = Some((pos, mode));
                    }
                } else {
                    let sync_break = match &self.insts[inst_idx as usize].op {
                        Op::Load(..) | Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
                        Op::Call(f, _) => {
                            self.funcs[*f as usize].name == "dx.op.barrier"
                                || matches!(self.class(&effects, inst_idx), Effect::Reads | Effect::Writes)
                        }
                        _ => false,
                    };
                    if sync_break {
                        last = None;
                    }
                }
            }
            self.blocks[b].body = if changed {
                body.into_iter().zip(keep).filter_map(|(i, k)| k.then_some(i)).collect()
            } else {
                body
            };
        }
    }

    // ---- UAV fences ([`FENCES`]) ----

    /// [`FENCES`]: every barrier of mode 11 (the group meets, with a UAV fence and a group
    /// memory fence) becomes one of mode 9 (no UAV fence), if no lane can have touched a UAV
    /// when it comes to any UAV fence of the program.
    ///
    /// A UAV fence orders the UAV accesses its lanes made before it against those they make
    /// after it. With none before, there is nothing to order or to make visible. This holds
    /// for globally coherent views too: what another group wrote is ordered against this
    /// group's reads only once this group has seen something of it, by a UAV read or an
    /// atomic, and that is an access before the fence. Reads count for this reason, and
    /// because a lane may write after the fence what another lane read before it.
    ///
    /// Reads through a view known to be read-only hold no fence: a UAV fence orders UAV
    /// accesses alone, so it never promised anything of them, and the host has no state in
    /// which one resource is read through such a view and written through a UAV at once.
    ///
    /// All of the program's fences or none: lanes of a group that meet at different barriers
    /// are then in the same position, whichever way each of them came.
    fn drop_idle_uav_fences(&mut self) {
        let effects = self.effects();
        let touches: Vec<bool> =
            self.blocks.iter().map(|blk| blk.body.iter().any(|&i| self.may_touch_uav(&effects, i))).collect();
        // Per block: whether a UAV access may have run when a lane enters it, over every way
        // there (round a loop as well); `None` where no lane comes.
        let mut entry: Vec<Option<bool>> = vec![None; self.blocks.len()];
        entry[0] = Some(false);
        let mut work = vec![0usize];
        while let Some(b) = work.pop() {
            let out = Some(entry[b] == Some(true) || touches[b]);
            for &s in successors(self.blocks[b].term).iter() {
                // (`None` < `Some(false)` < `Some(true)`: each block is gone through twice at most)
                if entry[s] < out {
                    entry[s] = out;
                    work.push(s);
                }
            }
        }
        let mut idle = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            let Some(mut touched) = entry[b] else { continue };
            for &i in &blk.body {
                if !self.is_barrier(i) {
                    touched |= self.may_touch_uav(&effects, i);
                    continue;
                }
                // Bits 1 and 2: the UAV fences, of the whole device and of the group.
                match self.barrier_mode(i) {
                    Some(mode) if mode & 6 == 0 => {}
                    Some(mode) if !touched => {
                        if mode == 11 {
                            idle.push(i);
                        }
                    }
                    _ => return,
                }
            }
        }
        if idle.is_empty() {
            return;
        }
        let mode = self.i32(9);
        for i in idle {
            if let Op::Call(_, args) = &mut self.insts[i as usize].op {
                args[1] = mode;
            }
        }
    }

    fn is_barrier(&self, i: u32) -> bool {
        matches!(&self.insts[i as usize].op, Op::Call(f, _) if self.funcs[*f as usize].name == "dx.op.barrier")
    }

    /// Whether `i` may read or write a UAV: any call with an effect but a barrier, and any
    /// read of memory but through a view known to be read-only. (A pointer is to group memory
    /// or the lane's own: DXIL has none to a UAV.)
    fn may_touch_uav(&self, effects: &[Effect], i: u32) -> bool {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return false;
        };
        let name = self.funcs[*f as usize].name.as_str();
        if name == "dx.op.barrier" || name.starts_with("dx.op.createHandle") {
            return false;
        }
        match effects[*f as usize] {
            Effect::Pure | Effect::Lanes => false,
            Effect::Reads => !args.get(1).is_some_and(|&view| self.read_only_view(view)),
            Effect::Writes => true,
        }
    }

    /// Whether `view` is a handle annotated in place as no UAV (bit 12 of the first word of
    /// its properties clear).
    fn read_only_view(&self, view: V) -> bool {
        let Some(Op::Call(f, args)) = self.op_of(view) else {
            return false;
        };
        if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
            return false;
        }
        let Some(&V::Const(props)) = args.get(2) else {
            return false;
        };
        let Const::Aggregate(words) = &self.consts[props as usize].1 else {
            return false;
        };
        words.first().and_then(|&w| self.int_k(V::Const(w))).is_some_and(|(bits, k)| bits == 32 && k & 0x1000 == 0)
    }

    // ---- control flow ([`DIAMONDS`], [`LINEAR`]) ----

    /// [`DIAMONDS`]: a branch whose two arms hold four instructions without an effect at most
    /// between them (no division), one of them taking a value of an aggregate or the branch a
    /// test of a value below 0, and lead to one join: the arms run in the branching block and
    /// the join's values are selects there.
    fn fold_simple_diamonds(&mut self) {
        for _ in 0..8 {
            if self.blocks.len() < 3 {
                break;
            }
            let reached = self.reached();
            let mut incoming_edges = vec![0usize; self.blocks.len()];
            for (b, block) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &to in successors(block.term).iter() {
                    incoming_edges[to] += 1;
                }
            }
            let mut touched = vec![false; self.blocks.len()];
            let mut repl = vec![None; self.insts.len()];
            let mut changed = false;

            for entry in 0..self.blocks.len() {
                if !reached[entry] || touched[entry] {
                    continue;
                }
                let Some(Term::CondBr(cond, t, f)) = self.blocks[entry].term else {
                    continue;
                };
                if t == f {
                    continue;
                }
                let is_arm = |b: usize, m: usize, incoming: &[usize], touched: &[bool]| {
                    b != 0
                        && b != entry
                        && b != m
                        && !touched[b]
                        && incoming[b] == 1
                        && self.blocks[b].phis.is_empty()
                        && matches!(self.blocks[b].term, Some(Term::Br(x)) if x == m)
                };
                let Some(Term::Br(m)) = self.blocks[t].term else {
                    continue;
                };
                if m == 0
                    || m == entry
                    || touched[m]
                    || !is_arm(t, m, &incoming_edges, &touched)
                    || !is_arm(f, m, &incoming_edges, &touched)
                {
                    continue;
                }
                let pure_inst = |i: u32| {
                    matches!(&self.insts[i as usize].op, Op::Extract(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..))
                        || matches!(&self.insts[i as usize].op, Op::Bin(op, ..) if !matches!(op, Bin::SDiv | Bin::UDiv | Bin::URem))
                };
                let (tb, fb) = (&self.blocks[t].body, &self.blocks[f].body);
                if tb.len() + fb.len() > 4 || !tb.iter().all(|&i| pure_inst(i)) || !fb.iter().all(|&i| pure_inst(i)) {
                    continue;
                }
                let has_extract = tb.iter().chain(fb.iter()).any(|&i| matches!(self.insts[i as usize].op, Op::Extract(..)));
                let is_in_heap_cmp = matches!(
                    self.op_of(cond),
                    Some(&Op::Cmp(pred::SLT, _, zero)) if self.int_k(zero) == Some((32, 0))
                );
                if !has_extract && !is_in_heap_cmp {
                    continue;
                }
                let mut phi_pairs = Vec::with_capacity(self.blocks[m].phis.len());
                let mut phis_ok = true;
                for &p in &self.blocks[m].phis {
                    let Op::Phi(incoming) = &self.insts[p as usize].op else {
                        phis_ok = false;
                        break;
                    };
                    let vt = incoming.iter().rfind(|&&(_, from)| from == t).map(|&(v, _)| v);
                    let vf = incoming.iter().rfind(|&&(_, from)| from == f).map(|&(v, _)| v);
                    let (Some(vt), Some(vf)) = (vt, vf) else {
                        phis_ok = false;
                        break;
                    };
                    let ty = self.insts[p as usize].ty;
                    let select_legal = matches!(self.types[ty.0 as usize], TypeDef::Int(_) | TypeDef::Float | TypeDef::Double);
                    if vt != vf && !select_legal {
                        phis_ok = false;
                        break;
                    }
                    phi_pairs.push((p, vt, vf));
                }
                if !phis_ok {
                    continue;
                }
                let arm_t = std::mem::take(&mut self.blocks[t]);
                self.blocks[entry].body.extend(arm_t.body);
                let arm_f = std::mem::take(&mut self.blocks[f]);
                self.blocks[entry].body.extend(arm_f.body);
                touched[t] = true;
                touched[f] = true;
                let mut remaining_phis = Vec::new();
                for (p, vt, vf) in phi_pairs {
                    let sel = if vt == vf { vt } else { self.select(entry, cond, vt, vf) };
                    let Op::Phi(incoming) = &mut self.insts[p as usize].op else {
                        unreachable!("a join")
                    };
                    incoming.retain(|&(_, from)| reached[from] && from != t && from != f);
                    if incoming.is_empty() {
                        repl[p as usize] = Some(sel);
                    } else {
                        incoming.push((sel, entry));
                        remaining_phis.push(p);
                    }
                }
                self.blocks[m].phis = remaining_phis;
                self.blocks[entry].term = Some(Term::Br(m));
                incoming_edges[m] = incoming_edges[m].saturating_sub(1);
                touched[entry] = true;
                touched[m] = true;
                changed = true;
            }
            if !changed {
                break;
            }
            if repl.iter().any(Option::is_some) {
                repl.resize(self.insts.len(), None);
                self.rewrite_values(&repl);
            }
        }
    }

    /// [`LINEAR`]: a block reached by one jump alone continues the block before it. Calls
    /// stay in order and every join after it takes the same value on the renamed edge.
    fn merge_linear_blocks(&mut self) {
        if self.blocks.len() < 2 {
            return;
        }
        let reached = self.reached();
        let mut incoming_edges = vec![0; self.blocks.len()];
        for block in &self.blocks {
            for &to in successors(block.term).iter() {
                incoming_edges[to] += 1;
            }
        }
        let mut repl = vec![None; self.insts.len()];
        for b in (0..self.blocks.len()).filter(|&b| reached[b]) {
            while let Some(Term::Br(to)) = self.blocks[b].term {
                if to == 0 || to == b || incoming_edges[to] != 1 {
                    break;
                }
                let next = std::mem::take(&mut self.blocks[to]);
                for i in next.phis {
                    let Op::Phi(incoming) = &self.insts[i as usize].op else {
                        unreachable!("a join")
                    };
                    let &[(value, _)] = incoming.as_slice() else {
                        unreachable!("one incoming edge")
                    };
                    repl[i as usize] = Some(value);
                }
                self.blocks[b].body.extend(next.body);
                self.blocks[b].term = next.term;
                for &succ in successors(next.term).iter() {
                    for &i in &self.blocks[succ].phis {
                        let Op::Phi(incoming) = &mut self.insts[i as usize].op else {
                            unreachable!("a join")
                        };
                        for (_, from) in incoming {
                            if *from == to {
                                *from = b;
                            }
                        }
                    }
                }
            }
        }
        if repl.iter().any(Option::is_some) {
            self.rewrite_values(&repl);
        }
    }

    // ---- selects ([`SELECT_TREES`]) ----

    /// [`SELECT_TREES`]: `select(c1, select(c2, a, b), b)` is `select(c1 & c2, a, b)`,
    /// `select(c1, a, select(c2, a, b))` is `select(c1 | c2, a, b)`, the i1
    /// `select(c1, c2 | x, x)` is `(c1 & c2) | x`, and an operation both sides share comes
    /// out of the select (`select(c, k & a, k & b)` is `k & select(c, a, b)`, likewise `|`
    /// and a select of the same condition), where the inner value has no other use.
    fn simplify_select_trees(&mut self) -> bool {
        let mut any_changed = false;
        let i1_ty = self.int(1);
        for _ in 0..4 {
            let reached = self.reached();
            let mut uses = vec![0u32; self.insts.len()];
            for (b, blk) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &id in blk.phis.iter().chain(&blk.body) {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            uses[u as usize] += 1;
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                    uses[u as usize] += 1;
                }
            }
            let mut round_changed = false;
            for b in 0..self.blocks.len() {
                if !reached[b] || self.blocks[b].body.is_empty() {
                    continue;
                }
                let old_body = std::mem::take(&mut self.blocks[b].body);
                let mut new_body = Vec::with_capacity(old_body.len());
                for i in old_body {
                    let ty = self.insts[i as usize].ty;
                    if let Op::Select(c, t, f) = self.insts[i as usize].op {
                        // 1. `select(c1, select(c2, a, b), b)` -> `select(c1 & c2, a, b)`
                        if let V::Inst(ti) = t
                            && uses[ti as usize] == 1
                            && let Op::Select(c2, a, b_arm) = self.insts[ti as usize].op
                            && b_arm == f
                        {
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i1_ty, op: Op::Bin(Bin::And, c, c2) });
                            uses.push(1);
                            uses[ti as usize] = 0;
                            self.insts[i as usize].op = Op::Select(V::Inst(m_id), a, f);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 2. `select(c1, a, select(c2, a, b))` -> `select(c1 | c2, a, b)`
                        if let V::Inst(fi) = f
                            && uses[fi as usize] == 1
                            && let Op::Select(c2, a, b_arm) = self.insts[fi as usize].op
                            && a == t
                        {
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i1_ty, op: Op::Bin(Bin::Or, c, c2) });
                            uses.push(1);
                            uses[fi as usize] = 0;
                            self.insts[i as usize].op = Op::Select(V::Inst(m_id), t, b_arm);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 3. `select(c1, or(c2, x), x)` (i1) -> `or(c1 & c2, x)`
                        if ty == i1_ty
                            && let V::Inst(ti) = t
                            && uses[ti as usize] == 1
                            && let Op::Bin(Bin::Or, oa, ob) = self.insts[ti as usize].op
                            && (oa == f || ob == f)
                        {
                            let c2 = if oa == f { ob } else { oa };
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i1_ty, op: Op::Bin(Bin::And, c, c2) });
                            uses.push(1);
                            uses[ti as usize] = 0;
                            self.insts[i as usize].op = Op::Bin(Bin::Or, V::Inst(m_id), f);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 4. The operation both arms share, out of the select.
                        if let (V::Inst(ti), V::Inst(fi)) = (t, f)
                            && ti != fi
                            && (uses[ti as usize] == 1 || uses[fi as usize] == 1)
                        {
                            let factored = match (&self.insts[ti as usize].op, &self.insts[fi as usize].op) {
                                (&Op::Select(d1, a1, b1), &Op::Select(d2, a2, b2)) if d1 == d2 => {
                                    if a1 == a2 {
                                        Some((Op::Select(c, b1, b2), true, d1, a1))
                                    } else if b1 == b2 {
                                        Some((Op::Select(c, a1, a2), false, d1, b1))
                                    } else {
                                        None
                                    }
                                }
                                _ => None,
                            };
                            if let Some((inner_op, shared_true, d1, k)) = factored {
                                let s_id = self.insts.len() as u32;
                                self.insts.push(Inst { ty, op: inner_op });
                                uses.push(1);
                                uses[ti as usize] = uses[ti as usize].saturating_sub(1);
                                uses[fi as usize] = uses[fi as usize].saturating_sub(1);
                                self.insts[i as usize].op =
                                    if shared_true { Op::Select(d1, k, V::Inst(s_id)) } else { Op::Select(d1, V::Inst(s_id), k) };
                                new_body.push(s_id);
                                new_body.push(i);
                                round_changed = true;
                                continue;
                            }
                            if self.int_bits(ty).is_some()
                                && let (&Op::Bin(bop1, a1, b1), &Op::Bin(bop2, a2, b2)) =
                                    (&self.insts[ti as usize].op, &self.insts[fi as usize].op)
                                && bop1 == bop2
                                && matches!(bop1, Bin::And | Bin::Or)
                            {
                                let shared = if a1 == a2 {
                                    Some((a1, b1, b2))
                                } else if a1 == b2 {
                                    Some((a1, b1, a2))
                                } else if b1 == a2 {
                                    Some((b1, a1, b2))
                                } else if b1 == b2 {
                                    Some((b1, a1, a2))
                                } else {
                                    None
                                };
                                if let Some((k, o1, o2)) = shared {
                                    let s_id = self.insts.len() as u32;
                                    self.insts.push(Inst { ty, op: Op::Select(c, o1, o2) });
                                    uses.push(1);
                                    uses[ti as usize] = uses[ti as usize].saturating_sub(1);
                                    uses[fi as usize] = uses[fi as usize].saturating_sub(1);
                                    self.insts[i as usize].op = Op::Bin(bop1, k, V::Inst(s_id));
                                    new_body.push(s_id);
                                    new_body.push(i);
                                    round_changed = true;
                                    continue;
                                }
                            }
                        }
                    }
                    new_body.push(i);
                }
                self.blocks[b].body = new_body;
            }
            if !round_changed {
                break;
            }
            any_changed = true;
        }
        any_changed
    }
}
