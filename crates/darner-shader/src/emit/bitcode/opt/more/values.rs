//! [`super::super::VALUES`]: integers that can only have a few values.
//!
//! The lowering makes an indexed register write (`v_movreld_b32`) a comparison and a select
//! for every register from the base up to the program's last, because M0 could name any of
//! them. Where the index is a counter (0, one more after each write, the loop left at 12)
//! it names twelve, and in a loop written out six times each write names two.
//!
//! The pass finds, for every integer of 32 bits or fewer, the values it can have: at most
//! [`MANY`], else any. It starts from "none seen, nothing runs but the first block" and adds
//! what the instructions make of the values seen, and the blocks a branch can lead to, until
//! nothing is added (Wegman and Zadeck's conditional constants, with sets for the constants).
//! What is then in no set cannot happen. Starting from "any" would prove nothing here: the
//! counter can be one of the registers the write could name, so its values and the write's
//! rest on each other.
//!
//! A counter's set is held together by the loop's own test. A join takes from an edge only
//! the values with which the branch at the edge's start can go that way
//! ([`Walk::when`]): `i + 1` where the loop goes on only while it is not 12 is never 12 at the
//! loop's head. A test the lanes make together says something of each of them: where
//! `waveAllTrue(c)` holds, every lane that took part has `c`. A pixel program's helper lanes
//! take no part, so there nothing is concluded from it (`Module::no_helper_lanes`).
//!
//! A counter with no such test, or whose test is made of something read, has any value, and
//! the writes it indexes stay whole. Such a counter is given up early, to save the walk its
//! climb through [`MANY`] values: at a loop's head, once it has grown [`GROWN`] times and no
//! test on its edges is about to stop it ([`Walk::stops`]). "Any" is always a right answer,
//! so what is guessed there can lose a fold, never make a wrong one.

use super::super::super::{Bin, Cast, Module, Op, Term, V, pred};
use super::super::{Ballot, int_bin, int_cmp, mask, signed};

/// The most values followed.
const MANY: usize = 16;

/// How often a join at a loop's head may grow before it is asked what will stop it.
const GROWN: u8 = 4;

/// How deep [`Walk::when`] looks into a branch's condition.
const DEPTH: u32 = 8;

/// The values an integer can have: `n` of them, sorted, the rest of `v` 0; or any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Values {
    n: u8,
    v: [u32; MANY],
}

impl Values {
    const NONE: Self = Self { n: 0, v: [0; MANY] };
    const ANY: Self = Self { n: u8::MAX, v: [0; MANY] };

    fn one(x: u32) -> Self {
        let mut s = Self::NONE;
        s.add(x);
        s
    }

    /// Both values of an i1.
    fn either() -> Self {
        let mut s = Self::one(0);
        s.add(1);
        s
    }

    fn any(&self) -> bool {
        self.n == u8::MAX
    }

    /// The values, none for "any" (which callers ask about first).
    fn list(&self) -> &[u32] {
        if self.any() { &[] } else { &self.v[..usize::from(self.n)] }
    }

    fn only(&self) -> Option<u32> {
        match self.list() {
            &[x] => Some(x),
            _ => None,
        }
    }

    fn has(&self, x: u32) -> bool {
        self.any() || self.list().contains(&x)
    }

    fn add(&mut self, x: u32) {
        if self.any() {
            return;
        }
        let n = usize::from(self.n);
        let Err(at) = self.v[..n].binary_search(&x) else { return };
        if n == MANY {
            *self = Self::ANY;
            return;
        }
        self.v.copy_within(at..n, at + 1);
        self.v[at] = x;
        self.n += 1;
    }

    fn join(&mut self, other: &Self) {
        if other.any() {
            *self = Self::ANY;
        }
        for &x in other.list() {
            self.add(x);
        }
    }

    /// An i1's: "any" is both.
    fn bit(self) -> Self {
        if self.any() { Self::either() } else { self }
    }

