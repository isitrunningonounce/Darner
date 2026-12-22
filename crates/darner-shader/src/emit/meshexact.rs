//! `DARNER_MESH_EXACT`: mesh programs tell the host their own vertex and primitive counts
//! instead of the declared maxima. Ported from Vodka 0.8.1 by skuza
//! (`git.gtahub.st/skuza/vodka`, GPL-3.0-or-later: `emit/meshexact.rs`, `emit/meshcounts.rs`),
//! which has it from GIMZZY v3.0.0; the proof that a whole group holds the same counts
//! ([`Group`]) is our own.
//!
//! The console program sends its counts from thread 0 in one allocation request (`s_sendmsg`
//! 9, `m0 = vertices | primitives << 12`), inside a branch only thread 0 takes. DXIL wants one
//! `setMeshOutputCounts` that dominates every output write, with the same values in every
//! thread of the group. The two count values are made before that branch, on the way every
//! lane goes ([`plan`]): the call goes at the exit of the block that ends in it.
//!
//! That block is run by every lane, but a scalar register there is one value per console wave,
//! and a group of 128 threads is two or four of those (and as many host waves as the card
//! likes). Thread 0's counts are the group's, so the counts are taken only where every thread
//! of the group computes the same two numbers for itself. That holds by induction over what
//! they are made of: constants, user data and the group's number are one value for the whole
//! group; scalar and vector arithmetic, loads from memory the program does not write, and
//! first-lane reads give equal results of equal operands; a join gives equal values if every
//! branch on the way to it goes by such values, as then all threads arrive by one edge. What
//! can differ between threads or waves (the lane's number, the wave's index, a lane mask read
//! as a number, EXEC, group-shared memory, cross-lane operations) is none of these, and
//! a program whose counts lead back to one keeps the maxima.

use std::collections::{HashMap, HashSet};

use crate::gfx10::{Fields, Operand};
use crate::io::{Input, Io};
use crate::ir::{EXEC, Exit, Inst, M0, Program, Reg, Value};
use crate::structure::{Atom, Bool, LaneExit, Structured};

/// Where the counts are and where the call goes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Plan {
    /// The IR block at whose exit the call goes: the request block's immediate dominator.
    pub block: usize,
    pub vertices: Value,
    pub primitives: Value,
}

