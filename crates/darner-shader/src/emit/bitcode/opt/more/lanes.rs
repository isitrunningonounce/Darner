//! The passes about lanes ([`super::super::WAVE_UNIFORM`], [`super::super::WATERFALL`],
//! [`super::super::HEAP_HOIST`]) and the uniformity they rest on.

use super::super::super::{Attr, Bin, FxHashMap, Inst, Module, Op, Term, Ty, V, for_each_operand, pred, successors};
use super::super::{Effect, map_operands, resolve};

/// What makes two instructions of [`Module::hoist_heap_handles`] the same value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Bin(u8, V, V),
    Cast(u8, Ty, V),
    Cmp(u8, V, V),
    Select(V, V, V),
    Call(u32, Vec<V>),
}

/// Per instruction: its block (`usize::MAX`: in none), and per block the headers of the
/// natural loops it lies in, sorted.
pub(super) struct Places {
    def_block: Vec<usize>,
    loops: Vec<Vec<usize>>,
}

impl Places {
    /// Whether `v`, read in block `at`, was made with no loop left between (a value made
    /// in a loop is, after it, whatever each lane had when it left).
    pub(super) fn stays(&self, v: V, at: usize) -> bool {
        match v {
            V::Inst(i) => {
                let from = self.def_block[i as usize];
                from != usize::MAX
                    && at != usize::MAX
                    && self.loops[from].iter().all(|h| self.loops[at].binary_search(h).is_ok())
            }
            _ => true,
        }
    }

    pub(super) fn block_of(&self, i: u32) -> usize {
        self.def_block[i as usize]
    }
}