    /// `f` of every value here with every value of `other`: any where `f` has no result for
    /// one pair, none where one of the two has none yet.
    fn with(&self, other: &Self, f: impl Fn(u32, u32) -> Option<u32>) -> Self {
        if self.n == 0 || other.n == 0 {
            return Self::NONE;
        }
        if self.any() || other.any() {
            return Self::ANY;
        }
        let mut r = Self::NONE;
        for &x in self.list() {
            for &y in other.list() {
                match f(x, y) {
                    Some(z) => r.add(z),
                    None => return Self::ANY,
                }
            }
        }
        r
    }
}

/// The walk: per instruction the values seen so far.
struct Walk<'a> {
    m: &'a Module,
    seen: Vec<Values>,
}

impl Walk<'_> {
    /// The width of the integer `v`, if it is one that is followed.
    fn bits(&self, v: V) -> Option<u32> {
        self.m.int_bits(self.m.type_of(v)).filter(|&bits| bits <= 32)
    }

    fn of(&self, v: V) -> Values {
        match v {
            V::Inst(i) => self.seen[i as usize],
            _ => match self.bits(v).and_then(|_| self.m.int_k(v)) {
                Some((_, k)) => Values::one(k as u32),
                None => Values::ANY,
            },
        }
    }

    fn bin(op: Bin, bits: u32, a: &Values, b: &Values) -> Values {
        a.with(b, |x, y| int_bin(op, bits, u64::from(x), u64::from(y)).map(|r| r as u32))
    }

    /// The outcomes of the comparison `p` of numbers of `bits` bits.
    fn cmp(p: u8, bits: Option<u32>, a: &Values, b: &Values) -> Values {
        match bits {
            Some(bits) if (pred::EQ..=pred::SLE).contains(&p) => {
                a.with(b, |x, y| Some(u32::from(int_cmp(p, bits, u64::from(x), u64::from(y))))).bit()
            }
            _ => Values::either(),
        }
    }

    /// What instruction `i`, not a join, makes of the values seen.
    fn made(&self, i: u32) -> Values {
        let inst = &self.m.insts[i as usize];
        let Some(bits) = self.bits(V::Inst(i)) else { return Values::ANY };
        let r = match inst.op {
            Op::Bin(op, a, b) if bits == 1 => Self::bin(op, 1, &self.of(a).bit(), &self.of(b).bit()),
            Op::Bin(op, a, b) => Self::bin(op, bits, &self.of(a), &self.of(b)),
            Op::Cmp(p, a, b) => Self::cmp(p, self.bits(a), &self.of(a), &self.of(b)),
            Op::Select(c, t, f) => {
                let c = self.of(c).bit();
                let mut r = Values::NONE;
                if c.has(1) {
                    r.join(&self.of(t));
                }
                if c.has(0) {
                    r.join(&self.of(f));
                }
                r
            }
            Op::Cast(op @ (Cast::ZExt | Cast::SExt | Cast::Trunc), x) => match self.bits(x) {
                Some(from) if !self.of(x).any() => {
                    let mut r = Values::NONE;
                    for &x in self.of(x).list() {
                        let x = u64::from(x);
                        let x = if op == Cast::SExt { signed(from, x) as u64 } else { x };
                        r.add((x & mask(bits)) as u32);
                    }
                    r
                }
                _ => Values::ANY,
            },
            Op::Call(..) => self.asked(i),
            _ => Values::ANY,
        };
        if bits == 1 { r.bit() } else { r }
    }

    /// What a wave operation gives: the ballots, and the first lane's copy of a value, which
    /// is a value some lane has.
    fn asked(&self, i: u32) -> Values {
        if let Some((kind, x)) = self.m.ballot(i) {
            let x = self.of(x).bit();
            // (none taking part, "some lane" is false and "every lane" true)
            let idle = u32::from(kind == Ballot::All);
            return match x.only() {
                Some(k) if k == idle || self.m.no_helper_lanes => x,
                None if x.n == 0 => x,
                _ => Values::either(),
            };
        }
        match self.m.wave_rlf_arg(V::Inst(i)) {
            Some(x) if self.m.no_helper_lanes => self.of(x),
            _ => Values::ANY,
        }
    }

    /// What the i1 `c` can be in a lane where `v` is `x`.
    ///
    /// Asked at the end of a block for the condition of its branch and a value read on one
    /// of its edges. Both are then of one round: `v` is made before `c` is, on every way, and
    /// `c` before the branch, so `v` is not made again between them. Joins are not looked
    /// into; their values, like those of everything else met, are all they ever have.
    fn when(&self, c: V, v: V, x: u32, depth: u32) -> Values {
        if c == v {
            return Values::one(x);
        }
        let all = self.of(c).bit();
        let (V::Inst(i), Some(depth)) = (c, depth.checked_sub(1)) else { return all };
        match self.m.insts[i as usize].op {
            Op::Bin(op, a, b) => Self::bin(op, 1, &self.when(a, v, x, depth), &self.when(b, v, x, depth)),
            Op::Cmp(p, a, b) => {
                let side = |o: V| if o == v { Values::one(x) } else { self.of(o) };
                Self::cmp(p, self.bits(a), &side(a), &side(b))
            }
            Op::Call(..) if self.m.no_helper_lanes => {
                let Some((kind, asked)) = self.m.ballot(i) else { return all };
                // This lane's own answer settles one outcome, some lane's the other.
                let (mine, some) = (self.when(asked, v, x, depth), self.of(asked).bit());
                let (settled, other) = match kind {
                    Ballot::Any => (0, 1),
                    Ballot::All => (1, 0),
                };
                let mut r = Values::NONE;
                if mine.has(settled) {
                    r.add(settled);
                }
                if some.has(other) {
                    r.add(other);
                }
                r
            }
            _ => all,
        }
    }

    /// Adds to `out` the values compared in the condition `c`, each with what it is compared
    /// with.
    fn compared(&self, c: V, out: &mut Vec<(V, V)>, depth: u32) {
        let (V::Inst(i), Some(depth)) = (c, depth.checked_sub(1)) else { return };
        match self.m.insts[i as usize].op {
            Op::Bin(_, a, b) => {
                self.compared(a, out, depth);
                self.compared(b, out, depth);
            }
            Op::Cmp(_, a, b) => out.extend([(a, b), (b, a)]),
            Op::Call(..) => {
                if let Some((_, x)) = self.m.ballot(i) {
                    self.compared(x, out, depth);
                }
            }
            _ => {}
        }
    }

    /// Whether join `i`, with the values `now` so far, may yet be stopped short of [`MANY`]:
    /// one of its edges compares what it brings with a number no further from those values
    /// than [`MANY`] of their steps.
    fn stops(&self, i: u32, now: &Values, tested: &[Vec<(V, V)>]) -> bool {
        let Op::Phi(incoming) = &self.m.insts[i as usize].op else { return false };
        let &[low, .., high] = now.list() else { return true };
        let far = u64::from(high - low) * MANY as u64 / (now.list().len() as u64 - 1);
        incoming.iter().any(|&(v, from)| {
            tested[from].iter().filter(|t| t.0 == v).any(|t| {
                let near = |&k: &u32| u64::from(k.abs_diff(low).min(k.abs_diff(high))) <= far;
                self.of(t.1).list().iter().any(near)
            })
        })
    }

    /// The values join `i` of block `b` takes from the edges that can be taken.
    fn joined(&self, i: u32, b: usize, runs: &[bool], tested: &[Vec<(V, V)>]) -> Values {
        let Op::Phi(incoming) = &self.m.insts[i as usize].op else { return Values::ANY };
        if self.bits(V::Inst(i)).is_none() {
            return Values::ANY;
        }
        let mut r = Values::NONE;
        for &(v, from) in incoming {
            if !runs[from] {
                continue;
            }
            let there = self.of(v);
            match self.m.blocks[from].term {
                Some(Term::CondBr(c, t, f)) if t != f => {
                    let side = u32::from(t == b);
                    if !self.of(c).bit().has(side) {
                        continue;
                    }
                    if there.any() || !tested[from].iter().any(|t| t.0 == v) {
                        r.join(&there);
                        continue;
                    }
                    for &x in there.list() {
                        if self.when(c, v, x, DEPTH).has(side) {
                            r.add(x);
                        }
                    }
                }
                _ => r.join(&there),
            }
        }
        r
    }
}