#[cfg(test)]
thread_local! {
    /// What became of the last mesh program lowered on this thread with the switch on:
    /// `exact`, or why it keeps the maxima.
    pub(super) static OUTCOME: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

const SHAPE: &str = "m0 shape";

/// The count plan of mesh program `p`, or why there is none. `alloc_req`: the message id of
/// the allocation request.
pub(super) fn plan(p: &Program, st: &Structured, io: &Io, alloc_req: u16) -> Result<Plan, &'static str> {
    let requests: Vec<(usize, usize)> = p
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(b, blk)| blk.insts.iter().enumerate().map(move |(i, inst)| (b, i, inst)))
        .filter(|(_, _, inst)| {
            inst.name() == "s_sendmsg" && matches!(inst.fields, Fields::Sopp { imm } if imm & 0xF == alloc_req)
        })
        .map(|(b, i, _)| (b, i))
        .collect();
    let &[(a, ri)] = &requests[..] else {
        return Err("requests");
    };
    let mut def: HashMap<Value, (usize, usize)> = HashMap::new();
    for (b, blk) in p.blocks.iter().enumerate() {
        for (i, inst) in blk.insts.iter().enumerate() {
            for &(_, w) in &inst.writes {
                def.insert(w, (b, i));
            }
        }
    }
    let inst_at = |(b, i): (usize, usize)| &p.blocks[b].insts[i];
    let scalar_src = |inst: &Inst, k: usize| -> Option<Value> {
        let Fields::Sop { src, .. } = &inst.fields else { return None };
        match src.get(k)? {
            &Operand::Scalar { code, dwords: 1 } => inst.read(Reg::S(code)),
            _ => None,
        }
    };
    // a value through its plain copies
    let moves = |mut v: Value| -> Value {
        while let Some(inst) = def.get(&v).map(|&s| inst_at(s))
            && inst.name() == "s_mov_b32"
            && let Some(w) = scalar_src(inst, 0)
        {
            v = w;
        }
        v
    };
    let m0 = inst_at((a, ri)).read(Reg::S(M0)).ok_or(SHAPE)?;
    let or = def.get(&moves(m0)).map(|&s| inst_at(s)).ok_or(SHAPE)?;
    if or.name() != "s_or_b32" {
        return Err(SHAPE);
    }
    let sides = [scalar_src(or, 0).ok_or(SHAPE)?, scalar_src(or, 1).ok_or(SHAPE)?].map(moves);
    let shifted = |v: Value| -> Option<Value> {
        let inst = def.get(&v).map(|&s| inst_at(s))?;
        let Fields::Sop { src, .. } = &inst.fields else { return None };
        let by_12 = matches!(src.get(1), Some(Operand::Const(140) | Operand::Literal(12)));
        (inst.name() == "s_lshl_b32" && by_12).then(|| scalar_src(inst, 0)).flatten().map(moves)
    };
    let (vertices, primitives) = match (shifted(sides[0]), shifted(sides[1])) {
        (None, Some(n)) => (sides[0], n),
        (Some(n), None) => (sides[1], n),
        _ => return Err(SHAPE),
    };
    // both made outside the request block (not by its instructions, not by its joins)
    for v in [vertices, primitives] {
        if def.get(&v).is_some_and(|d| d.0 == a) || p.blocks[a].phis.iter().any(|phi| phi.value == v) {
            return Err(SHAPE);
        }
    }
    let order = crate::ir::reverse_postorder(&p.blocks);
    let mut index = vec![usize::MAX; p.blocks.len()];
    for (n, &b) in order.iter().enumerate() {
        index[b] = n;
    }
    let idom = crate::ir::idoms(&p.blocks, &order, &index);
    let d = idom[a];
    if d == usize::MAX || d == a {
        return Err("request in the entry");
    }
    // The blocks a lane can run before it gets to D. No lane may export or end there, nor go
    // round a loop (one that hits the host's limit ends its lane): then every lane runs D,
    // before any export, and D once if it is in no loop itself.
    let before = reached(p, &[0], d);
    if io.exports.iter().any(|e| e.site.0 == d || before[e.site.0]) {
        return Err("export not behind");
    }
    let ends = |b: usize| matches!(p.blocks[b].exit, Exit::End | Exit::Indirect);
    if (0..p.blocks.len()).any(|b| before[b] && ends(b)) {
        return Err("not every lane");
    }
    let back = |b: usize| p.blocks[b].exit.successors().into_iter().any(|s| index[s] <= index[b]);
    if (0..p.blocks.len()).any(|b| before[b] && back(b)) {
        return Err("behind a loop");
    }
    let next: Vec<usize> = p.blocks[d].exit.successors().into_iter().collect();
    let again = reached(p, &next, d);
    if next.contains(&d) || (0..p.blocks.len()).any(|b| again[b] && p.blocks[b].exit.successors().into_iter().any(|s| s == d)) {
        return Err("in a loop");
    }
    // A branch a stripped form left out: its region's loads are skipped by host wave.
    if !crate::ir::left(p).is_empty() {
        return Err("a stripped form");
    }
    let mut group = Group {
        p,
        st,
        io,
        def: &def,
        joins: p
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(b, blk)| blk.phis.iter().enumerate().map(move |(i, phi)| (phi.value, (b, i))))
            .collect(),
        index: &index,
        idom: &idom,
        writes: p.blocks.iter().flat_map(|b| &b.insts).any(|i| {
            !matches!(i.fields, Fields::Ds { .. }) && (i.name().contains("store") || i.name().contains("atomic"))
        }),
        known: HashMap::new(),
    };
    if !group.number(vertices, DEPTH) || !group.number(primitives, DEPTH) {
        return Err("counts not the group's");
    }
    Ok(Plan { block: d, vertices, primitives })
}

/// The blocks reached from `from` without entering `avoid`.
fn reached(p: &Program, from: &[usize], avoid: usize) -> Vec<bool> {
    let mut seen = vec![false; p.blocks.len()];
    let mut work = from.to_vec();
    while let Some(b) = work.pop() {
        if b != avoid && !std::mem::replace(&mut seen[b], true) {
            work.extend(p.blocks[b].exit.successors());
        }
    }
    seen
}

