//! Loops with one way out, for AMD's compiler.
//!
//! The console's code leaves a loop from many places, with what it found in the same registers wherever that was. Here each way out brings its own
//! values to the join behind the loop. AMD's compiler (driver 32.0.21045, RDNA2) then keeps registers for every one of these values, for each way out
//! its own, through the whole loop: the program that puts the light together (`577248728544d74b`) leaves its loops in four places with seven values,
//! and had 93 vector registers where the console's code has 24. The more registers, the fewer lanes the card holds at once, and the less there is to
//! do while others wait for memory.
//!
//! So the ways out lead to one block together with the way back, which is the loop's end from then on, and what they bring is in the values the loop
//! goes round with: a lane that leaves needs no next round. Nothing else changes: each lane does the same, in the same order.
//!
//! It is no gain for every loop (looked at with AMD's offline compiler for Windows, on the compute programs with a loop left in three places or more):
//! some have more registers for it, hence the limits below, and most as many. So it is done where the caller names the program
//! (`emit::with_one_way_out`; `WAYS` of `darner-pack`), and for no other compiler: Mesa's was not looked at.
use std::collections::{BTreeMap, BTreeSet};

use super::{Module, Op, Term, V, for_each_operand, successors};

/// A loop left in fewer places stays: registers for two are no more than for one and the way to it.
const WAYS: usize = 3;
/// One that brings this many values out or more stays: the programs that have 28 of them have more registers with one way out.
const VALUES: usize = 24;

/// A way out of a loop: the branch of `from` to `to`, and the block before the join it leads to.
struct Edge {
    from: usize,
    to: usize,
    last: usize,
}

/// A loop whose ways out are led together.
struct Ways {
    head: usize,
    /// The block that goes back.
    back: usize,
    join: usize,
    edges: Vec<Edge>,
    /// The phis of `head` that are read, and those of `join`.
    round: Vec<u32>,
    values: Vec<u32>,
    /// By a phi of `head` the one of `join` whose value it takes along.
    with: BTreeMap<u32, u32>,
}