impl Module {
    /// [`super::super::VALUES`] (see the module's own words): an integer with one value is
    /// that constant, and a select whose condition has one is the side it takes. Only in a
    /// program with a loop that an integer enters as a constant. Says whether anything was
    /// replaced.
    pub(super) fn fold_few_values(&mut self) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        let counts = tree.order.iter().any(|&b| {
            let again = |p: usize| Self::dominates(&tree.idom, b, p);
            tree.preds[b].iter().any(|&p| again(p))
                && self.blocks[b].phis.iter().any(|&p| {
                    matches!(&self.insts[p as usize].op, Op::Phi(incoming)
                        if incoming.iter().any(|&(v, from)| tree.idom[from] != usize::MAX
                            && !again(from)
                            && self.int_k(v).is_some()))
                })
        });
        if !counts {
            return false;
        }

        let mut walk = Walk { m: &*self, seen: vec![Values::NONE; self.insts.len()] };
        let tested: Vec<Vec<(V, V)>> = self
            .blocks
            .iter()
            .map(|blk| {
                let mut out = Vec::new();
                if let Some(Term::CondBr(c, ..)) = blk.term {
                    walk.compared(c, &mut out, DEPTH);
                }
                out
            })
            .collect();
        let heads: Vec<bool> = (0..self.blocks.len())
            .map(|b| tree.preds[b].iter().any(|&p| Self::dominates(&tree.idom, b, p)))
            .collect();
        let mut grown = vec![0u8; self.insts.len()];
        let mut runs = vec![false; self.blocks.len()];
        runs[0] = true;
        // (ends: a set only grows, to MANY values and then to any)
        let mut again = true;
        while again {
            again = false;
            for &b in &tree.order {
                if !runs[b] {
                    continue;
                }
                let blk = &self.blocks[b];
                for (n, &i) in blk.phis.iter().chain(&blk.body).enumerate() {
                    let was = walk.seen[i as usize];
                    if was.any() {
                        continue;
                    }
                    let new = if n < blk.phis.len() { walk.joined(i, b, &runs, &tested) } else { walk.made(i) };
                    let mut now = was;
                    now.join(&new);
                    if now != was {
                        if n < blk.phis.len() && heads[b] && !now.any() {
                            grown[i as usize] += 1;
                            if grown[i as usize] >= GROWN && !walk.stops(i, &now, &tested) {
                                now = Values::ANY;
                            }
                        }
                        walk.seen[i as usize] = now;
                        again = true;
                    }
                }
                let to = match blk.term {
                    Some(Term::Br(t)) => [Some(t), None],
                    Some(Term::CondBr(c, t, f)) => {
                        let c = walk.of(c).bit();
                        [c.has(1).then_some(t), c.has(0).then_some(f)]
                    }
                    _ => [None, None],
                };
                for t in to.into_iter().flatten() {
                    again |= !runs[t];
                    runs[t] = true;
                }
            }
        }

        // What each has come to. (Nothing with an effect: only the operations above ever
        // have a set.)
        enum Is {
            Number(u32),
            Value(V),
        }
        let mut found: Vec<(u32, Is)> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            if !runs[b] {
                continue;
            }
            for &i in blk.phis.iter().chain(&blk.body) {
                if let Some(x) = walk.seen[i as usize].only() {
                    found.push((i, Is::Number(x)));
                } else if let Op::Select(c, t, f) = self.insts[i as usize].op
                    && let Some(side) = walk.of(c).only()
                {
                    found.push((i, Is::Value(if side != 0 { t } else { f })));
                }
            }
        }
        if found.is_empty() {
            return false;
        }
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        for (i, is) in found {
            repl[i as usize] = Some(match is {
                Is::Number(x) => {
                    let ty = self.insts[i as usize].ty;
                    let bits = self.int_bits(ty).expect("an integer");
                    self.k(ty, bits, u64::from(x))
                }
                Is::Value(v) => v,
            });
        }
        for blk in &mut self.blocks {
            blk.body.retain(|&i| repl[i as usize].is_none());
        }
        self.rewrite_values(&repl);
        true
    }
}