/// Values followed one behind the other before the answer is "not known".
const DEPTH: usize = 256;

/// Which values every thread of the group holds alike, however the host divides it into waves
/// (the module says why). Asked only of values made before the plan's block, where no loop is.
/// Each lane runs the structured program for itself, so "alike" is said of the lanes that run
/// the instruction, and a join asks how they came to it.
struct Group<'a> {
    p: &'a Program,
    st: &'a Structured,
    io: &'a Io,
    /// Block and instruction writing each value, block and phi joining it.
    def: &'a HashMap<Value, (usize, usize)>,
    joins: HashMap<Value, (usize, usize)>,
    /// Reverse-postorder index per block, and its immediate dominator.
    index: &'a [usize],
    idom: &'a [usize],
    /// The program writes memory: what it loads may change between two threads' loads.
    writes: bool,
    known: HashMap<Value, bool>,
}

impl<'a> Group<'a> {
    fn is_mask(&self, v: Value) -> bool {
        self.st.masks.contains_key(&v) || self.st.highs.contains_key(&v)
    }

    /// Whether `v` is one number in the whole group.
    fn number(&mut self, v: Value, depth: usize) -> bool {
        if let Some(&k) = self.known.get(&v) {
            return k;
        }
        let alike = depth > 0 && !self.is_mask(v) && self.made_alike(v, depth - 1);
        self.known.insert(v, alike);
        alike
    }

    fn made_alike(&mut self, v: Value, depth: usize) -> bool {
        let p = self.p;
        if let Some(&(b, i)) = self.joins.get(&v) {
            let index = self.index;
            return self.arrive_together(b, depth)
                && p.blocks[b]
                    .preds
                    .iter()
                    .zip(&p.blocks[b].phis[i].args)
                    .all(|(&q, &arg)| index[q] == usize::MAX || self.number(arg, depth));
        }
        let Some(&(b, i)) = self.def.get(&v) else {
            // User data and the group's number (the lowering gives it to every lane), not the
            // wave's index.
            let input = self.io.inputs.iter().find(|i| i.0 == v).map(|i| i.1);
            return match p.inputs.iter().find(|i| i.1 == v) {
                Some(&(Reg::S(c), _)) => input.is_none() && c != EXEC && c != EXEC + 1,
                Some(&(Reg::V(_), _)) => input == Some(Input::MeshGroup),
                _ => false,
            };
        };
        let inst = &p.blocks[b].insts[i];
        let name = inst.name();
        // a VGPR written in some of the lanes that get here is alike in none
        let whole = self.st.guards[b][i].is_none();
        let to_vgpr = inst.writes.iter().any(|&(r, w)| w == v && matches!(r, Reg::V(_)));
        match &inst.fields {
            Fields::Sop { src, .. } => {
                let masky = inst.writes.iter().any(|&(r, w)| exec(r) || self.is_mask(w));
                !masky
                    && !name.starts_with("s_getreg")
                    && src.iter().all(ordinary)
                    && inst.reads.iter().all(|&(r, x)| !exec(r) && self.number(x, depth))
            }
            Fields::Smem { .. } => {
                name.contains("_load_") && !self.writes && inst.reads.iter().all(|&(_, x)| self.number(x, depth))
            }
            // the first of lanes that all hold the same
            Fields::Valu(f) if name == "v_readfirstlane_b32" => match f.src.first() {
                Some(&Operand::Vector { reg, .. }) if f.dpp.is_none() && f.sdwa.is_none() => {
                    inst.read(Reg::V(reg)).is_some_and(|x| self.number(x, depth))
                }
                _ => false,
            },
            Fields::Valu(_) => {
                to_vgpr && whole && !super::made::partial(name) && self.operands_alike(inst, depth)
            }
            Fields::Buffer { lds, tfe, .. } => {
                (name.starts_with("buffer_load_") || name.starts_with("tbuffer_load_"))
                    && !(*lds || *tfe || self.writes || name.contains("d16"))
                    && whole
                    && self.operands_alike(inst, depth)
            }
            Fields::Flat { lds, .. } => {
                name.starts_with("global_load_")
                    && !(*lds || self.writes || name.contains("d16"))
                    && whole
                    && self.operands_alike(inst, depth)
            }
            _ => false,
        }
    }