impl Module {
    /// Where each instruction is, and the loops each block is in.
    pub(super) fn places(&self) -> Places {
        let tree = self.dominator_tree();
        let n = self.blocks.len();
        let mut def_block = vec![usize::MAX; self.insts.len()];
        for &b in &tree.order {
            for &p in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                def_block[p as usize] = b;
            }
        }
        let mut loops: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut seen = vec![usize::MAX; n];
        for &header in &tree.order {
            let mut stack: Vec<usize> =
                tree.preds[header].iter().copied().filter(|&t| Self::dominates(&tree.idom, header, t)).collect();
            if stack.is_empty() {
                continue;
            }
            seen[header] = header;
            loops[header].push(header);
            while let Some(b) = stack.pop() {
                if seen[b] == header {
                    continue;
                }
                seen[b] = header;
                loops[b].push(header);
                stack.extend(tree.preds[b].iter().copied());
            }
        }
        for l in &mut loops {
            l.sort_unstable();
        }
        Places { def_block, loops }
    }

    /// The blocks where lanes a branch in `from` took apart come together by ways of their own:
    /// those two ways from it reach that share no block (its nearest dominator, counted from
    /// the branch on, is the branch). A way that leaves for good meets nothing. One that comes
    /// back to the branch's own block ends there, a new round of it; where two such ways do,
    /// that block is one of these too. A value a join takes by the way come is
    /// not alike in such a block, though each way's own is.
    fn split_joins(&self, from: usize) -> Vec<usize> {
        const NONE: usize = usize::MAX;
        let n = self.blocks.len();
        // The blocks reached, in reverse postorder; `from` stands first as the root.
        let mut order = Vec::new();
        let mut seen = vec![false; n];
        seen[from] = true;
        let mut stack = vec![(from, 0)];
        while let Some((b, k)) = stack.pop() {
            match successors(self.blocks[b].term).get(k).copied() {
                Some(s) => {
                    stack.push((b, k + 1));
                    if !seen[s] {
                        seen[s] = true;
                        stack.push((s, 0));
                    }
                }
                None => order.push(b),
            }
        }
        order.reverse();
        let mut place = vec![NONE; n];
        for (i, &b) in order.iter().enumerate() {
            place[b] = i;
        }
        // `from` once more, last: where the ways back to it end.
        let back = order.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); back + 1];
        for (i, &b) in order.iter().enumerate() {
            for &s in successors(self.blocks[b].term).iter() {
                preds[if s == from { back } else { place[s] }].push(i);
            }
        }
        // Nearest dominators by place (Cooper, Harvey, Kennedy).
        order.push(from);
        let mut idom = vec![NONE; order.len()];
        idom[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for i in 1..order.len() {
                let mut new = NONE;
                for &p in &preds[i] {
                    if idom[p] == NONE {
                        continue;
                    }
                    if new == NONE {
                        new = p;
                        continue;
                    }
                    let (mut a, mut b) = (new, p);
                    while a != b {
                        while a > b {
                            a = idom[a];
                        }
                        while b > a {
                            b = idom[b];
                        }
                    }
                    new = a;
                }
                if idom[i] != new {
                    idom[i] = new;
                    changed = true;
                }
            }
        }
        // (a block with one way into it joins nothing)
        (1..order.len()).filter(|&i| idom[i] == 0 && preds[i].len() > 1).map(|i| order[i]).collect()
    }

    /// Which values every lane that runs their instruction holds alike, at every use there
    /// (the fixed point from "all" down), with one rule more: an operand made in a loop the
    /// instruction is not in is not one (each lane holds what it had when it left the loop).
    pub(super) fn wave_uniform_set(&self) -> Vec<bool> {
        let mut uni = vec![false; self.insts.len()];
        if self.blocks.is_empty() {
            return uni;
        }
        let tree = self.dominator_tree();
        let places = self.places();
        let loops = crate::emit::loop_alike();
        // With it: the blocks where lanes some branch took apart meet, and the branches whose
        // meetings are in it.
        let mut split = vec![false; self.blocks.len()];
        let mut asked = vec![false; self.blocks.len()];
        let op_uniform = |id: u32, uni: &[bool], split: &[bool]| -> bool {
            let at = places.block_of(id);
            let is_u = |v: V| match v {
                V::Const(_) | V::Global(_) | V::Func(_) => true,
                V::Inst(i) => uni[i as usize] && places.stays(v, at),
            };
            match &self.insts[id as usize].op {
                Op::Bin(_, a, b) | Op::Cmp(_, a, b) => is_u(*a) && is_u(*b),
                Op::Cast(_, v) | Op::Extract(v, _) => is_u(*v),
                Op::Select(c, t, f) => {
                    (is_u(*t) && is_u(*f))
                        && (is_u(*c) || self.wave_rlf_arg(*t) == Some(*f) || self.wave_rlf_arg(*f) == Some(*t))
                }
                Op::Phi(incoming) => {
                    let b = at;
                    if b == usize::MAX || b == 0 || tree.idom[b] == usize::MAX {
                        return false;
                    }
                    if !incoming.iter().all(|&(v, _)| is_u(v)) {
                        return false;
                    }
                    if loops {
                        return !split[b];
                    }
                    // A join of values alike is alike where no branch the lanes may take
                    // apart lies between the block above and the join.
                    let n_blocks = self.blocks.len();
                    let mut visited = vec![false; n_blocks];
                    let mut can_escape = vec![false; n_blocks];
                    let mut region = Vec::new();
                    let mut stack = Vec::new();
                    for &(_, pred) in incoming {
                        if pred >= n_blocks || tree.idom[pred] == usize::MAX {
                            return false;
                        }
                        let stop = if Self::dominates(&tree.idom, b, pred) { b } else { tree.idom[b] };
                        for &u in &region {
                            visited[u] = false;
                            can_escape[u] = false;
                        }
                        region.clear();
                        stack.clear();
                        stack.push(pred);
                        visited[pred] = true;
                        region.push(pred);
                        while let Some(x) = stack.pop() {
                            if x == stop {
                                continue;
                            }
                            if x == 0 {
                                return false;
                            }
                            for &p in &tree.preds[x] {
                                if !visited[p] {
                                    visited[p] = true;
                                    region.push(p);
                                    stack.push(p);
                                }
                            }
                        }
                        let mut changed_esc = true;
                        while changed_esc {
                            changed_esc = false;
                            for &u in &region {
                                if u == pred || u == stop || can_escape[u] {
                                    continue;
                                }
                                let escapes = successors(self.blocks[u].term).iter().any(|&s| {
                                    !visited[s] || (stop == b && s == stop) || (s != pred && s != stop && can_escape[s])
                                });
                                if escapes {
                                    can_escape[u] = true;
                                    changed_esc = true;
                                }
                            }
                        }
                        for &x in &region {
                            let Some(Term::CondBr(c, t, f)) = self.blocks[x].term else {
                                continue;
                            };
                            if is_u(c) {
                                continue;
                            }
                            if x == pred || x == stop {
                                return false;
                            }
                            if !visited[t]
                                || !visited[f]
                                || (stop == b && (t == stop || f == stop))
                                || can_escape[t]
                                || can_escape[f]
                            {
                                return false;
                            }
                        }
                    }
                    true
                }
                Op::Call(f, args) => {
                    let name = self.funcs[*f as usize].name.as_str();
                    let short = name.strip_prefix("dx.op.").unwrap_or(name);
                    if short.starts_with("groupId.")
                        || short.starts_with("waveReadLaneFirst.")
                        || short.starts_with("waveActiveAllEqual.")
                        || short.starts_with("waveActiveOp.")
                        || short.starts_with("waveActiveBit.")
                        || short == "waveAnyTrue"
                        || short == "waveAllTrue"
                        || short == "waveActiveBallot"
                        || short == "createHandleFromBinding"
                    {
                        true
                    } else if short.starts_with("cbufferLoadLegacy.") {
                        args.get(1).is_some_and(|&h| is_u(h)) && args.get(2).is_some_and(|&row| is_u(row))
                    } else if short == "createHandleFromHeap" {
                        args.get(3).is_some_and(|&nu| self.int_k(nu) == Some((1, 0)))
                            || args.get(1).is_some_and(|&idx| is_u(idx))
                    } else if short == "annotateHandle" {
                        args.get(1).is_some_and(|&h| is_u(h))
                    } else if short.starts_with("waveReadLaneAt.") {
                        args.get(2).is_some_and(|&lane| is_u(lane))
                    } else if short.starts_with("rawBufferLoad.") {
                        self.raw_srv_load(id).is_some()
                            && args.get(1).is_some_and(|&h| is_u(h))
                            && args.get(2).is_some_and(|&idx| is_u(idx))
                            && args.get(3).is_none_or(|&off| self.undef_value(off) || is_u(off))
                    } else if short.starts_with("unary.")
                        || short.starts_with("unaryBits.")
                        || short.starts_with("binary.")
                        || short.starts_with("tertiary.")
                        || short.starts_with("isSpecialFloat.")
                        || short.starts_with("dot")
                        || (loops && (short.starts_with("legacyF16ToF32") || short.starts_with("legacyF32ToF16")))
                    {
                        args.iter().skip(1).all(|&a| is_u(a))
                    } else {
                        false
                    }
                }
                _ => false,
            }
        };
        for id in 0..self.insts.len() as u32 {
            if places.block_of(id) != usize::MAX
                && matches!(
                    self.insts[id as usize].op,
                    Op::Bin(..) | Op::Cmp(..) | Op::Cast(..) | Op::Extract(..) | Op::Select(..) | Op::Phi(..) | Op::Call(..)
                )
            {
                uni[id as usize] = true;
            }
        }
        loop {
            let mut changed = false;
            if loops {
                for b in 0..self.blocks.len() {
                    if asked[b] || tree.idom[b] == usize::MAX {
                        continue;
                    }
                    if let Some(Term::CondBr(c, t, f)) = self.blocks[b].term
                        && t != f
                        && !self.uniform_at(&uni, &places, c, b)
                    {
                        asked[b] = true;
                        for j in self.split_joins(b) {
                            changed |= !split[j];
                            split[j] = true;
                        }
                    }
                }
            }
            for id in 0..self.insts.len() as u32 {
                if uni[id as usize] && !op_uniform(id, &uni, &split) {
                    uni[id as usize] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        uni
    }

    /// Whether `v`, read in block `at`, is a value every lane there holds alike.
    pub(super) fn uniform_at(&self, uni: &[bool], places: &Places, v: V, at: usize) -> bool {
        match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(i) => uni[i as usize] && places.stays(v, at),
        }
    }

    /// [`super::super::WAVE_UNIFORM`]: `waveReadLaneFirst(v)` of a `v` every lane holds alike
    /// is `v`, and a heap handle whose index every lane holds alike is not marked
    /// non-uniform (but for one a size query reads: AMD's compiler faults on those,
    /// `amdxc64.dll+0x861b9f`).
    pub(super) fn fold_uniform_wave_reads(&mut self) -> bool {
        let uni = self.wave_uniform_set();
        let places = self.places();
        let mut keep_nu = vec![false; self.insts.len()];
        for blk in &self.blocks {
            for &id in &blk.body {
                if let Op::Call(f, args) = &self.insts[id as usize].op
                    && self.funcs[*f as usize].name == "dx.op.getDimensions"
                    && let Some(&V::Inst(h)) = args.get(1)
                {
                    keep_nu[h as usize] = true;
                    if let Op::Call(af, aargs) = &self.insts[h as usize].op
                        && self.funcs[*af as usize].name == "dx.op.annotateHandle"
                        && let Some(&V::Inst(inner)) = aargs.get(1)
                    {
                        keep_nu[inner as usize] = true;
                    }
                }
            }
        }
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut clear_nu: Vec<usize> = Vec::new();
        let mut any_repl = false;
        for (b, blk) in self.blocks.iter().enumerate() {
            for &id in &blk.body {
                if places.block_of(id) != b {
                    continue;
                }
                let Op::Call(f, args) = &self.insts[id as usize].op else { continue };
                let name = self.funcs[*f as usize].name.as_str();
                if name.starts_with("dx.op.waveReadLaneFirst.")
                    && args.first().is_some_and(|&op| self.int_k(op) == Some((32, 118)))
                    && let Some(&arg) = args.get(1)
                    && self.uniform_at(&uni, &places, arg, b)
                {
                    repl[id as usize] = Some(arg);
                    any_repl = true;
                } else if name == "dx.op.createHandleFromHeap"
                    && !keep_nu[id as usize]
                    && let Some(&idx) = args.get(1)
                    && let Some(&nu) = args.get(3)
                    && self.int_k(nu) == Some((1, 1))
                    && self.uniform_at(&uni, &places, idx, b)
                {
                    clear_nu.push(id as usize);
                }
            }
        }
        if !any_repl && clear_nu.is_empty() {
            return false;
        }
        if !clear_nu.is_empty() {
            let f_false = self.bool(false);
            for id in clear_nu {
                if let Op::Call(_, ref mut args) = self.insts[id].op {
                    args[3] = f_false;
                }
            }
        }
        if any_repl {
            for inst in &mut self.insts {
                map_operands(&mut inst.op, |v| resolve(&repl, v));
            }
            for blk in &mut self.blocks {
                if let Some(Term::CondBr(c, t, f)) = blk.term {
                    blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
                }
            }
        }
        true
    }

    /// The operand of a `waveReadLaneFirst` call.
    pub(super) fn wave_rlf_arg(&self, v: V) -> Option<V> {
        let V::Inst(id) = v else { return None };
        let Op::Call(f, args) = &self.insts[id as usize].op else {
            return None;
        };
        if self.funcs[*f as usize].name.starts_with("dx.op.waveReadLaneFirst.")
            && args.first().is_some_and(|&op| self.int_k(op) == Some((32, 118)))
        {
            args.get(1).copied()
        } else {
            None
        }
    }

    /// Whether `rlf_v`, with the `waveReadLaneFirst` calls inside the loop (`in_hdr`) taken
    /// as their operands, is the same expression as `inv_v`, made outside the loop.
    fn strip_rlf_eq(&self, in_hdr: &[bool], rlf_v: V, inv_v: V, depth: u8) -> bool {
        if depth > 16 {
            return false;
        }
        if let Some(arg) = self.wave_rlf_arg(rlf_v) {
            return self.strip_rlf_eq(in_hdr, arg, inv_v, depth + 1);
        }
        if let V::Inst(ri) = rlf_v
            && let Op::Select(_, t, f) = &self.insts[ri as usize].op
            && (self.wave_rlf_arg(*t) == Some(*f) || self.wave_rlf_arg(*f) == Some(*t))
        {
            let inner = if self.wave_rlf_arg(*t) == Some(*f) { *f } else { *t };
            return self.strip_rlf_eq(in_hdr, inner, inv_v, depth + 1);
        }
        if let (Some(ka), Some(kb)) = (self.int_k(rlf_v), self.int_k(inv_v)) {
            return ka == kb;
        }
        if let V::Inst(ri) = rlf_v
            && !in_hdr[ri as usize]
        {
            return rlf_v == inv_v;
        }
        let (V::Inst(ri), V::Inst(ii)) = (rlf_v, inv_v) else {
            return rlf_v == inv_v;
        };
        if in_hdr[ii as usize] {
            return false;
        }
        match (&self.insts[ri as usize].op, &self.insts[ii as usize].op) {
            (Op::Cast(ca, xa), Op::Cast(cb, xb)) => {
                ca == cb
                    && self.insts[ri as usize].ty == self.insts[ii as usize].ty
                    && self.strip_rlf_eq(in_hdr, *xa, *xb, depth + 1)
            }
            (Op::Extract(xa, ia), Op::Extract(xb, ib)) => ia == ib && self.strip_rlf_eq(in_hdr, *xa, *xb, depth + 1),
            (Op::Bin(oa, la, ra), Op::Bin(ob, lb, rb)) if oa == ob => {
                if self.strip_rlf_eq(in_hdr, *la, *lb, depth + 1) && self.strip_rlf_eq(in_hdr, *ra, *rb, depth + 1) {
                    return true;
                }
                // Integer operations that commute (a float one's NaN depends on the order).
                matches!(oa, Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor)
                    && self.int_bits(self.insts[ri as usize].ty).is_some()
                    && self.strip_rlf_eq(in_hdr, *la, *rb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *lb, depth + 1)
            }
            (Op::Cmp(pa, la, ra), Op::Cmp(pb, lb, rb)) if pa == pb => {
                if self.strip_rlf_eq(in_hdr, *la, *lb, depth + 1) && self.strip_rlf_eq(in_hdr, *ra, *rb, depth + 1) {
                    return true;
                }
                matches!(*pa, pred::EQ | pred::NE | pred::OEQ | pred::UEQ | pred::UNE)
                    && self.strip_rlf_eq(in_hdr, *la, *rb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *lb, depth + 1)
            }
            (Op::Select(ca, ta, fa), Op::Select(cb, tb, fb)) => {
                self.strip_rlf_eq(in_hdr, *ca, *cb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ta, *tb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *fa, *fb, depth + 1)
            }
            _ => false,
        }
    }

    fn flatten_bool_and(&self, v: V, out: &mut Vec<V>, depth: u8) {
        if depth < 16
            && let V::Inst(id) = v
            && let Op::Bin(Bin::And, a, b) = self.insts[id as usize].op
        {
            self.flatten_bool_and(a, out, depth + 1);
            self.flatten_bool_and(b, out, depth + 1);
            return;
        }
        out.push(v);
    }

    /// The terms of an `and` that `v` is the negation of (`!(a & b)`, a select chain of
    /// them, an `or` of them): whether `v` is of that form.
    fn collect_negated_conjuncts(&self, v: V, out: &mut Vec<V>, depth: u8) -> bool {
        if depth > 16 {
            return false;
        }
        let V::Inst(id) = v else { return false };
        match self.insts[id as usize].op {
            Op::Bin(Bin::Xor, a, b) => {
                if self.int_k(b) == Some((1, 1)) {
                    self.flatten_bool_and(a, out, 0);
                    true
                } else if self.int_k(a) == Some((1, 1)) {
                    self.flatten_bool_and(b, out, 0);
                    true
                } else {
                    false
                }
            }
            Op::Select(cond, t, f) if self.int_k(f) == Some((1, 1)) => {
                self.flatten_bool_and(cond, out, 0);
                self.collect_negated_conjuncts(t, out, depth + 1)
            }
            Op::Select(cond, t, f) if self.int_k(t) == Some((1, 1)) => {
                let V::Inst(cid) = cond else { return false };
                let Op::Bin(Bin::Xor, a, b) = self.insts[cid as usize].op else {
                    return false;
                };
                if self.int_k(b) == Some((1, 1)) {
                    self.flatten_bool_and(a, out, 0);
                } else if self.int_k(a) == Some((1, 1)) {
                    self.flatten_bool_and(b, out, 0);
                } else {
                    return false;
                }
                self.collect_negated_conjuncts(f, out, depth + 1)
            }
            Op::Bin(Bin::Or, a, b) => {
                self.collect_negated_conjuncts(a, out, depth + 1) && self.collect_negated_conjuncts(b, out, depth + 1)
            }
            _ => false,
        }
    }

    /// [`super::super::WATERFALL`]: a loop of one block that compares the first lane's copy
    /// of a few values (`waveReadLaneFirst`) with the lane's own, made before the loop, and
    /// takes its payload where they match, for 64 rounds or more: each round the first lane
    /// left matches, so every lane of a wave of 64 or fewer matches; a payload that reads
    /// nothing the rounds made is that payload made once, before the loop, in every lane.
    pub(super) fn collapse_invariant_wave_waterfalls(&mut self) -> bool {
        let n_blocks = self.blocks.len();
        if n_blocks < 3 {
            return false;
        }
        let effects = self.effects();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n_blocks];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &s in successors(blk.term).iter() {
                preds[s].push(b);
            }
        }
        let reached = self.reached();
        let uses = self.use_counts();
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut any = false;

        for hdr in 1..n_blocks {
            if !reached[hdr] || preds[hdr].len() != 2 {
                continue;
            }
            let pre = if preds[hdr][0] == hdr && preds[hdr][1] != hdr {
                preds[hdr][1]
            } else if preds[hdr][1] == hdr && preds[hdr][0] != hdr {
                preds[hdr][0]
            } else {
                continue;
            };
            if !matches!(self.blocks[pre].term, Some(Term::Br(t)) if t == hdr) {
                continue;
            }
            let Some(Term::CondBr(cond_v, t_blk, f_blk)) = self.blocks[hdr].term else {
                continue;
            };
            let (cont_on_true, exit_b) = if t_blk == hdr && f_blk != hdr {
                (true, f_blk)
            } else if f_blk == hdr && t_blk != hdr {
                (false, t_blk)
            } else {
                continue;
            };
            if self.blocks[hdr].phis.is_empty() {
                continue;
            }
            // Nothing written, no lane operation but the first-lane reads.
            let effects_ok = self.blocks[hdr].body.iter().all(|&id| match self.class(&effects, id) {
                Effect::Pure | Effect::Reads => true,
                Effect::Lanes => self.wave_rlf_arg(V::Inst(id)).is_some(),
                Effect::Writes => false,
            });
            if !effects_ok {
                continue;
            }
            let mut in_hdr = vec![false; self.insts.len()];
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                in_hdr[id as usize] = true;
            }
            let two_arm = |phi_id: u32| -> Option<(V, V)> {
                let Op::Phi(inc) = &self.insts[phi_id as usize].op else {
                    return None;
                };
                if inc.len() != 2 {
                    return None;
                }
                if inc[0].1 == pre && inc[1].1 == hdr {
                    Some((inc[0].0, inc[1].0))
                } else if inc[1].1 == pre && inc[0].1 == hdr {
                    Some((inc[1].0, inc[0].0))
                } else {
                    None
                }
            };
            let mut counter: Option<(u32, u32, u32)> = None;
            let mut acc_phis: Vec<(u32, u32)> = Vec::new();
            let mut match_cond: Option<V> = None;
            let mut phis_ok = true;
            for &phi_id in &self.blocks[hdr].phis {
                let Some((pre_v, back_v)) = two_arm(phi_id) else {
                    phis_ok = false;
                    break;
                };
                if let Some((w, 0)) = self.int_k(pre_v)
                    && let V::Inst(next_id) = back_v
                    && in_hdr[next_id as usize]
                    && let Op::Bin(Bin::Add, a, b) = self.insts[next_id as usize].op
                    && ((a == V::Inst(phi_id) && self.int_k(b) == Some((w, 1)))
                        || (b == V::Inst(phi_id) && self.int_k(a) == Some((w, 1))))
                {
                    if counter.is_some() {
                        phis_ok = false;
                        break;
                    }
                    counter = Some((phi_id, w, next_id));
                    continue;
                }
                let V::Inst(upd_id) = back_v else {
                    phis_ok = false;
                    break;
                };
                let Op::Select(sel_c, _, sel_f) = self.insts[upd_id as usize].op else {
                    phis_ok = false;
                    break;
                };
                if !in_hdr[upd_id as usize] || sel_f != V::Inst(phi_id) {
                    phis_ok = false;
                    break;
                }
                match match_cond {
                    None => match_cond = Some(sel_c),
                    Some(prev_c) if prev_c == sel_c => {}
                    Some(_) => {
                        phis_ok = false;
                        break;
                    }
                }
                acc_phis.push((phi_id, upd_id));
            }
            if !phis_ok {
                continue;
            }
            let Some((i_phi, cnt_w, i_next)) = counter else {
                continue;
            };
            if acc_phis.is_empty() != match_cond.is_none() {
                continue;
            }
            let V::Inst(cond_id) = cond_v else {
                continue;
            };
            // The bound: the loop goes on while its round count is below 64 or more.
            let is_bound = |v: V| -> bool {
                let V::Inst(id) = v else { return false };
                let Op::Cmp(p, x, y) = self.insts[id as usize].op else {
                    return false;
                };
                let next_v = V::Inst(i_next);
                let at_least = |k: V, least: u64| self.int_k(k).is_some_and(|(w, k)| w == cnt_w && k >= least);
                match (cont_on_true, p, x == next_v, y == next_v) {
                    (true, pred::IULT, true, false) => at_least(y, 64),
                    (true, pred::IULE, true, false) => at_least(y, 63),
                    (true, pred::IUGT, false, true) => at_least(x, 64),
                    (true, pred::IUGE, false, true) => at_least(x, 63),
                    (false, pred::IUGE, true, false) => at_least(y, 64),
                    (false, pred::IUGT, true, false) => at_least(y, 63),
                    (false, pred::IULE, false, true) => at_least(x, 64),
                    (false, pred::IULT, false, true) => at_least(x, 63),
                    _ => false,
                }
            };
            let mut conjs = Vec::new();
            let mut branch_ok = false;
            match self.insts[cond_id as usize].op {
                Op::Bin(Bin::And, ca, cb) if cont_on_true => {
                    let no_match = if is_bound(cb) {
                        Some(ca)
                    } else if is_bound(ca) {
                        Some(cb)
                    } else {
                        None
                    };
                    if let (Some(no_match), Some(mc)) = (no_match, match_cond) {
                        self.flatten_bool_and(mc, &mut conjs, 0);
                        let mut neg_conjs = Vec::new();
                        if self.collect_negated_conjuncts(no_match, &mut neg_conjs, 0)
                            && conjs.len() == neg_conjs.len()
                            && conjs.iter().all(|c| neg_conjs.contains(c))
                            && neg_conjs.iter().all(|c| conjs.contains(c))
                        {
                            branch_ok = true;
                        }
                    }
                }
                Op::Bin(Bin::Or, ca, cb) if !cont_on_true => {
                    let pos_match = if is_bound(cb) {
                        Some(ca)
                    } else if is_bound(ca) {
                        Some(cb)
                    } else {
                        None
                    };
                    if let Some(pm) = pos_match {
                        self.flatten_bool_and(pm, &mut conjs, 0);
                        if let Some(mc) = match_cond {
                            let mut mc_conjs = Vec::new();
                            self.flatten_bool_and(mc, &mut mc_conjs, 0);
                            branch_ok = conjs.len() == mc_conjs.len()
                                && conjs.iter().all(|c| mc_conjs.contains(c))
                                && mc_conjs.iter().all(|c| conjs.contains(c));
                        } else {
                            branch_ok = !conjs.is_empty();
                        }
                    }
                }
                _ => {}
            }
            if !branch_ok {
                continue;
            }
            // Each term: the first lane's copy of a value equal to the lane's own.
            let conjuncts_ok = conjs.iter().all(|&c| {
                let V::Inst(cid) = c else { return false };
                let Op::Cmp(pred::EQ, lhs, rhs) = self.insts[cid as usize].op else {
                    return false;
                };
                let inv_lhs = !matches!(lhs, V::Inst(i) if in_hdr[i as usize]);
                let inv_rhs = !matches!(rhs, V::Inst(i) if in_hdr[i as usize]);
                (inv_rhs && self.strip_rlf_eq(&in_hdr, lhs, rhs, 0)) || (inv_lhs && self.strip_rlf_eq(&in_hdr, rhs, lhs, 0))
            });
            if !conjuncts_ok {
                continue;
            }
            if uses[i_phi as usize] != 1 || acc_phis.iter().any(|&(acc, _)| uses[acc as usize] != 1) {
                continue;
            }
            let mut is_upd = vec![false; self.insts.len()];
            let mut roots = Vec::new();
            for &(_, upd_id) in &acc_phis {
                is_upd[upd_id as usize] = true;
                let Op::Select(_, val_m, _) = self.insts[upd_id as usize].op else {
                    unreachable!("a select");
                };
                roots.push(val_m);
            }
            // Uses from outside the loop.
            let mut ext_uses = vec![0u32; self.insts.len()];
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                ext_uses[id as usize] = uses[id as usize];
            }
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v
                        && in_hdr[u as usize]
                    {
                        ext_uses[u as usize] -= 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), _, _)) = self.blocks[hdr].term
                && in_hdr[c as usize]
            {
                ext_uses[c as usize] -= 1;
            }
            if ext_uses[i_phi as usize] != 0
                || ext_uses[i_next as usize] != 0
                || acc_phis.iter().any(|&(acc, _)| ext_uses[acc as usize] != 0)
            {
                continue;
            }
            for &id in &self.blocks[hdr].body {
                if !is_upd[id as usize] && ext_uses[id as usize] > 0 {
                    roots.push(V::Inst(id));
                }
            }
            // The payload: made of nothing the loop's rounds made.
            let mut hoist_mark = vec![false; self.insts.len()];
            let mut stack = roots;
            let mut payload_ok = true;
            while let Some(v) = stack.pop() {
                let V::Inst(id) = v else { continue };
                if !in_hdr[id as usize] || hoist_mark[id as usize] {
                    continue;
                }
                if matches!(self.insts[id as usize].op, Op::Phi(..))
                    || is_upd[id as usize]
                    || matches!(self.class(&effects, id), Effect::Lanes | Effect::Writes)
                {
                    payload_ok = false;
                    break;
                }
                hoist_mark[id as usize] = true;
                for_each_operand(&self.insts[id as usize].op, |op| stack.push(op));
            }
            if !payload_ok {
                continue;
            }
            let hoisted: Vec<u32> = self.blocks[hdr].body.iter().copied().filter(|&id| hoist_mark[id as usize]).collect();
            self.blocks[pre].body.extend(hoisted);
            for &(_, upd_id) in &acc_phis {
                let Op::Select(_, val_m, _) = self.insts[upd_id as usize].op else {
                    unreachable!("a select");
                };
                repl[upd_id as usize] = Some(val_m);
            }
            self.blocks[pre].term = Some(Term::Br(exit_b));
            for &phi_id in &self.blocks[exit_b].phis {
                if let Op::Phi(inc) = &mut self.insts[phi_id as usize].op {
                    for (_, b) in inc.iter_mut() {
                        if *b == hdr {
                            *b = pre;
                        }
                    }
                }
            }
            self.blocks[hdr].phis.clear();
            self.blocks[hdr].body.clear();
            self.blocks[hdr].term = Some(Term::Ret);
            preds[hdr].clear();
            preds[exit_b].retain(|&p| p != hdr);
            preds[exit_b].push(pre);
            any = true;
        }
        if !any {
            return false;
        }
        for inst in &mut self.insts {
            map_operands(&mut inst.op, |v| resolve(&repl, v));
        }
        for blk in &mut self.blocks {
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
            }
        }
        true
    }

    /// What makes two instructions [`Self::hoist_heap_handles`] moves the same value.
    fn hoist_key(&self, inst: &Inst) -> Option<Key> {
        Some(match &inst.op {
            Op::Bin(op, a, b) => {
                let commutes =
                    matches!(op, Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor) && self.int_bits(inst.ty).is_some();
                let (a, b) = if commutes && b < a { (*b, *a) } else { (*a, *b) };
                Key::Bin(*op as u8, a, b)
            }
            Op::Cast(op, v) => Key::Cast(*op as u8, inst.ty, *v),
            Op::Cmp(p, a, b) => Key::Cmp(*p, *a, *b),
            Op::Select(c, t, f) => Key::Select(*c, *t, *f),
            Op::Call(f, args) => Key::Call(*f, args.clone()),
            _ => return None,
        })
    }

    /// [`super::super::HEAP_HOIST`]: a heap handle marked uniform (`createHandleFromHeap`
    /// with `nonUniform` 0), its annotation and the arithmetic of its index, made the same
    /// way in blocks beside each other, made once in the lowest block above them all, where
    /// what it reads is made already; [`super::super::REUSE`] then takes the copies. Only for
    /// an index every lane holds alike (the lanes of one branch can agree on an index the
    /// block above's do not), and no division moves (one by 0 where it did not run).
    pub(super) fn hoist_heap_handles(&mut self) -> bool {
        let effects = self.effects();
        let is_heap = |m: &Module, id: u32| -> bool {
            matches!(&m.insts[id as usize].op, Op::Call(f, args)
                if m.funcs[*f as usize].name == "dx.op.createHandleFromHeap"
                    && args.get(3).is_some_and(|&nu| m.int_k(nu) == Some((1, 0))))
        };
        let is_pure_handle_op = |m: &Module, id: u32| -> bool {
            if m.class(&effects, id) != Effect::Pure {
                return false;
            }
            match &m.insts[id as usize].op {
                Op::Bin(op, ..) => !matches!(op, Bin::UDiv | Bin::SDiv | Bin::URem),
                Op::Cmp(..) | Op::Select(..) | Op::Cast(..) => true,
                Op::Call(f, _) => {
                    let func = &m.funcs[*f as usize];
                    func.attr == Some(Attr::ReadNone) && (func.name != "dx.op.createHandleFromHeap" || is_heap(m, id))
                }
                _ => false,
            }
        };
        let uni = self.wave_uniform_set();
        let places = self.places();
        let mut needed = vec![false; self.insts.len()];
        let mut work = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            for &id in &blk.body {
                if is_heap(self, id)
                    && places.block_of(id) == b
                    && let Op::Call(_, args) = &self.insts[id as usize].op
                    && let Some(&index) = args.get(1)
                    && self.uniform_at(&uni, &places, index, b)
                    && !needed[id as usize]
                {
                    needed[id as usize] = true;
                    work.push(id);
                }
            }
        }
        if work.is_empty() {
            return false;
        }
        while let Some(id) = work.pop() {
            for_each_operand(&self.insts[id as usize].op, |v| {
                if let V::Inst(u) = v
                    && !needed[u as usize]
                    && is_pure_handle_op(self, u)
                {
                    needed[u as usize] = true;
                    work.push(u);
                }
            });
        }
        for blk in &self.blocks {
            for &id in &blk.body {
                if let Op::Call(f, args) = &self.insts[id as usize].op
                    && self.funcs[*f as usize].name == "dx.op.annotateHandle"
                    && let Some(&V::Inst(h)) = args.get(1)
                    && needed[h as usize]
                {
                    needed[id as usize] = true;
                }
            }
        }
        let mut any_changed = false;
        for _ in 0..8 {
            let tree = self.dominator_tree();
            if tree.order.len() < 3 {
                break;
            }
            let lca_of = |mut a: usize, mut b: usize| -> usize {
                while a != b {
                    if tree.depth[a] >= tree.depth[b] {
                        a = tree.idom[a];
                    } else {
                        b = tree.idom[b];
                    }
                }
                a
            };
            let mut def_block = vec![usize::MAX; self.insts.len()];
            for &b in &tree.order {
                for &id in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    def_block[id as usize] = b;
                }
            }
            let mut index_by_key: FxHashMap<Key, usize> = FxHashMap::default();
            let mut groups: Vec<Vec<(usize, u32)>> = Vec::new();
            for &b in &tree.order {
                if b == 0 {
                    continue;
                }
                for &id in &self.blocks[b].body {
                    if !needed[id as usize] {
                        continue;
                    }
                    let Some(key) = self.hoist_key(&self.insts[id as usize]) else {
                        continue;
                    };
                    if let Some(&gi) = index_by_key.get(&key) {
                        groups[gi].push((b, id));
                    } else {
                        index_by_key.insert(key, groups.len());
                        groups.push(vec![(b, id)]);
                    }
                }
            }
            let mut move_out = vec![false; self.insts.len()];
            let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
            let mut hoist_to: Vec<Vec<u32>> = vec![Vec::new(); self.blocks.len()];
            let mut round_changed = false;
            for occs in groups {
                if occs.len() < 2 {
                    continue;
                }
                let first_b = occs[0].0;
                if occs.iter().all(|&(b, _)| b == first_b) {
                    continue;
                }
                let lca = occs.iter().skip(1).fold(first_b, |acc, &(b, _)| lca_of(acc, b));
                if occs.iter().any(|&(b, _)| b == lca) {
                    continue;
                }
                let rep = occs[0].1;
                let mut ready = true;
                for_each_operand(&self.insts[rep as usize].op, |v| {
                    if let V::Inst(op) = v {
                        let db = def_block[op as usize];
                        if db == usize::MAX || !Self::dominates(&tree.idom, db, lca) {
                            ready = false;
                        }
                    }
                });
                if !ready {
                    continue;
                }
                move_out[rep as usize] = true;
                hoist_to[lca].push(rep);
                for &(_, other) in &occs[1..] {
                    repl[other as usize] = Some(V::Inst(rep));
                }
                round_changed = true;
            }
            if !round_changed {
                break;
            }
            any_changed = true;
            for &b in &tree.order {
                self.blocks[b].body.retain(|&id| !move_out[id as usize] && repl[id as usize].is_none());
                if !hoist_to[b].is_empty() {
                    let moved = std::mem::take(&mut hoist_to[b]);
                    self.blocks[b].body.extend(moved);
                }
            }
            self.rewrite_values(&repl);
        }
        any_changed
    }
}