#[cfg(test)]
thread_local! {
    /// Loops that have one way out since this was nought.
    pub(in crate::emit) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Module {
    /// Gives loops with [`WAYS`] ways to one join a single one. Each has one latch before ([`Module::single_latches`]) and after. Returns how many.
    pub(in crate::emit) fn one_way_out(&mut self) -> usize {
        let mut changed = 0;
        // (Each round looks at the program anew: one that changed has other blocks.)
        while let Some(of) = self.find_ways() {
            self.lead_together(of);
            changed += 1;
        }
        #[cfg(test)]
        MADE.set(MADE.get() + changed);
        changed
    }

    /// The first loop that gains by it, the innermost first.
    fn find_ways(&self) -> Option<Ways> {
        let (rpo, preds, idom) = self.analyze();
        let live = self.live();
        let phis = |b: usize| self.blocks[b].phis.iter().copied().filter(|&p| live[p as usize]);
        Self::natural_loops(&rpo, &preds, &idom).into_iter().find_map(|(head, body)| {
            let mut out: BTreeMap<usize, Vec<Edge>> = BTreeMap::new();
            for &from in rpo.iter().filter(|b| body.contains(b)) {
                for &to in successors(self.blocks[from].term).iter().filter(|s| !body.contains(s)) {
                    // Through blocks that only lead on.
                    let (mut last, mut join) = (from, to);
                    while let (Some(Term::Br(next)), [_]) = (self.blocks[join].term, &preds[join][..])
                        && self.blocks[join].body.is_empty()
                        && self.blocks[join].phis.is_empty()
                    {
                        (last, join) = (join, next);
                    }
                    out.entry(join).or_default().push(Edge { from, to, last });
                }
            }
            let (join, edges) = out.into_iter().max_by_key(|(_, e)| e.len()).filter(|(_, e)| e.len() >= WAYS)?;
            if edges.iter().map(|e| e.last).collect::<BTreeSet<_>>().len() < edges.len() {
                return None; // both sides of one branch
            }
            let values: Vec<u32> = phis(join).collect();
            if values.is_empty() || values.len() >= VALUES {
                return None;
            }
            let back: Vec<usize> = preds[head].iter().copied().filter(|b| body.contains(b)).collect();
            let [back] = back[..] else { return None };
            let round: Vec<u32> = phis(head).collect();
            // Each value that comes out has one of those the loop goes round with to itself: some way out brings what goes round.
            let mut with: BTreeMap<u32, u32> = BTreeMap::new();
            for &v in &values {
                let brought: Vec<V> = edges.iter().map(|e| self.brought(v, e.last)).collect::<Option<_>>()?;
                let goes = round.iter().copied().find(|&r| {
                    !with.contains_key(&r)
                        && self.insts[r as usize].ty == self.insts[v as usize].ty
                        && self.brought(r, back).is_some_and(|b| {
                            brought.iter().any(|&x| x == V::Inst(r) || x == b && matches!(x, V::Inst(_)))
                        })
                })?;
                with.insert(goes, v);
            }
            // What is made in the loop and read behind it by its own name would have to go through the loop's end too.
            let led: BTreeSet<usize> = edges.iter().map(|e| e.last).collect();
            let made: BTreeSet<u32> = body.iter().flat_map(|&b| self.blocks[b].phis.iter().chain(&self.blocks[b].body)).copied().collect();
            let own = |v: V| matches!(v, V::Inst(i) if made.contains(&i));
            let read = rpo.iter().filter(|b| !body.contains(b)).any(|&b| {
                let mut any = matches!(self.blocks[b].term, Some(Term::CondBr(c, ..)) if own(c));
                for i in phis(b).chain(self.blocks[b].body.iter().copied()) {
                    match &self.insts[i as usize].op {
                        Op::Phi(brought) if b == join => any |= brought.iter().any(|&(v, from)| own(v) && !led.contains(&from)),
                        op => for_each_operand(op, |v| any |= own(v)),
                    }
                }
                any
            });
            (!read).then_some(Ways { head, back, join, edges, round, with, values })
        })
    }

    /// What phi `of` has from block `from`.
    fn brought(&self, of: u32, from: usize) -> Option<V> {
        let Op::Phi(all) = &self.insts[of as usize].op else { return None };
        all.iter().find(|x| x.1 == from).map(|x| x.0)
    }

    fn lead_together(&mut self, Ways { head, back, join, edges, round, with, values }: Ways) {
        let end = self.new_block();
        // (A block of its own for each: a branch may lead out on one side and back on the other.)
        let ways: Vec<usize> = (0..=edges.len()).map(|_| self.new_block()).collect();
        ways.iter().for_each(|&w| self.terminate(w, Term::Br(end)));
        for r in round.iter().copied() {
            let next = self.brought(r, back).expect("a value for the way back");
            // A lane that leaves takes along what comes out, or what the round began with, which nobody reads then.
            let brought = edges.iter().map(|e| with.get(&r).map_or(V::Inst(r), |&v| self.brought(v, e.last).expect("a value for each way out")));
            let brought: Vec<(V, usize)> = std::iter::once(next).chain(brought).zip(ways.iter().copied()).collect();
            let goes = self.phi(end, self.insts[r as usize].ty);
            self.set_phi(goes, brought);
            self.come_from(r, &[back], goes, end);
            if let Some(&v) = with.get(&r) {
                let led: Vec<usize> = edges.iter().map(|e| e.last).collect();
                self.come_from(v, &led, goes, end);
            }
        }
        // (Those nothing reads are not written; they had a value for each block before.)
        self.blocks[head].phis.retain(|p| round.contains(p));
        self.blocks[join].phis.retain(|p| values.contains(p));
        let bool = self.int(1);
        let leaves = self.phi(end, bool);
        let (yes, no) = (self.bool(true), self.bool(false));
        self.set_phi(leaves, ways.iter().enumerate().map(|(n, &w)| (if n == 0 { no } else { yes }, w)).collect());
        self.terminate(end, Term::CondBr(leaves, join, head));
        self.turn(back, head, ways[0]);
        edges.iter().zip(&ways[1..]).for_each(|(e, &w)| self.turn(e.from, e.to, w));
    }

    /// Phi `of` has `value` from `end` in place of what the blocks `from` brought.
    fn come_from(&mut self, of: u32, from: &[usize], value: V, end: usize) {
        if let Op::Phi(all) = &mut self.insts[of as usize].op {
            all.retain(|x| !from.contains(&x.1));
            all.push((value, end));
        }
    }

    /// The branch of `block` to `before` leads to `now`.
    fn turn(&mut self, block: usize, before: usize, now: usize) {
        let to = |b: usize| if b == before { now } else { b };
        self.blocks[block].term = match self.blocks[block].term {
            Some(Term::Br(t)) => Some(Term::Br(to(t))),
            Some(Term::CondBr(c, t, f)) => Some(Term::CondBr(c, to(t), to(f))),
            other => other,
        };
    }

    /// Each loop's header and blocks, the smallest first. The control flow is reducible, as everywhere in the lowering.
    fn natural_loops(rpo: &[usize], preds: &[Vec<usize>], idom: &[usize]) -> Vec<(usize, BTreeSet<usize>)> {
        let mut place = vec![usize::MAX; preds.len()];
        rpo.iter().enumerate().for_each(|(i, &b)| place[b] = i);
        let dominates = |a: usize, mut b: usize| {
            while place[b] > place[a] {
                b = idom[b];
            }
            a == b
        };
        let mut found: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for &h in rpo {
            let mut work: Vec<usize> = preds[h].iter().copied().filter(|&b| dominates(h, b)).collect();
            if work.is_empty() {
                continue;
            }
            let body = found.entry(h).or_insert_with(|| BTreeSet::from([h]));
            while let Some(b) = work.pop() {
                if body.insert(b) {
                    work.extend(&preds[b]);
                }
            }
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by_key(|(h, body)| (body.len(), place[*h]));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::super::more::tests::{Kit, kit, run};
    use super::super::{Bin, pred};
    use super::*;

    /// A loop that goes round up to nine times and leaves at its end or in `ways - 1` places before, with a sum and a product (and `more` further
    /// values); behind it all are stored. Inputs: where it leaves.
    fn searches(ways: usize, more: usize, another: bool) -> Module {
        let Kit { mut m, b: entry, reads, writes, .. } = kit();
        let i32t = m.int(32);
        let zero = m.i32(0);
        let asked: Vec<V> = (0..ways).map(|w| {
            let at = m.i32(w as u32);
            m.call(entry, reads, vec![at, zero])
        }).collect();
        let (head, latch, join) = (m.new_block(), m.new_block(), m.new_block());
        let count = m.phi(head, i32t);
        let sums: Vec<V> = (0..2 + more).map(|_| m.phi(head, i32t)).collect();
        let (one, nine) = (m.i32(1), m.i32(9));
        let mut now = sums.clone();
        let mut out: Vec<(Vec<V>, usize)> = Vec::new();
        let mut cur = head;
        for (w, &at) in asked.iter().enumerate().take(ways - 1) {
            now = now.iter().enumerate().map(|(n, &v)| {
                let by = m.i32((3 + w * 7 + n) as u32);
                let v = m.bin(cur, Bin::Mul, v, by);
                m.bin(cur, Bin::Add, v, count)
            }).collect();
            let found = m.cmp(cur, pred::EQ, count, at);
            let next = m.new_block();
            // (Some by a block of its own, as the lowering makes them.)
            let to = if w % 2 == 0 {
                let way = m.new_block();
                m.terminate(way, Term::Br(join));
                way
            } else {
                join
            };
            m.terminate(cur, Term::CondBr(found, to, next));
            out.push((now.clone(), if to == join { cur } else { to }));
            cur = next;
        }
        let last = m.bin(cur, Bin::Add, count, one);
        let ends = m.cmp(cur, pred::IUGE, last, nine);
        m.terminate(cur, Term::CondBr(ends, join, latch));
        m.terminate(latch, Term::Br(head));
        out.push((now.clone(), cur));
        m.terminate(entry, Term::Br(head));
        m.set_phi(count, vec![(zero, entry), (last, latch)]);
        for (n, &s) in sums.iter().enumerate() {
            let begins = m.i32(n as u32 + 5);
            m.set_phi(s, vec![(begins, entry), (now[n], latch)]);
        }
        for n in 0..sums.len() {
            let v = m.phi(join, i32t);
            m.set_phi(v, out.iter().map(|(of, b)| (of[n], *b)).collect());
            let at = m.i32(n as u32);
            m.call(join, writes, vec![at, v]);
        }
        if another {
            // read behind the loop by its own name
            m.call(join, writes, vec![nine, count]);
        }
        m.terminate(join, Term::Ret);
        m
    }

    /// The ways out of all loops, by the block they lead to.
    fn ways(m: &Module) -> Vec<usize> {
        let (rpo, preds, idom) = m.analyze();
        let mut all: Vec<usize> = Module::natural_loops(&rpo, &preds, &idom)
            .iter()
            .map(|(_, body)| body.iter().map(|&b| successors(m.blocks[b].term).iter().filter(|s| !body.contains(s)).count()).sum())
            .collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn a_loop_left_in_four_places_is_left_in_one_and_stores_the_same() {
        for of in 3..=5 {
            let (mut m, before) = (searches(of, 3, false), searches(of, 3, false));
            assert_eq!(ways(&m), [of]);
            assert_eq!(m.one_way_out(), 1);
            assert_eq!(ways(&m), [1]);
            // at each place, in the first round, a later one and none
            for at in [0u32, 1, 4, 8, 20] {
                for place in 0..of {
                    let mut asked = vec![30; 7];
                    asked[place] = at;
                    let stored = run(&before, &asked);
                    assert_eq!(run(&m, &asked), stored, "{of} ways, way {place} in round {at}");
                    assert!(stored.len() >= 5);
                }
            }
            m.single_latches();
            assert_eq!(m.one_way_out(), 0);
            assert!(m.write().starts_with(b"BC\xC0\xDE"));
        }
    }

    #[test]
    fn what_comes_out_is_in_what_goes_round() {
        let mut m = searches(4, 3, false);
        m.one_way_out();
        let (rpo, preds, idom) = m.analyze();
        let (head, body) = Module::natural_loops(&rpo, &preds, &idom).pop().expect("the loop");
        let latch: Vec<usize> = preds[head].iter().copied().filter(|b| body.contains(b)).collect();
        // the five values, the count and where to: no more goes through the loop's end
        assert_eq!(latch.iter().map(|&b| m.blocks[b].phis.len()).collect::<Vec<_>>(), [7]);
    }

    #[test]
    fn loops_that_gain_nothing_stay() {
        for (of, more, another) in [(2, 3, false), (4, VALUES, false), (4, 3, true)] {
            let mut m = searches(of, more, another);
            assert_eq!(m.one_way_out(), 0, "{of} ways, {more} more values, {another}");
            assert_eq!(ways(&m), [of]);
        }
    }
}