    /// Whether a vector instruction that works lane by lane reads the same in every thread:
    /// numbers alike and, of a lane mask it selects or carries by, the lane's bit.
    fn operands_alike(&mut self, inst: &Inst, depth: usize) -> bool {
        let name = inst.name();
        if let Fields::Valu(v) = &inst.fields
            && (v.dpp.is_some()
                || v.sdwa.is_some()
                || !v.src.iter().all(ordinary)
                || name.starts_with("v_mbcnt")
                || name.starts_with("v_cmpx")
                || name.starts_with("v_div_fmas")
                || name.contains("lane")
                || name.contains("rel"))
        {
            return false;
        }
        // (a mask is the third operand of a select or a carry; anywhere else it is a number)
        let masks_as_numbers = matches!(&inst.fields, Fields::Valu(v) if v.src.iter().take(2).any(|o| {
            matches!(*o, Operand::Scalar { code, .. } if inst.read(Reg::S(code)).is_some_and(|x| self.is_mask(x)))
        }));
        if masks_as_numbers || super::lower::reads_mask_as_data(self.st, inst) {
            return false;
        }
        // (not EXEC, which masks it: `made_alike` asks for its guard; nor the old value of a
        // VGPR it only writes, which lanes outside EXEC keep)
        let regs = super::made::operands(self.p, inst);
        inst.reads.iter().filter(|r| regs.contains(&r.0) && !exec(r.0)).all(|&(_, x)| {
            if self.is_mask(x) {
                let low = self.st.highs.get(&x).copied().unwrap_or(x);
                let mask = self.st.masks.get(&low).copied();
                mask.is_some_and(|m| self.condition(m, depth))
            } else {
                self.number(x, depth)
            }
        })
    }

    /// Whether `b` holds in every thread of the group or in none.
    fn condition(&mut self, b: Bool, depth: usize) -> bool {
        self.st.bools.support(b).into_iter().all(|atom| match atom {
            Atom::Uniform(v) => self.number(v, depth),
            // a compare or carry, before EXEC
            Atom::Lane(v) => {
                let p = self.p;
                depth > 0
                    && self.def.get(&v).is_some_and(|&(b, i)| {
                        let inst = &p.blocks[b].insts[i];
                        matches!(inst.fields, Fields::Valu(_)) && self.operands_alike(inst, depth - 1)
                    })
            }
            _ => false,
        })
    }

    /// Whether all threads in block `b` came to it by one edge: every branch between it and its
    /// immediate dominator goes one way for the whole group. (No loop is there, so those are
    /// the blocks it is reached from up to the dominator.)
    fn arrive_together(&mut self, b: usize, depth: usize) -> bool {
        let p = self.p;
        let top = self.idom[b];
        if top == usize::MAX || top == b {
            return false;
        }
        let (mut seen, mut work) = (HashSet::new(), p.blocks[b].preds.clone());
        while let Some(q) = work.pop() {
            if self.index[q] == usize::MAX || !seen.insert(q) {
                continue;
            }
            let together = match self.st.exits[q] {
                LaneExit::Jump(_) => true,
                LaneExit::Branch { when, .. } => self.condition(when, depth),
                LaneExit::End | LaneExit::Indirect => false,
            };
            if !together {
                return false;
            }
            if q != top {
                work.extend(&p.blocks[q].preds);
            }
        }
        true
    }
}

fn exec(r: Reg) -> bool {
    matches!(r, Reg::S(c) if c == EXEC || c == EXEC + 1)
}

/// Whether an operand is a register but EXEC, a literal, an inline number or SCC: not one of the
/// other special sources (apertures, `vccz`, `execz`, `lds_direct`).
fn ordinary(op: &Operand) -> bool {
    match *op {
        Operand::Scalar { code, dwords } => u16::from(code) + u16::from(dwords) <= u16::from(EXEC) || code > EXEC + 1,
        Operand::Const(c) => matches!(c, 128..=208 | 240..=248 | 253),
        _ => true,
    }
}
