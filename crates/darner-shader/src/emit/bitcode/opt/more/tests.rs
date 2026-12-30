//! The extra clean-up passes (`DARNER_OPT_MORE`): an interpreter over random programs for
//! every bit, each pass's own forms and the forms it must leave alone, DXIL that `dxil.dll`
//! takes with every pass on, and the default passes' output with them off.

use super::super::super::{Attr, Bin, Cast, Const, Module, Op, Term, V, pred};
use super::super::{
    ALL, BARRIERS, CFG, DEAD, DEFAULT, DIAMONDS, FENCES, FOLD, GUARDS, HEAP_HOIST, LINEAR, LOADS, MORE, NARROW, REUSE, SCAN,
    SELECT_TREES, VALUES, WATERFALL, WAVE_UNIFORM, WIDE, mask, signed,
};
use crate::emit::shader::Shader;

/// Every bit of [`MORE`], one by one.
const BITS: [u32; 13] = [
    WATERFALL, WIDE, SCAN, HEAP_HOIST, WAVE_UNIFORM, NARROW, CFG, DIAMONDS, LINEAR, SELECT_TREES, BARRIERS, VALUES, FENCES,
];

#[test]
fn the_bits_are_the_extra_passes_and_none_is_in_the_default() {
    assert_eq!(BITS.iter().fold(0, |a, b| a | b), MORE);
    assert_eq!(DEFAULT & MORE, 0);
    assert_eq!(DEFAULT, 0x7F);
    assert_eq!(ALL & MORE, MORE);
    assert_eq!(MORE & 0xFFF, 0);
    for (n, a) in BITS.iter().enumerate() {
        assert_eq!(a.count_ones(), 1);
        assert!(BITS[n + 1..].iter().all(|b| a & b == 0));
    }
}

/// `main` with one block and a function of each kind of effect.
pub(in super::super) struct Kit {
    pub m: Module,
    pub b: usize,
    pure: V,
    pub reads: V,
    pub writes: V,
}

pub(in super::super) fn kit() -> Kit {
    let mut m = Module::default();
    let i32t = m.int(32);
    let void = m.void();
    let fty = m.func_ty(i32t, vec![i32t, i32t]);
    m.ptr(fty);
    let pure = m.function("dx.op.binary.i32", fty, Some(Attr::ReadNone), false);
    let reads = m.function("dx.op.bufferLoad.i32", fty, Some(Attr::ReadOnly), false);
    let writes = m.function("dx.op.bufferStore.i32", fty, Some(Attr::NoUnwind), false);
    let main_ty = m.func_ty(void, vec![]);
    m.ptr(main_ty);
    m.function("main", main_ty, None, true);
    let b = m.new_block();
    Kit { m, b, pure, reads, writes }
}

/// The calls of `name` in block `b`.
fn calls(m: &Module, b: usize, name: &str) -> usize {
    m.blocks[b]
        .body
        .iter()
        .filter(|&&id| matches!(&m.insts[id as usize].op, Op::Call(f, _) if m.funcs[*f as usize].name == name))
        .count()
}

/// The calls of `name` in the blocks reached.
fn calls_reached(m: &Module, name: &str) -> usize {
    let reached = m.reached();
    (0..m.blocks.len()).filter(|&b| reached[b]).map(|b| calls(m, b, name)).sum()
}

// ---- an interpreter over random programs ----

/// Runs `m` on `inputs`: the stores it makes, in order (and how it ended). Reads a value
/// before its definition ran: a panic.
pub(in super::super) fn run(m: &Module, inputs: &[u32]) -> Vec<(String, Vec<u64>)> {
    let mut vals: Vec<Option<u64>> = vec![None; m.insts.len()];
    let mut memory = [0u64; 16];
    let mut trace = Vec::new();
    let eval = |vals: &[Option<u64>], v: V| -> u64 {
        match v {
            V::Inst(i) => vals[i as usize].expect("a value defined before its use"),
            V::Const(c) => match (&m.consts[c as usize].1, m.int_bits(m.consts[c as usize].0)) {
                (Const::Int(x), Some(bits)) => *x as u64 & mask(bits),
                (Const::Float(bits), _) => u64::from(*bits),
                _ => 0,
            },
            _ => panic!("a global or function as a value"),
        }
    };
    let (mut b, mut from) = (0usize, usize::MAX);
    for _ in 0..4000 {
        let blk = &m.blocks[b];
        // Joins take their values together, before any is assigned.
        let joined: Vec<(u32, u64)> = blk
            .phis
            .iter()
            .map(|&p| {
                let Op::Phi(incoming) = &m.insts[p as usize].op else { panic!("a join") };
                let v = incoming.iter().find(|x| x.1 == from).expect("a value for the edge taken");
                (p, eval(&vals, v.0))
            })
            .collect();
        for (p, x) in joined {
            vals[p as usize] = Some(x);
        }
        for &i in &blk.body {
            let inst = &m.insts[i as usize];
            let bits = m.int_bits(inst.ty);
            let float = |x: u64| f32::from_bits(x as u32);
            let r = match &inst.op {
                Op::Bin(op, x, y) => {
                    let (x, y) = (eval(&vals, *x), eval(&vals, *y));
                    match bits {
                        Some(bits) => {
                            let r = match op {
                                Bin::Add => x.wrapping_add(y),
                                Bin::Sub => x.wrapping_sub(y),
                                Bin::Mul => x.wrapping_mul(y),
                                Bin::And => x & y,
                                Bin::Or => x | y,
                                Bin::Xor => x ^ y,
                                Bin::Shl => x << y,
                                Bin::LShr => x >> y,
                                Bin::AShr => (signed(bits, x) >> y) as u64,
                                // (by 0: all ones, as D3D has it)
                                Bin::UDiv => x.checked_div(y).unwrap_or(u64::MAX),
                                Bin::URem => x.checked_rem(y).unwrap_or(u64::MAX),
                                Bin::SDiv => panic!("no division with sign here"),
                            };
                            r & mask(bits)
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            let r = match op {
                                Bin::Add => x + y,
                                Bin::Sub => x - y,
                                Bin::SDiv => x / y,
                                _ => x * y,
                            };
                            u64::from(r.to_bits())
                        }
                    }
                }
                Op::Cmp(p, x, y) => {
                    let wide = m.int_bits(m.type_of(*x));
                    let (x, y) = (eval(&vals, *x), eval(&vals, *y));
                    let holds = match wide {
                        Some(bits) => {
                            let (sx, sy) = (signed(bits, x), signed(bits, y));
                            match *p {
                                pred::EQ => x == y,
                                pred::NE => x != y,
                                pred::IUGT => x > y,
                                pred::IUGE => x >= y,
                                pred::IULT => x < y,
                                pred::IULE => x <= y,
                                pred::SGT => sx > sy,
                                pred::SGE => sx >= sy,
                                pred::SLT => sx < sy,
                                _ => sx <= sy,
                            }
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            if x.is_nan() || y.is_nan() {
                                p & 8 != 0
                            } else {
                                (p & 1 != 0 && x == y) || (p & 2 != 0 && x > y) || (p & 4 != 0 && x < y)
                            }
                        }
                    };
                    u64::from(holds)
                }
                Op::Select(c, t, f) => {
                    if eval(&vals, *c) != 0 {
                        eval(&vals, *t)
                    } else {
                        eval(&vals, *f)
                    }
                }
                Op::Cast(op, x) => {
                    let from_bits = m.int_bits(m.type_of(*x));
                    let x = eval(&vals, *x);
                    match (op, from_bits, bits) {
                        (Cast::Bitcast, _, _) | (Cast::ZExt, _, _) => x,
                        (Cast::SExt, Some(f), Some(t)) => signed(f, x) as u64 & mask(t),
                        (Cast::Trunc, _, Some(t)) => x & mask(t),
                        (Cast::UiToFp, _, None) => u64::from((x as u32 as f32).to_bits()),
                        (Cast::FpToUi, None, Some(32)) => u64::from(float(x) as u32),
                        _ => panic!("a cast the generator does not make"),
                    }
                }
                Op::Call(f, args) => {
                    let a: Vec<u64> = args.iter().map(|&v| eval(&vals, v)).collect();
                    let name = m.funcs[*f as usize].name.as_str();
                    match name {
                        "dx.op.loadInput.i32" => u64::from(inputs[(a[0] ^ a[1]) as usize % inputs.len()]),
                        // (with a code: what a pass made; without: the generator's own)
                        "dx.op.binary.i32" => match a[..] {
                            [37, x, y] => signed(32, x).max(signed(32, y)) as u64 & mask(32),
                            [38, x, y] => signed(32, x).min(signed(32, y)) as u64 & mask(32),
                            [39, x, y] => x.max(y),
                            [40, x, y] => x.min(y),
                            [x, y] => x.min(y),
                            _ => panic!("a binary call {a:?}"),
                        },
                        "dx.op.cbufferLoadLegacy.i32" => {
                            u64::from(inputs[a[0] as usize % inputs.len()].rotate_left(a[1] as u32 & 31))
                        }
                        "dx.op.bufferLoad.i32" => memory[(a[0] ^ a[1]) as usize % 16],
                        "dx.op.waveReadLaneFirst.i32" => a[0] ^ a[1],
                        // (a wave of one lane)
                        "dx.op.waveAnyTrue" | "dx.op.waveAllTrue" => a[1],
                        _ => {
                            memory[a[0] as usize % 16] = a[1];
                            trace.push((name.to_owned(), a));
                            0
                        }
                    }
                }
                _ => panic!("an instruction the generator does not make"),
            };
            vals[i as usize] = Some(r);
        }
        from = b;
        b = match blk.term.expect("a terminator") {
            Term::Ret => {
                trace.push(("ret".into(), Vec::new()));
                return trace;
            }
            Term::Br(t) => t,
            Term::CondBr(c, t, f) => {
                if eval(&vals, c) != 0 {
                    t
                } else {
                    f
                }
            }
        };
    }
    trace.push(("still running".into(), Vec::new()));
    trace
}

/// A random structured program over a few registers, as the lowering makes them: every
/// register joined at every join, conditions tested again behind their branch, values
/// computed again.
struct Gen {
    k: Kit,
    rng: u64,
    regs: Vec<V>,
    conds: Vec<V>,
    cur: usize,
    input: V,
    table: V,
    wave: V,
    /// The operands of the block's last read (to read the place again, and to store to it).
    last: Option<(V, V)>,
}

impl Gen {
    fn next(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) % n
    }

    fn reg(&mut self) -> V {
        let n = self.next(self.regs.len() as u64) as usize;
        self.regs[n]
    }

    /// A register or a small constant.
    fn value(&mut self) -> V {
        match self.next(4) {
            0 => {
                let k = [0u32, 1, 2, 31, u32::MAX, 0x8000_0000, 7][self.next(7) as usize];
                self.k.m.i32(k)
            }
            _ => self.reg(),
        }
    }

    fn cond(&mut self) -> V {
        let c = self.cur;
        let made = match self.next(6) {
            0 if !self.conds.is_empty() => {
                let n = self.next(self.conds.len() as u64) as usize;
                return self.conds[n];
            }
            1 if self.conds.len() > 1 => {
                let (a, b) = (self.next(self.conds.len() as u64), self.next(self.conds.len() as u64));
                let op = [Bin::And, Bin::Or, Bin::Xor][self.next(3) as usize];
                self.k.m.bin(c, op, self.conds[a as usize], self.conds[b as usize])
            }
            2 if !self.conds.is_empty() => {
                let n = self.next(self.conds.len() as u64) as usize;
                let t = self.k.m.bool(true);
                self.k.m.bin(c, Bin::Xor, self.conds[n], t)
            }
            _ => {
                let p = pred::EQ + self.next(10) as u8;
                let (x, y) = (self.reg(), self.value());
                self.k.m.cmp(c, p, x, y)
            }
        };
        self.conds.push(made);
        made
    }

    fn statement(&mut self) {
        let c = self.cur;
        let d = self.next(self.regs.len() as u64) as usize;
        let i32t = self.k.m.int(32);
        let f32t = self.k.m.float();
        let r = match self.next(14) {
            0..=3 => {
                let op = [Bin::Add, Bin::Sub, Bin::Mul, Bin::And, Bin::Or, Bin::Xor][self.next(6) as usize];
                let (x, y) = (self.value(), self.value());
                self.k.m.bin(c, op, x, y)
            }
            4 => {
                let op = [Bin::Shl, Bin::LShr, Bin::AShr][self.next(3) as usize];
                let x = self.value();
                let by = self.next(32) as u32;
                let by = self.k.m.i32(by);
                self.k.m.bin(c, op, x, by)
            }
            5 | 6 => {
                // A guarded write: the old value where the guard fails.
                let g = self.cond();
                let x = self.value();
                self.k.m.select(self.cur, g, x, self.regs[d])
            }
            7 => {
                let (x, y) = (self.value(), self.value());
                let f = [self.k.pure, self.input, self.table, self.wave][self.next(4) as usize];
                self.k.m.call(c, f, vec![x, y])
            }
            8 | 9 => {
                let again = self.next(2) == 0;
                let (x, y) = match self.last {
                    Some(last) if again => last,
                    _ => (self.value(), self.value()),
                };
                self.last = Some((x, y));
                self.k.m.call(c, self.k.reads, vec![x, y])
            }
            10 => {
                // A store, half the time to the place read last.
                let (mut x, y) = (self.value(), self.value());
                let there = self.next(2) == 0;
                if let Some((a, b)) = self.last
                    && there
                {
                    x = self.k.m.bin(c, Bin::Xor, a, b);
                }
                self.k.m.call(c, self.k.writes, vec![x, y]);
                return;
            }
            11 => {
                // Float arithmetic, read back as bits.
                let (x, y) = (self.value(), self.value());
                let (x, y) = (self.k.m.cast(c, Cast::Bitcast, x, f32t), self.k.m.cast(c, Cast::Bitcast, y, f32t));
                let op = [Bin::Add, Bin::Sub, Bin::Mul][self.next(3) as usize];
                let f = self.k.m.bin(c, op, x, y);
                if self.next(2) == 0 {
                    let p = self.next(16) as u8;
                    let t = self.k.m.cmp(c, p, f, y);
                    self.conds.push(t);
                }
                self.k.m.cast(c, Cast::Bitcast, f, i32t)
            }
            12 => {
                let g = self.cond();
                self.k.m.cast(self.cur, Cast::ZExt, g, i32t)
            }
            _ => {
                let x = self.value();
                let f = self.k.m.cast(c, Cast::Bitcast, x, f32t);
                self.k.m.cast(c, Cast::Bitcast, f, i32t)
            }
        };
        self.regs[d] = r;
    }

    fn code(&mut self, depth: u32) {
        for _ in 0..1 + self.next(6) {
            match self.next(8) {
                0 | 1 if depth > 0 => self.branch(depth - 1),
                2 if depth > 0 => self.repeat(depth - 1),
                _ => self.statement(),
            }
        }
    }

    /// if / else, every register joined.
    fn branch(&mut self, depth: u32) {
        let c = self.cond();
        let i32t = self.k.m.int(32);
        let (then, other, join) = (self.k.m.new_block(), self.k.m.new_block(), self.k.m.new_block());
        self.k.m.terminate(self.cur, Term::CondBr(c, then, other));
        let (before, known) = (self.regs.clone(), self.conds.len());
        self.cur = then;
        self.last = None;
        self.code(depth);
        let (then_regs, then_end) = (std::mem::replace(&mut self.regs, before), self.cur);
        self.k.m.terminate(then_end, Term::Br(join));
        self.conds.truncate(known);
        self.cur = other;
        self.last = None;
        if self.next(3) != 0 {
            self.code(depth);
        }
        let other_end = self.cur;
        self.k.m.terminate(other_end, Term::Br(join));
        self.conds.truncate(known);
        for (r, &t) in then_regs.iter().enumerate() {
            let p = self.k.m.phi(join, i32t);
            self.k.m.set_phi(p, vec![(t, then_end), (self.regs[r], other_end)]);
            self.regs[r] = p;
        }
        self.cur = join;
        self.last = None;
    }

    /// A loop that runs at most a few times, every register joined at its head.
    fn repeat(&mut self, depth: u32) {
        let i32t = self.k.m.int(32);
        let (head, exit) = (self.k.m.new_block(), self.k.m.new_block());
        let before = self.cur;
        self.k.m.terminate(before, Term::Br(head));
        let entering = self.regs.clone();
        let joins: Vec<V> = (0..self.regs.len()).map(|_| self.k.m.phi(head, i32t)).collect();
        let count = self.k.m.phi(head, i32t);
        self.regs = joins.clone();
        let known = self.conds.len();
        self.cur = head;
        self.last = None;
        self.code(depth);
        let one = self.k.m.i32(1);
        let next = self.k.m.bin(self.cur, Bin::Add, count, one);
        let limit = 1 + self.next(3) as u32;
        let limit = self.k.m.i32(limit);
        let mut more = self.k.m.cmp(self.cur, pred::IULT, next, limit);
        if self.next(2) == 0 {
            let c = self.cond();
            more = self.k.m.bin(self.cur, Bin::And, more, c);
        }
        let latch = self.cur;
        self.k.m.terminate(latch, Term::CondBr(more, head, exit));
        for (r, &p) in joins.iter().enumerate() {
            self.k.m.set_phi(p, vec![(entering[r], before), (self.regs[r], latch)]);
        }
        let zero = self.k.m.i32(0);
        self.k.m.set_phi(count, vec![(zero, before), (next, latch)]);
        self.conds.truncate(known);
        self.cur = exit;
        self.last = None;
    }
}

pub(in super::super) fn random_program(seed: u64) -> Module {
    let mut k = kit();
    let i32t = k.m.int(32);
    let fty = k.m.func_ty(i32t, vec![i32t, i32t]);
    let input = k.m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
    let table = k.m.function("dx.op.cbufferLoadLegacy.i32", fty, Some(Attr::ReadOnly), false);
    let wave = k.m.function("dx.op.waveReadLaneFirst.i32", fty, Some(Attr::NoUnwind), false);
    let b = k.b;
    let mut g = Gen {
        k,
        rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        regs: Vec::new(),
        conds: Vec::new(),
        cur: b,
        input,
        table,
        wave,
        last: None,
    };
    for r in 0..5 {
        let (x, y) = (g.k.m.i32(r), g.k.m.i32(r * 3));
        let v = g.k.m.call(b, input, vec![x, y]);
        g.regs.push(v);
    }
    g.code(3);
    g.code(2);
    // Every register is read at the end.
    for r in 0..g.regs.len() {
        let at = g.k.m.i32(r as u32);
        g.k.m.call(g.cur, g.k.writes, vec![at, g.regs[r]]);
    }
    g.k.m.terminate(g.cur, Term::Ret);
    g.k.m
}

/// The interpreter test, over the extra bits and [`GUARDS`]: each alone, each with the default
/// passes, all of them, and every pass; also written (`single_latches`, `write`) after.
#[test]
fn every_extra_pass_leaves_what_random_programs_store() {
    let mut sets: Vec<u32> = BITS.to_vec();
    sets.extend(BITS.iter().map(|b| b | DEFAULT));
    sets.extend([GUARDS, GUARDS | DEFAULT, GUARDS | DEFAULT | MORE]);
    sets.extend([MORE, DEFAULT | MORE, ALL, FOLD | CFG | DIAMONDS | LINEAR, REUSE | SELECT_TREES | DEAD]);
    let (mut changed, mut guarded) = (0, 0);
    for seed in 1..=300u64 {
        let plain = random_program(seed);
        let inputs: Vec<Vec<u32>> = (0..6u32)
            .map(|n| {
                (0..7u32)
                    .map(|i| match n {
                        0 => 0,
                        1 => i,
                        2 => u32::MAX - i,
                        _ => (seed as u32 ^ n).wrapping_mul(0x9E37_79B9).rotate_left(i * 5) ^ (i << 28),
                    })
                    .collect()
            })
            .collect();
        let expected: Vec<_> = inputs.iter().map(|i| run(&plain, i)).collect();
        for &passes in &sets {
            let mut m = random_program(seed);
            m.optimise_in(passes, true);
            for (i, want) in inputs.iter().zip(&expected) {
                assert_eq!(&run(&m, i), want, "seed {seed}, passes {passes:#x}");
            }
            m.single_latches();
            let bytes = m.write();
            assert!(bytes.starts_with(b"BC\xC0\xDE"));
            if passes == DEFAULT | MORE {
                let mut d = random_program(seed);
                d.optimise(DEFAULT);
                d.single_latches();
                changed += usize::from(d.write() != bytes);
            }
            if passes == GUARDS {
                let mut d = random_program(seed);
                d.single_latches();
                guarded += usize::from(d.write() != bytes);
            }
        }
    }
    // The select and block passes find work in some of these programs (the default passes
    // do the control-flow work already).
    assert!(changed > 0, "{changed} programs changed by the extra passes");
    assert!(guarded > 0, "{guarded} programs changed by the guarded selects pass");
}

// ---- each pass ----

#[test]
fn redundant_barriers_collapse_unless_separated_by_memory_ops() {
    let build = || {
        let mut k = kit();
        let i32t = k.m.int(32);
        let void = k.m.void();
        let fty = k.m.func_ty(void, vec![i32t, i32t]);
        k.m.ptr(fty);
        let barrier = k.m.function("dx.op.barrier", fty, Some(Attr::NoDuplicate), false);
        let (op80, m9, m1, zero) = (k.m.i32(80), k.m.i32(9), k.m.i32(1), k.m.i32(0));
        k.m.call(k.b, barrier, vec![op80, m1]);
        k.m.call(k.b, barrier, vec![op80, m9]);
        k.m.call(k.b, barrier, vec![op80, m9]);
        k.m.call(k.b, k.writes, vec![zero, zero]);
        k.m.call(k.b, barrier, vec![op80, m9]);
        k.m.terminate(k.b, Term::Ret);
        k.m
    };
    let mut off = build();
    off.optimise(DEAD);
    assert_eq!(calls(&off, 0, "dx.op.barrier"), 4, "kept without the bit");
    let mut m = build();
    m.optimise(DEAD | BARRIERS);
    let barriers: Vec<u32> = m.blocks[0].body.iter().filter_map(|&idx| m.barrier_mode(idx)).collect();
    assert_eq!(barriers, vec![9, 9]);
    m.write();
}

#[test]
fn linear_block_merging_preserves_store_order_and_loop_phi_edges() {
    let mut m = Module::default();
    let i32t = m.int(32);
    let (entry, preheader, header, latch, exit) = (m.new_block(), m.new_block(), m.new_block(), m.new_block(), m.new_block());
    let ptr = m.global("memory", i32t, 3);
    let one = m.i32(1);
    let three = m.i32(3);
    let input = m.load(entry, ptr);
    m.store(entry, ptr, one);
    let first = V::Inst(*m.blocks[entry].body.last().unwrap());
    m.terminate(entry, Term::Br(preheader));
    let seed = m.phi(preheader, i32t);
    m.set_phi(seed, vec![(input, entry)]);
    m.store(preheader, ptr, seed);
    let second = V::Inst(*m.blocks[preheader].body.last().unwrap());
    m.terminate(preheader, Term::Br(header));
    let p = m.phi(header, i32t);
    let c = m.cmp(header, pred::NE, p, three);
    m.terminate(header, Term::CondBr(c, latch, exit));
    let next = m.bin(latch, Bin::Add, p, one);
    m.set_phi(p, vec![(seed, preheader), (next, latch)]);
    m.terminate(latch, Term::Br(header));
    m.terminate(exit, Term::Ret);

    m.merge_linear_blocks();

    assert_eq!(m.reached(), [true, false, true, true, true]);
    assert_eq!(m.blocks[entry].body.iter().copied().map(V::Inst).collect::<Vec<_>>(), [input, first, second]);
    let op = |v: V| {
        let V::Inst(i) = v else { panic!() };
        m.insts[i as usize].op.clone()
    };
    assert!(matches!(op(second), Op::Store(_, v) if v == input));
    assert!(matches!(op(p), Op::Phi(incoming) if incoming == [(input, entry), (next, latch)]));
    assert!(matches!(m.blocks[entry].term, Some(Term::Br(to)) if to == header));
    assert!(matches!(m.blocks[header].term, Some(Term::CondBr(_, a, b)) if (a, b) == (latch, exit)));
}

#[test]
fn select_trees_collapse_and_factor_common_guards() {
    let build = || {
        let mut m = Module::default();
        let b = m.new_block();
        let i1t = m.int(1);
        let ptr = m.global("in", i1t, 3);
        let [c1, c2, c3, d, x, y] = std::array::from_fn(|_| m.load(b, ptr));
        let fls = m.bool(false);
        let a1 = m.select(b, c1, fls, x);
        let a2 = m.select(b, c2, a1, x);
        let a3 = m.select(b, c3, a2, x);
        let b1 = m.select(b, c1, fls, y);
        let b2 = m.select(b, c2, b1, y);
        let b3 = m.select(b, c3, b2, y);
        let out = m.select(b, d, a3, b3);
        m.store(b, ptr, out);
        m.terminate(b, Term::Ret);
        m
    };
    let selects = |m: &Module| m.blocks[0].body.iter().filter(|&&id| matches!(m.insts[id as usize].op, Op::Select(..))).count();
    let mut off = build();
    off.optimise(DEAD | FOLD | REUSE);
    assert_eq!(selects(&off), 7);
    let mut on = build();
    on.optimise(DEAD | FOLD | REUSE | SELECT_TREES);
    // `select(c3 & c2 & c1, false, select(d, x, y))`
    assert_eq!(selects(&on), 2, "7 nested duplicated selects should collapse to 2");
}

#[test]
fn raw_load_mask_narrows_trailing_lanes_and_keeps_leading_ones() {
    let mut s = Shader::new(false);
    let b = s.entry;
    let h = s.root_srv_handle(3);
    let undef = s.m.undef(s.t.i32);
    let (k4, k32, k64, m15) = (s.m.i32(4), s.m.i32(32), s.m.i32(64), s.m.i8(15));
    let res_ret = s.t.res_ret;
    // mask 15, lane 0 taken: mask 1. mask 15, lane 2 taken: mask 7, at 64 still.
    let l0 = s.m.call_dx(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h, k32, undef, m15, k4]);
    let e0 = s.m.extract(b, l0, 0);
    let l1 = s.m.call_dx(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h, k64, undef, m15, k4]);
    let e1 = s.m.extract(b, l1, 2);
    let ptr = s.m.global("out", s.t.f32, 3);
    s.m.store(b, ptr, e0);
    s.m.store(b, ptr, e1);
    s.m.terminate(b, Term::Ret);
    s.m.optimise(DEAD | FOLD | LOADS | NARROW);
    let args = |v: V| {
        let V::Inst(i) = v else { panic!() };
        let Op::Call(_, a) = &s.m.insts[i as usize].op else { panic!() };
        a.clone()
    };
    assert_eq!(s.m.int_k(args(l0)[4]), Some((8, 1)));
    assert_eq!(s.m.int_k(args(l1)[2]), Some((32, 64)));
    assert_eq!(s.m.int_k(args(l1)[4]), Some((8, 7)));
}

impl Module {
    /// A call of `dx.op.<suffix>` (tests): [`Module::emit_dx_op`].
    fn call_dx(&mut self, block: usize, suffix: &str, attr: Attr, ret: super::super::super::Ty, opcode: u32, args: &[V]) -> V {
        self.emit_dx_op(block, suffix, attr, ret, opcode, args)
    }
}

/// Raw reads of a read-only view at `base + offset`, each one dword, stored.
fn raw_reads(bounded: bool) -> (Module, usize, V) {
    let Kit { mut m, b, writes, reads, .. } = kit();
    let i1t = m.int(1);
    let i8t = m.int(8);
    let i32t = m.int(32);
    let f32t = m.float();
    let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
    let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
    let ret_ty = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
    let create_ty = m.func_ty(i32t, vec![i32t, bind_ty, i32t, i1t]);
    let create = m.function("dx.op.createHandleFromBinding", create_ty, Some(Attr::ReadNone), false);
    let ann_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
    let annotate = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
    let load_ty = m.func_ty(ret_ty, vec![i32t, i32t, i32t, i32t, i8t, i32t]);
    let load = m.function("dx.op.rawBufferLoad.f32", load_ty, Some(Attr::ReadOnly), false);
    let zero = m.i32(0);
    let srv_kind = m.i8(0);
    let bind = m.aggregate(bind_ty, &[zero, zero, zero, srv_kind]);
    let eleven = m.i32(11);
    let props = m.aggregate(props_ty, &[eleven, zero]);
    let (op_create, op_ann, op_load) = (m.i32(217), m.i32(216), m.i32(139));
    let undef = m.undef(i32t);
    let (mask1, align4) = (m.i8(1), m.i32(4));
    let non_unif = m.bool(false);
    let raw_h = m.call(b, create, vec![op_create, bind, zero, non_unif]);
    let h = m.call(b, annotate, vec![op_ann, raw_h, props]);
    let one = m.i32(1);
    let x = m.call(b, reads, vec![one, one]);
    // `x & 0xFFFF` cannot wrap with 12 more; `x` itself can.
    let base = if bounded {
        let k = m.i32(0xFFFF);
        m.bin(b, Bin::And, x, k)
    } else {
        x
    };
    // Out of order: base + 12, base + 0, base + 8, base + 4.
    let mut vals = Vec::new();
    for off in [12u32, 0, 8, 4] {
        let at = if off == 0 {
            base
        } else {
            let o = m.i32(off);
            m.bin(b, Bin::Add, base, o)
        };
        let l = m.call(b, load, vec![op_load, h, at, undef, mask1, align4]);
        let e = m.extract(b, l, 0);
        vals.push(m.cast(b, Cast::Bitcast, e, i32t));
    }
    m.call(b, writes, vec![vals[1], vals[3]]);
    m.call(b, writes, vec![vals[2], vals[0]]);
    // Constant places with a write between them: two reads still.
    let (c0, c4) = (m.i32(64), m.i32(68));
    let lc0 = m.call(b, load, vec![op_load, h, c0, undef, mask1, align4]);
    m.call(b, writes, vec![x, x]);
    let lc4 = m.call(b, load, vec![op_load, h, c4, undef, mask1, align4]);
    let (ec0, ec4) = (m.extract(b, lc0, 0), m.extract(b, lc4, 0));
    let (vc0, vc4) = (m.cast(b, Cast::Bitcast, ec0, i32t), m.cast(b, Cast::Bitcast, ec4, i32t));
    m.call(b, writes, vec![vc0, vc4]);
    m.terminate(b, Term::Ret);
    (m, b, base)
}

/// The block's raw reads: (address, mask).
fn raw_masks(m: &Module, b: usize) -> Vec<(V, u64)> {
    m.blocks[b]
        .body
        .iter()
        .filter_map(|&id| match &m.insts[id as usize].op {
            Op::Call(f, args) if m.funcs[*f as usize].name == "dx.op.rawBufferLoad.f32" => Some((args[2], m.int_k(args[4]).unwrap().1)),
            _ => None,
        })
        .collect()
}

#[test]
fn contiguous_raw_reads_coalesce_unless_a_write_or_a_wrap_stands_between() {
    let (mut m, b, base) = raw_reads(true);
    m.optimise(WIDE | DEAD | FOLD | REUSE);
    let reads = raw_masks(&m, b);
    assert_eq!(reads.len(), 3, "{reads:?}");
    assert_eq!(reads[0], (base, 15));
    assert_eq!(&reads[1..], &[(m.i32(64), 1), (m.i32(68), 1)]);
    // Each value from its own dword of the wide read.
    let lanes: Vec<u32> = m.blocks[b]
        .body
        .iter()
        .filter_map(|&id| match m.insts[id as usize].op {
            Op::Extract(V::Inst(_), lane) => Some(lane),
            _ => None,
        })
        .collect();
    assert_eq!(lanes, vec![3, 0, 2, 1, 0, 0]);
    m.write();

    // `x + 12` is not 12 past `x` for any `x`: where `x + 12` wraps it is not.
    let (mut m, b, _) = raw_reads(false);
    m.optimise(WIDE | DEAD | FOLD | REUSE);
    assert_eq!(raw_masks(&m, b).len(), 6);
    // Without the bit, nothing joins.
    let (mut m, b, _) = raw_reads(true);
    m.optimise(DEAD | FOLD | REUSE);
    assert_eq!(raw_masks(&m, b).len(), 6);
}

#[test]
fn uniform_wave_read_lane_first_folds() {
    let build = || {
        let Kit { mut m, b: entry, writes, .. } = kit();
        let i32t = m.int(32);
        let (k0, k5) = (m.i32(0), m.i32(5));
        let gid = m.emit_dx_op(entry, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
        let scaled = m.bin(entry, Bin::Shl, gid, k5);
        let rd = m.emit_dx_op(entry, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[scaled]);
        m.call(entry, writes, vec![rd, k0]);
        m.terminate(entry, Term::Ret);
        m
    };
    let mut off = build();
    off.optimise(DEFAULT);
    assert_eq!(calls(&off, 0, "dx.op.waveReadLaneFirst.i32"), 1);
    let mut on = build();
    on.optimise(DEFAULT | WAVE_UNIFORM);
    assert_eq!(calls(&on, 0, "dx.op.waveReadLaneFirst.i32"), 0, "uniform waveReadLaneFirst should fold away");
}

#[test]
fn divergent_cbuffer_load_keeps_wave_read_lane_first() {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let i32t = m.int(32);
    let cbuf_ty = m.named_struct("dx.types.CBufRet.i32", vec![i32t; 4]);
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let k0 = m.i32(0);
    let bfalse = m.bool(false);
    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let h = m.emit_dx_op(entry, "createHandleFromHeap", Attr::ReadNone, h_ty, 218, &[k0, bfalse, bfalse]);
    let cb = m.emit_dx_op(entry, "cbufferLoadLegacy.i32", Attr::ReadOnly, cbuf_ty, 59, &[h, tid]);
    let w0 = m.extract(entry, cb, 0);
    let rlf = m.emit_dx_op(entry, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[w0]);
    m.call(entry, writes, vec![rlf, k0]);
    m.terminate(entry, Term::Ret);
    m.optimise(DEFAULT | MORE);
    assert_eq!(calls(&m, entry, "dx.op.waveReadLaneFirst.i32"), 1, "a row each lane picks is not alike");
}

/// `x = waveReadLaneFirst(...)` in a loop each lane leaves when the first lane's value is its
/// own; after the loop each lane holds its own `x`, so a first-lane read of `x` there is not
/// `x` (although `x` was alike in each round).
#[test]
fn a_value_alike_in_each_round_of_a_loop_lanes_leave_apart_is_not_alike_after_it() {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let hdr = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));
    let x = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[tid]);
    let mine = m.cmp(hdr, pred::EQ, x, tid);
    m.terminate(hdr, Term::CondBr(mine, exit, hdr));
    let again = m.emit_dx_op(exit, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[x]);
    m.call(exit, writes, vec![again, k0]);
    m.terminate(exit, Term::Ret);
    m.optimise(DEFAULT | WAVE_UNIFORM);
    assert_eq!(calls(&m, exit, "dx.op.waveReadLaneFirst.i32"), 1, "the read after the loop stays");
    let uni = m.wave_uniform_set();
    let V::Inst(xi) = x else { panic!() };
    assert!(uni[xi as usize], "alike in its own round");
}

/// Two copies of one heap handle chain in the arms of a branch, the index `x`.
fn heap_diamond(x_alike: bool) -> (Module, [usize; 3]) {
    let Kit { mut m, b: entry, pure, writes, .. } = kit();
    let i1t = m.int(1);
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let (base, c) = if x_alike {
        let gid = m.emit_dx_op(entry, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
        let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        (gid, m.cmp(entry, pred::EQ, tid, k0))
    } else {
        let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        (tid, m.cmp(entry, pred::EQ, tid, k0))
    };
    let (left, right, join) = (m.new_block(), m.new_block(), m.new_block());
    m.terminate(entry, Term::CondBr(c, left, right));
    m.terminate(left, Term::Br(join));
    m.terminate(right, Term::Br(join));
    m.terminate(join, Term::Ret);
    let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
    let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
    let heap = m.function("dx.op.createHandleFromHeap", heap_ty, Some(Attr::ReadNone), false);
    let ann_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
    let ann = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
    let (k11, k448, k5, k40, k999999, k218, k216) =
        (m.i32(11), m.i32(448), m.i32(5), m.i32(40), m.i32(999999), m.i32(218), m.i32(216));
    let f_false = m.bool(false);
    let props = m.aggregate(props_ty, &[k11, k0]);
    for b in [left, right] {
        let sum = m.bin(b, Bin::Add, base, k448);
        let idx = m.bin(b, Bin::LShr, sum, k5);
        let clamped = m.call(b, pure, vec![k40, idx, k999999]);
        let h = m.call(b, heap, vec![k218, clamped, f_false, f_false]);
        let ah = m.call(b, ann, vec![k216, h, props]);
        let bk = m.i32(b as u32);
        m.call(b, writes, vec![ah, bk]);
    }
    (m, [entry, left, right])
}

#[test]
fn shared_sibling_heap_handles_hoist_to_lca() {
    let (mut m, [entry, left, right]) = heap_diamond(true);
    m.optimise(DEFAULT | HEAP_HOIST);
    assert_eq!(calls(&m, entry, "dx.op.createHandleFromHeap"), 1);
    assert_eq!(calls(&m, entry, "dx.op.annotateHandle"), 1);
    assert_eq!(calls(&m, left, "dx.op.createHandleFromHeap"), 0);
    assert_eq!(calls(&m, right, "dx.op.createHandleFromHeap"), 0);
    m.write();
}

/// A handle marked uniform whose index the lanes of each branch agree on
/// but the lanes above it may not stays where it is.
#[test]
fn a_heap_handle_on_an_index_lanes_may_not_agree_on_stays_in_its_branch() {
    let (mut m, [entry, left, right]) = heap_diamond(false);
    m.optimise(DEFAULT | HEAP_HOIST);
    assert_eq!(calls(&m, entry, "dx.op.createHandleFromHeap"), 0);
    assert_eq!(calls(&m, left, "dx.op.createHandleFromHeap"), 1);
    assert_eq!(calls(&m, right, "dx.op.createHandleFromHeap"), 1);
}

/// The waterfall: a loop over the first lane's copy of a two-word key, sampling with
/// handles made before it.
fn waterfall() -> (Module, usize) {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let i32t = m.int(32);
    let i64t = m.int(64);
    let f32t = m.float();
    let (bfalse, btrue) = (m.bool(false), m.bool(true));
    let (k0, k1) = (m.i32(0), m.i32(1));
    let k32 = m.k(i64t, 64, 32);
    let k256 = m.i32(256);
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let res_ty = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
    let coord = m.emit_dx_op(entry, "loadInput.f32", Attr::ReadNone, f32t, 4, &[k0, k0]);
    let d0 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k1, k0]);
    let d1 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k1, k1]);
    let d2 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k1]);
    let d3 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k0]);
    let srv = m.emit_dx_op(entry, "createHandleFromHeap", Attr::ReadOnly, h_ty, 218, &[k0, k0, bfalse, bfalse]);
    let smp = m.emit_dx_op(entry, "createHandleFromHeap", Attr::ReadOnly, h_ty, 218, &[k1, btrue, bfalse, bfalse]);
    let z0 = m.cast(entry, Cast::ZExt, d0, i64t);
    let z1 = m.cast(entry, Cast::ZExt, d1, i64t);
    let s1 = m.bin(entry, Bin::Shl, z1, k32);
    let p0 = m.bin(entry, Bin::Or, z0, s1);
    let z2 = m.cast(entry, Cast::ZExt, d2, i64t);
    let z3 = m.cast(entry, Cast::ZExt, d3, i64t);
    let s3 = m.bin(entry, Bin::Shl, z3, k32);
    let p1 = m.bin(entry, Bin::Or, z2, s3);
    let hdr = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));
    let i_phi = m.phi(hdr, i32t);
    let acc0 = m.phi(hdr, i32t);
    let acc1 = m.phi(hdr, i32t);
    let r0 = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[d0]);
    let r1 = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[d1]);
    let r2 = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[d2]);
    let r3 = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[d3]);
    let rz0 = m.cast(hdr, Cast::ZExt, r0, i64t);
    let rz1 = m.cast(hdr, Cast::ZExt, r1, i64t);
    let rs1 = m.bin(hdr, Bin::Shl, rz1, k32);
    let rp0 = m.bin(hdr, Bin::Or, rz0, rs1);
    let eq0 = m.cmp(hdr, pred::EQ, rp0, p0);
    let rz2 = m.cast(hdr, Cast::ZExt, r2, i64t);
    let rz3 = m.cast(hdr, Cast::ZExt, r3, i64t);
    let rs3 = m.bin(hdr, Bin::Shl, rz3, k32);
    let rp1 = m.bin(hdr, Bin::Or, rz2, rs3);
    let eq1 = m.cmp(hdr, pred::EQ, rp1, p1);
    let mcond = m.bin(hdr, Bin::And, eq0, eq1);
    let samp = m.emit_dx_op(hdr, "sampleLevel.f32", Attr::ReadOnly, res_ty, 62, &[srv, smp, coord, coord, coord, coord, k0, k0, k0, coord]);
    let ex0 = m.extract(hdr, samp, 0);
    let ex1 = m.extract(hdr, samp, 1);
    let b0 = m.cast(hdr, Cast::Bitcast, ex0, i32t);
    let b1 = m.cast(hdr, Cast::Bitcast, ex1, i32t);
    let upd0 = m.select(hdr, mcond, b0, acc0);
    let upd1 = m.select(hdr, mcond, b1, acc1);
    let neg1 = m.bin(hdr, Bin::Xor, eq1, btrue);
    let nomatch = m.select(hdr, eq0, neg1, btrue);
    let i_next = m.bin(hdr, Bin::Add, i_phi, k1);
    let bound = m.cmp(hdr, pred::IULT, i_next, k256);
    let cont = m.bin(hdr, Bin::And, nomatch, bound);
    m.terminate(hdr, Term::CondBr(cont, hdr, exit));
    m.set_phi(i_phi, vec![(k0, entry), (i_next, hdr)]);
    m.set_phi(acc0, vec![(k0, entry), (upd0, hdr)]);
    m.set_phi(acc1, vec![(k1, entry), (upd1, hdr)]);
    let sum = m.bin(exit, Bin::Add, upd0, upd1);
    m.call(exit, writes, vec![sum, k0]);
    m.terminate(exit, Term::Ret);
    (m, hdr)
}

#[test]
fn invariant_wave_waterfall_loop_collapses() {
    let (mut off, hdr) = waterfall();
    off.optimise(DEFAULT);
    assert!(off.reached()[hdr], "kept without the bit");
    let (mut m, hdr) = waterfall();
    m.optimise(DEFAULT | WATERFALL);
    assert!(!m.reached()[hdr], "waterfall loop header should be bypassed");
    assert_eq!(calls_reached(&m, "dx.op.waveReadLaneFirst.i32"), 0, "collapsed waterfall should leave no waveReadLaneFirst");
    m.write();
}

#[test]
fn a_waterfall_bounded_below_64_rounds_stays() {
    // A bound of 32 rounds: a wave of 64 lanes might not all match.
    let (mut m, hdr) = waterfall();
    let k32 = m.i32(32);
    for &id in &m.blocks[hdr].body.clone() {
        if let Op::Cmp(pred::IULT, a, _) = m.insts[id as usize].op {
            m.insts[id as usize].op = Op::Cmp(pred::IULT, a, k32);
        }
    }
    m.optimise(DEFAULT | WATERFALL);
    assert!(m.reached()[hdr]);
}

#[test]
fn empty_wave_waterfall_spinloop_collapses() {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let i32t = m.int(32);
    let (k0, k1, k4096) = (m.i32(0), m.i32(1), m.i32(4096));
    let idx = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k0]);
    let hdr = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));
    let i_phi = m.phi(hdr, i32t);
    let rlf = m.emit_dx_op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[idx]);
    let eq = m.cmp(hdr, pred::EQ, rlf, idx);
    let i_next = m.bin(hdr, Bin::Add, i_phi, k1);
    let bound = m.cmp(hdr, pred::IUGE, i_next, k4096);
    let exit_cond = m.bin(hdr, Bin::Or, eq, bound);
    m.terminate(hdr, Term::CondBr(exit_cond, exit, hdr));
    m.set_phi(i_phi, vec![(k0, entry), (i_next, hdr)]);
    m.call(exit, writes, vec![idx, k0]);
    m.terminate(exit, Term::Ret);
    m.optimise(DEFAULT | WATERFALL);
    assert!(!m.reached()[hdr], "empty waterfall spinloop should collapse");
}

/// The interval lookup: records of 176 bytes from `base` 4, `count` from a constant
/// buffer, a round cap of 4096; `guarded`: the loop behind a branch on the thread's number.
fn interval_scan(guarded: bool) -> (Module, usize) {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let i32t = m.int(32);
    let i8t = m.int(8);
    let f32t = m.float();
    let (k0, k1, k4, k5, k64, k176, k4096) = (m.i32(0), m.i32(1), m.i32(4), m.i32(5), m.i32(64), m.i32(176), m.i32(4096));
    let kneg1 = m.i32(u32::MAX);
    let bfalse = m.bool(false);
    let undef32 = m.undef(i32t);
    let k3_i8 = m.k(i8t, 8, 3);
    let res_ty = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
    let handle = m.emit_dx_op(entry, "createHandleFromHeap", Attr::ReadOnly, i32t, 218, &[k0, k0, bfalse, bfalse]);
    let gid = m.emit_dx_op(entry, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
    let lid = m.emit_dx_op(entry, "threadIdInGroup.i32", Attr::ReadNone, i32t, 95, &[k0]);
    let gbase = m.bin(entry, Bin::Shl, gid, k5);
    let tid = m.bin(entry, Bin::Add, gbase, lid);
    let base = k4;
    let cbuf_ty = m.named_struct("dx.types.CBufRet.i32", vec![i32t; 4]);
    let cbuf = m.emit_dx_op(entry, "cbufferLoadLegacy.i32", Attr::ReadOnly, cbuf_ty, 59, &[handle, k0]);
    let count = m.extract(entry, cbuf, 0);
    let pre = m.new_block();
    let hdr = m.new_block();
    let latch = m.new_block();
    let found = m.new_block();
    let miss = m.new_block();
    let join = m.new_block();
    if guarded {
        let skip = m.new_block();
        let some = m.cmp(entry, pred::IULT, lid, k5);
        m.terminate(entry, Term::CondBr(some, pre, skip));
        m.terminate(skip, Term::Ret);
    } else {
        m.terminate(entry, Term::Br(pre));
    }
    m.terminate(pre, Term::Br(hdr));
    let k_phi = m.phi(hdr, i32t);
    let i_phi = m.phi(hdr, i32t);
    let idx = m.bin(hdr, Bin::Add, i_phi, base);
    let off_mul = m.bin(hdr, Bin::Mul, idx, k176);
    let byte_off = m.bin(hdr, Bin::Add, off_mul, k64);
    let raw = m.emit_dx_op(hdr, "rawBufferLoad.f32", Attr::ReadOnly, res_ty, 139, &[handle, byte_off, undef32, k3_i8, k4]);
    let fs = m.extract(hdr, raw, 0);
    let start = m.cast(hdr, Cast::Bitcast, fs, i32t);
    let fl = m.extract(hdr, raw, 1);
    let len = m.cast(hdr, Cast::Bitcast, fl, i32t);
    let end = m.bin(hdr, Bin::Add, start, len);
    let c1 = m.cmp(hdr, pred::IULE, start, tid);
    let c2 = m.cmp(hdr, pred::IUGT, end, tid);
    let hit = m.bin(hdr, Bin::And, c1, c2);
    m.terminate(hdr, Term::CondBr(hit, found, latch));
    let next_i = m.bin(latch, Bin::Add, i_phi, k1);
    let dc = m.cmp(latch, pred::IUGE, next_i, count);
    let next_k = m.bin(latch, Bin::Add, k_phi, k1);
    let dl = m.cmp(latch, pred::IUGE, next_k, k4096);
    let exit = m.bin(latch, Bin::Or, dc, dl);
    m.terminate(latch, Term::CondBr(exit, miss, hdr));
    m.terminate(found, Term::Br(join));
    m.terminate(miss, Term::Br(join));
    let res = m.phi(join, i32t);
    m.set_phi(k_phi, vec![(k0, pre), (next_k, latch)]);
    m.set_phi(i_phi, vec![(k0, pre), (next_i, latch)]);
    m.set_phi(res, vec![(idx, found), (kneg1, miss)]);
    m.call(join, writes, vec![res, k0]);
    m.terminate(join, Term::Ret);
    (m, hdr)
}

#[test]
fn wave32_cooperative_interval_scan_rewrites_176b_lookup() {
    let (mut m, hdr) = interval_scan(false);
    m.optimise_in(DEFAULT | SCAN, true);
    assert!(!m.reached()[hdr]);
    assert_eq!(calls_reached(&m, "dx.op.waveActiveBallot"), 2, "the lanes that run, and the records' ballot");
    m.write();
    // Not in a program that does not require waves of 32, nor without the bit.
    let (mut m, hdr) = interval_scan(false);
    m.optimise_in(DEFAULT | SCAN, false);
    assert!(m.reached()[hdr]);
    let (mut m, hdr) = interval_scan(false);
    m.optimise_in(DEFAULT, true);
    assert!(m.reached()[hdr]);
}

#[test]
fn divergent_guarded_interval_scan_is_not_rewritten() {
    let (mut m, hdr) = interval_scan(true);
    m.optimise_in(DEFAULT | SCAN, true);
    assert!(m.reached()[hdr]);
}

/// The scan's rounds, run lane by lane, give the loop's record for every lane, for
/// every set of lanes that run (a wave of 32 simulated: ballots, lane reads, any-true).
#[test]
fn the_shared_scan_finds_the_records_the_loop_did() {
    // records (start, length); the loop's answer for thread `t`: the first `i` below
    // `max(min(count, cap), 1)` whose record holds `t`, as `base + i`, else -1.
    let records: Vec<(u32, u32)> = (0..80u32)
        .map(|i| match i % 7 {
            0 => (i * 3, 0),
            1 => (u32::MAX - 2, 5),
            _ => (i * 2, 1 + i % 5),
        })
        .collect();
    let base = 4u32;
    let loop_answer = |t: u32, count: u32, cap: u32| -> u32 {
        let rounds = count.min(cap).max(1);
        for i in 0..rounds {
            let (s, l) = records[i as usize];
            if s <= t && t < s.wrapping_add(l) {
                return base + i;
            }
        }
        u32::MAX
    };
    // The rewrite's form, lane by lane, with `running` the lanes that run.
    let shared = |tids: &[u32; 32], running: u32, count: u32, cap: u32| -> [u32; 32] {
        let eff = count.min(cap).max(1);
        let lanes: Vec<usize> = (0..32).filter(|l| running >> l & 1 != 0).collect();
        let rank = |l: usize| (running & ((1u32 << l) - 1)).count_ones();
        let stride = running.count_ones();
        let lo = lanes.iter().map(|&l| tids[l]).min().unwrap();
        let hi = lanes.iter().map(|&l| tids[l]).max().unwrap();
        let mut answer = [u32::MAX; 32];
        let mut k = 0u32;
        loop {
            let my_i = |l: usize| k + rank(l);
            let rec = |l: usize| {
                let i = my_i(l);
                records[if i < eff { i } else { 0 } as usize]
            };
            let mut ballot = 0u32;
            for &l in &lanes {
                let (s, len) = rec(l);
                let e = s.wrapping_add(len);
                if my_i(l) < eff && len != 0 && s <= hi && e > lo {
                    ballot |= 1 << l;
                }
            }
            let mut mask = ballot;
            while mask != 0 {
                let b = mask.trailing_zeros() as usize;
                let (s, len) = rec(b);
                let e = s.wrapping_add(len);
                for &l in &lanes {
                    if answer[l] == u32::MAX && s <= tids[l] && e > tids[l] {
                        answer[l] = my_i(b) + base;
                    }
                }
                mask ^= 1 << b;
                if !lanes.iter().any(|&l| answer[l] == u32::MAX) {
                    break;
                }
            }
            k += stride;
            if !(k < eff && lanes.iter().any(|&l| answer[l] == u32::MAX)) {
                break;
            }
        }
        answer
    };
    let mut rng = 0x1234_5678_9ABC_DEF1u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for _ in 0..3000 {
        let running = (next() as u32) | 1 << (next() % 32);
        let tids: [u32; 32] = std::array::from_fn(|_| (next() % 160) as u32);
        let count = (next() % 72) as u32;
        let cap = if next() % 3 == 0 { (next() % 80) as u32 + 1 } else { u32::MAX };
        let got = shared(&tids, running, count, cap);
        for l in (0..32).filter(|l| running >> l & 1 != 0) {
            assert_eq!(got[l], loop_answer(tids[l], count, cap), "lane {l}, count {count}, cap {cap}");
        }
    }
}

// ---- ballots of a constant ----

#[test]
fn a_ballot_of_a_constant_folds_only_where_no_lane_count_can_change_it() {
    let build = || {
        let Kit { mut m, b, writes, .. } = kit();
        let (i1t, i32t) = (m.int(1), m.int(32));
        let (yes, no, k0) = (m.bool(true), m.bool(false), m.i32(0));
        let x = m.emit_dx_op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0]);
        let own = m.cmp(b, pred::EQ, x, k0);
        let asked = [("waveAnyTrue", 113, no), ("waveAllTrue", 114, yes), ("waveAnyTrue", 113, yes), ("waveAllTrue", 114, no)];
        for (n, (name, code, of)) in asked.into_iter().chain([("waveAnyTrue", 113, own), ("waveAllTrue", 114, own)]).enumerate() {
            let r = m.emit_dx_op(b, name, Attr::NoUnwind, i1t, code, &[of]);
            let r = m.cast(b, Cast::ZExt, r, i32t);
            let at = m.i32(n as u32);
            m.call(b, writes, vec![at, r]);
        }
        m.terminate(b, Term::Ret);
        m
    };
    let mut m = build();
    m.optimise(DEFAULT);
    // Left: "some lane" of true and of a lane's own, "every lane" of false and of that.
    assert_eq!(calls(&m, 0, "dx.op.waveAnyTrue"), 2);
    assert_eq!(calls(&m, 0, "dx.op.waveAllTrue"), 2);
    for inputs in [[0u32; 7], [5; 7]] {
        assert_eq!(run(&m, &inputs), run(&build(), &inputs));
    }
}

/// A loop that writes a register in its first round and goes on while some lane is left: a
/// lane is while its rounds are fewer than input 4 (`left`), or none ever is (the constant
/// false, as in a first-lane loop whose lanes all match at once).
fn round_again(left: bool) -> Module {
    let Kit { mut m, b: entry, writes, .. } = kit();
    let (i1t, i32t) = (m.int(1), m.int(32));
    let (yes, no, k0, k1, most) = (m.bool(true), m.bool(false), m.i32(0), m.i32(1), m.i32(4096));
    let x = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0]);
    let (head, exit) = (m.new_block(), m.new_block());
    m.terminate(entry, Term::Br(head));
    let (rounds, reg, first) = (m.phi(head, i32t), m.phi(head, i32t), m.phi(head, i1t));
    let written = m.select(head, first, x, reg);
    let next = m.bin(head, Bin::Add, rounds, k1);
    let still = if left { m.cmp(head, pred::IULT, next, x) } else { no };
    let some = m.emit_dx_op(head, "waveAnyTrue", Attr::NoUnwind, i1t, 113, &[still]);
    let bound = m.cmp(head, pred::IULT, next, most);
    let go = m.bin(head, Bin::And, some, bound);
    m.terminate(head, Term::CondBr(go, head, exit));
    m.set_phi(rounds, vec![(k0, entry), (next, head)]);
    m.set_phi(reg, vec![(k0, entry), (written, head)]);
    m.set_phi(first, vec![(yes, entry), (no, head)]);
    m.call(exit, writes, vec![k0, written]);
    m.call(exit, writes, vec![k1, next]);
    m.terminate(exit, Term::Ret);
    m
}

#[test]
fn a_loop_no_lane_is_left_in_runs_once_and_one_with_lanes_left_stays() {
    for passes in [DEFAULT, DEFAULT | MORE] {
        for left in [false, true] {
            let mut m = round_again(left);
            m.optimise(passes);
            assert_eq!(calls_reached(&m, "dx.op.waveAnyTrue"), usize::from(left), "passes {passes:#x}");
            let reached = m.reached();
            let branches = (0..m.blocks.len())
                .filter(|&b| reached[b] && matches!(m.blocks[b].term, Some(Term::CondBr(..))))
                .count();
            assert_eq!(branches, usize::from(left), "passes {passes:#x}");
            if !left {
                assert!((0..m.blocks.len()).all(|b| !reached[b] || m.blocks[b].phis.is_empty()));
            }
            for x in [0, 1, 7] {
                assert_eq!(run(&m, &[x; 7]), run(&round_again(left), &[x; 7]), "passes {passes:#x}, input {x}");
            }
        }
    }
}

// ---- integers with few values ----

/// Registers written by index in a counted loop, as the lowering makes `v_movreld_b32`.
#[derive(Debug, Clone, Copy)]
struct Indexed {
    /// The index of the first write (`None`: read, not known).
    start: Option<u32>,
    step: u32,
    /// The writes of one round, the index `step` more after each.
    writes: u32,
    /// The index the loop ends at (`None`: read, not known).
    until: Option<u32>,
    /// It goes on while the index is below `until`, not while it is not `until`.
    below: bool,
    /// The lanes decide together (`waveAllTrue`).
    ballot: bool,
    regs: usize,
    /// The register that is the index itself, which the writes could name too.
    own: Option<usize>,
}

/// 12 registers of 16 written in two rounds of six.
const TWELVE: Indexed =
    Indexed { start: Some(0), step: 1, writes: 6, until: Some(12), below: false, ballot: true, regs: 16, own: None };

/// The loop of `s` behind block `entry`, writing `payload` and the index added; `read` is
/// what is not known. Gives the block after it and the registers there.
fn indexed(m: &mut Module, entry: usize, payload: V, read: V, s: &Indexed) -> (usize, Vec<V>) {
    let (i1t, i32t) = (m.int(1), m.int(32));
    let (k0, k1, most, yes, step) = (m.i32(0), m.i32(1), m.i32(64), m.bool(true), m.i32(s.step));
    let number = |m: &mut Module, x: Option<u32>| x.map_or(read, |x| m.i32(x));
    let (start, until) = (number(m, s.start), number(m, s.until));
    let (head, exit) = (m.new_block(), m.new_block());
    m.terminate(entry, Term::Br(head));
    let joins: Vec<V> = (0..s.regs).map(|_| m.phi(head, i32t)).collect();
    let (count, rounds) = (m.phi(head, i32t), m.phi(head, i32t));
    let mut regs = joins.clone();
    let mut i = s.own.map_or(count, |own| regs[own]);
    for _ in 0..s.writes {
        let value = m.bin(head, Bin::Add, payload, i);
        for (k, r) in regs.iter_mut().enumerate() {
            let k = m.i32(k as u32);
            let is = m.cmp(head, pred::EQ, i, k);
            *r = m.select(head, is, value, *r);
        }
        if let Some(own) = s.own {
            i = regs[own];
        }
        i = m.bin(head, Bin::Add, i, step);
        if let Some(own) = s.own {
            regs[own] = i;
        }
    }
    let mut again = if s.below {
        m.cmp(head, pred::IULT, i, until)
    } else {
        let there = m.cmp(head, pred::EQ, until, i);
        m.bin(head, Bin::Xor, there, yes)
    };
    if s.ballot {
        again = m.emit_dx_op(head, "waveAllTrue", Attr::NoUnwind, i1t, 114, &[again]);
    }
    let next = m.bin(head, Bin::Add, rounds, k1);
    let bound = m.cmp(head, pred::IULT, next, most);
    let go = m.bin(head, Bin::And, again, bound);
    m.terminate(head, Term::CondBr(go, head, exit));
    for (k, &p) in joins.iter().enumerate() {
        let before = if s.own == Some(k) { start } else { k0 };
        m.set_phi(p, vec![(before, entry), (regs[k], head)]);
    }
    m.set_phi(count, vec![(start, entry), (i, head)]);
    m.set_phi(rounds, vec![(k0, entry), (next, head)]);
    (exit, regs)
}

/// [`indexed`] as a program that stores every register after it (input 4 the payload,
/// input 5 what is not known), of a stage without helper lanes.
fn indexed_program(s: &Indexed) -> Module {
    let Kit { mut m, b, writes, .. } = kit();
    let i32t = m.int(32);
    let (k0, k1) = (m.i32(0), m.i32(1));
    let payload = m.emit_dx_op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0]);
    let read = m.emit_dx_op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k1]);
    let (exit, regs) = indexed(&mut m, b, payload, read, s);
    for (k, r) in regs.into_iter().enumerate() {
        let at = m.i32(k as u32);
        m.call(exit, writes, vec![at, r]);
    }
    m.terminate(exit, Term::Ret);
    m.no_helper_lanes = true;
    m
}

/// The tests for one number in the blocks reached.
fn equals(m: &Module) -> usize {
    let reached = m.reached();
    let blocks = m.blocks.iter().enumerate().filter(|(b, _)| reached[*b]);
    blocks.flat_map(|(_, blk)| &blk.body).filter(|&&i| matches!(m.insts[i as usize].op, Op::Cmp(pred::EQ, ..))).count()
}

/// [`equals`] after the default passes, and after [`VALUES`] too.
fn equals_without_and_with(s: &Indexed, no_helper_lanes: bool) -> (usize, usize) {
    let [off, on] = [DEFAULT, DEFAULT | VALUES].map(|passes| {
        let mut m = indexed_program(s);
        m.no_helper_lanes = no_helper_lanes;
        m.optimise(passes);
        equals(&m)
    });
    (off, on)
}

#[test]
fn indexed_writes_of_a_counted_loop_name_only_the_registers_they_can_reach() {
    let inputs = [0, 0, 0, 0, 1000, 3, 0];
    for own in [None, Some(14)] {
        let s = Indexed { own, ..TWELVE };
        // Each of the six writes names two registers, one a round; and the loop's own test.
        assert_eq!(equals_without_and_with(&s, true), (16 * 6 + 1, 2 * 6 + 1), "{s:?}");
        let mut m = indexed_program(&s);
        m.optimise(DEFAULT | VALUES);
        // It still goes round.
        let reached = m.reached();
        assert!((0..m.blocks.len()).any(|b| reached[b] && matches!(m.blocks[b].term, Some(Term::CondBr(..)))));
        let stored = run(&m, &inputs);
        assert_eq!(stored, run(&indexed_program(&s), &inputs), "{s:?}");
        // Both ends of the range are written, the first register behind it is not.
        let register = |k: usize| stored[k].1[1];
        assert_eq!([register(0), register(5), register(6), register(11), register(12)], [1000, 1005, 1006, 1011, 0]);
    }
    // A loop that goes on while the index is below 12 and passes it: 0, 5, 10.
    let s = Indexed { step: 5, writes: 1, below: true, ..TWELVE };
    assert_eq!(equals_without_and_with(&s, true), (16, 3));
}

#[test]
fn indexed_writes_whose_index_could_leave_the_range_stay_whole() {
    let kept = [
        // the first index, or the last, not known
        Indexed { start: None, ..TWELVE },
        Indexed { until: None, ..TWELVE },
        // 1, 3, 5 ... never meets 12
        Indexed { start: Some(1), step: 2, writes: 1, ..TWELVE },
        // more values than are followed
        Indexed { until: Some(20), writes: 1, ..TWELVE },
    ];
    for s in kept {
        let (off, on) = equals_without_and_with(&s, true);
        assert_eq!(off, 16 * s.writes as usize + 1, "{s:?}");
        assert_eq!(on, off, "{s:?}");
    }
    // A pixel program: a helper lane is not asked, so the lanes' common answer says nothing
    // of it. Its own does.
    assert_eq!(equals_without_and_with(&TWELVE, false), (97, 97));
    assert_eq!(equals_without_and_with(&Indexed { ballot: false, ..TWELVE }, false), (97, 13));
}

/// Whether each value stored in block `b` is a constant, in order.
fn stores_constants(m: &Module, b: usize) -> Vec<bool> {
    let stores = m.blocks[b].body.iter().filter_map(|&i| match &m.insts[i as usize].op {
        Op::Call(f, args) if m.funcs[*f as usize].name == "dx.op.bufferStore.i32" => Some(args[1]),
        _ => None,
    });
    stores.map(|v| m.int_k(v).is_some()).collect()
}

/// The interpreter's wave has one lane, so what another lane can do is looked for in the
/// form. Lanes count by 2 from 0 or from 2 and are done at 4, those from 2 a round earlier.
#[test]
fn another_lane_can_end_the_loop_or_keep_it_going() {
    let made = |all: bool| {
        let Kit { mut m, b: entry, writes, .. } = kit();
        let (i1t, i32t) = (m.int(1), m.int(32));
        let (k0, k1, k2, k4) = (m.i32(0), m.i32(1), m.i32(2), m.i32(4));
        let x = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0]);
        let from_0 = m.cmp(entry, pred::EQ, x, k0);
        let start = m.select(entry, from_0, k0, k2);
        let (head, exit) = (m.new_block(), m.new_block());
        m.terminate(entry, Term::Br(head));
        // (the rounds enter as a constant, which the pass asks for)
        let (rounds, i) = (m.phi(head, i32t), m.phi(head, i32t));
        let round = m.bin(head, Bin::Add, rounds, k1);
        let below = m.cmp(head, pred::IULT, i, k4);
        let below = m.cast(head, Cast::ZExt, below, i32t);
        let next = m.bin(head, Bin::Add, i, k2);
        let left = m.cmp(head, pred::NE, next, k4);
        let (name, code) = if all { ("waveAllTrue", 114) } else { ("waveAnyTrue", 113) };
        let go = m.emit_dx_op(head, name, Attr::NoUnwind, i1t, code, &[left]);
        m.terminate(head, Term::CondBr(go, head, exit));
        m.set_phi(rounds, vec![(k0, entry), (round, head)]);
        m.set_phi(i, vec![(start, entry), (next, head)]);
        let last = m.phi(exit, i32t);
        m.set_phi(last, vec![(next, head)]);
        m.call(exit, writes, vec![k0, last]);
        m.call(exit, writes, vec![k1, below]);
        m.terminate(exit, Term::Ret);
        m.no_helper_lanes = true;
        m.optimise(VALUES);
        stores_constants(&m, exit)
    };
    // On while every lane is left: a lane from 0 leaves with 2 because one from 2 has 4. In
    // the loop both are below 4.
    assert_eq!(made(true), [false, true]);
    // On while some lane is left: a lane from 2 goes on past 4 because one from 0 has 2.
    assert_eq!(made(false), [false, false]);
}

/// Wave operations on what a counter makes the same in every round: a pixel program's helper
/// lanes take no part in them, so where only those run the answer is not that value.
#[test]
fn helper_lanes_keep_the_wave_operations_on_a_known_value() {
    for no_helper_lanes in [false, true] {
        let Kit { mut m, b: entry, writes, .. } = kit();
        let (i1t, i32t) = (m.int(1), m.int(32));
        let (k0, k1, k2, k4) = (m.i32(0), m.i32(1), m.i32(2), m.i32(4));
        let (head, inner, latch, exit) = (m.new_block(), m.new_block(), m.new_block(), m.new_block());
        m.terminate(entry, Term::Br(head));
        let i = m.phi(head, i32t);
        let (yes, no) = (m.cmp(head, pred::IULT, i, k4), m.cmp(head, pred::IUGE, i, k4));
        let zero = m.bin(head, Bin::LShr, i, k2);
        let some = m.emit_dx_op(head, "waveAnyTrue", Attr::NoUnwind, i1t, 113, &[yes]);
        let every = m.emit_dx_op(head, "waveAllTrue", Attr::NoUnwind, i1t, 114, &[no]);
        let first = m.emit_dx_op(head, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[zero]);
        m.terminate(head, Term::CondBr(some, inner, latch));
        let every = m.cast(inner, Cast::ZExt, every, i32t);
        m.call(inner, writes, vec![k0, every]);
        m.call(inner, writes, vec![k1, first]);
        m.terminate(inner, Term::Br(latch));
        let next = m.bin(latch, Bin::Add, i, k1);
        let left = m.cmp(latch, pred::NE, next, k4);
        m.terminate(latch, Term::CondBr(left, head, exit));
        m.set_phi(i, vec![(k0, entry), (next, latch)]);
        m.terminate(exit, Term::Ret);
        m.no_helper_lanes = no_helper_lanes;
        m.optimise(DEFAULT | VALUES);
        for name in ["dx.op.waveAnyTrue", "dx.op.waveAllTrue", "dx.op.waveReadLaneFirst.i32"] {
            assert_eq!(calls_reached(&m, name), usize::from(!no_helper_lanes), "{name}, no helper lanes: {no_helper_lanes}");
        }
    }
}

/// Every mixture of the above, by what is stored: indexes past the last register, loops that
/// end at once or by their bound, an index the write itself changes.
#[test]
fn indexed_writes_store_the_same_with_few_values_followed() {
    for n in 0..3 * 3 * 2 * 5 * 2 * 2 * 3usize {
        let mut rest = n;
        let mut pick = |of: usize| {
            let k = rest % of;
            rest /= of;
            k
        };
        let s = Indexed {
            start: [Some(0), Some(3), None][pick(3)],
            step: 1 + pick(3) as u32,
            writes: [1, 3][pick(2)],
            until: [Some(4), Some(12), Some(13), Some(20), None][pick(5)],
            below: pick(2) == 1,
            ballot: pick(2) == 1,
            regs: 10,
            own: [None, Some(2), Some(9)][pick(3)],
        };
        let plain = indexed_program(&s);
        let known = [0, 7, 12].map(|read| {
            let inputs = [0, 0, 0, 0, 1000, read, 0];
            (inputs, run(&plain, &inputs))
        });
        for passes in [VALUES, DEFAULT | VALUES, DEFAULT | MORE] {
            let mut m = indexed_program(&s);
            m.optimise(passes);
            for (inputs, stored) in &known {
                assert_eq!(&run(&m, inputs), stored, "{s:?}, passes {passes:#x}, read {}", inputs[5]);
            }
        }
    }
}

#[test]
fn indexed_writes_make_dxil_the_validator_takes() {
    let made = |passes: u32| {
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        s.flags |= crate::emit::shader::flags::WAVE_OPS;
        let b = s.entry;
        let (i32t, void) = (s.t.i32, s.t.void);
        let uav = s.root_uav_handle(0);
        let undef = s.m.undef(i32t);
        let (k0, k4, m1) = (s.m.i32(0), s.m.i32(4), s.m.i8(1));
        let tid = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
        let gid = s.op(b, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
        let (exit, regs) = indexed(&mut s.m, b, tid, gid, &TWELVE);
        let mut all = k0;
        for r in regs {
            all = s.m.bin(exit, Bin::Add, all, r);
        }
        s.op(exit, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, tid, undef, all, undef, undef, undef, m1, k4]);
        s.m.terminate(exit, Term::Ret);
        let was = crate::emit::TEST_SHADER_OPT.replace(Some(passes));
        let dxil = s.finish();
        crate::emit::TEST_SHADER_OPT.set(was);
        dxil
    };
    let (off, on) = (made(DEFAULT), made(DEFAULT | VALUES));
    assert!(on.len() < off.len(), "{} bytes, {} without the pass", on.len(), off.len());
    let Ok(mut v) = crate::emit::validator::Validator::load(crate::emit::validator::Validator::default_path().as_deref()) else {
        eprintln!("no dxil.dll: not validated");
        return;
    };
    for (what, mut dxil) in [("without", off), ("with", on), ("every pass", made(DEFAULT | MORE))] {
        v.validate(&mut dxil).unwrap_or_else(|e| panic!("{what}: DXIL validation failed: {e}"));
    }
}

// ---- DXIL the validator takes ----

/// A compute program of waves of 32 with something for each pass: raw reads of a root view
/// one dword at a time, a heap handle made in both arms of a branch, barriers in a row, a
/// first-lane read of a group number, a first-lane loop, the interval lookup.
fn every_pass_shader() -> Shader {
    let mut s = Shader::new(false);
    s.threads = Some([64, 1, 1]);
    s.wave_size = Some(32);
    s.flags |= crate::emit::shader::flags::WAVE_OPS;
    let b = s.entry;
    let i32t = s.t.i32;
    let res_ret = s.t.res_ret;
    let void = s.t.void;
    let srv = s.root_srv_handle(0);
    let uav = s.root_uav_handle(1);
    let undef = s.m.undef(i32t);
    let (k0, k1, k4, m1, m3, m15) = (s.m.i32(0), s.m.i32(1), s.m.i32(4), s.m.i8(1), s.m.i8(3), s.m.i8(15));
    let gid = s.op(b, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
    let tid = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    // reads of dwords 0, 4, 8 one by one
    let mut acc = k0;
    for off in [8u32, 0, 4] {
        let at = s.m.i32(off);
        let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[srv, at, undef, m1, k4]);
        let x = s.m.extract(b, r, 0);
        let x = s.m.cast(b, Cast::Bitcast, x, i32t);
        acc = s.m.bin(b, Bin::Xor, acc, x);
    }
    // a read of 4 dwords whose first 2 are used
    let k16 = s.m.i32(16);
    let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[srv, k16, undef, m15, k4]);
    for n in 0..2 {
        let x = s.m.extract(b, r, n);
        let x = s.m.cast(b, Cast::Bitcast, x, i32t);
        acc = s.m.bin(b, Bin::Xor, acc, x);
    }
    // a first-lane read of the group's number
    let g = s.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[gid]);
    acc = s.m.bin(b, Bin::Add, acc, g);
    // barriers in a row
    let k3 = s.m.i32(3);
    s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[k3]);
    s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[k3]);
    // a heap handle in both arms
    let c = s.m.cmp(b, pred::EQ, tid, k0);
    let (left, right, join) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
    s.m.terminate(b, Term::CondBr(c, left, right));
    let mut arms = Vec::new();
    for arm in [left, right] {
        let h = s.heap_handle(arm, gid, false, false, (11, 0));
        let r = s.op(arm, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h, k0, undef, m1, k4]);
        let x = s.m.extract(arm, r, 0);
        let x = s.m.cast(arm, Cast::Bitcast, x, i32t);
        s.m.terminate(arm, Term::Br(join));
        arms.push(x);
    }
    let picked = s.m.phi(join, i32t);
    s.m.set_phi(picked, vec![(arms[0], left), (arms[1], right)]);
    acc = s.m.bin(join, Bin::Add, acc, picked);
    // a first-lane loop over the lane's own number
    let hdr = s.m.new_block();
    let after = s.m.new_block();
    s.m.terminate(join, Term::Br(hdr));
    let i_phi = s.m.phi(hdr, i32t);
    let acc_phi = s.m.phi(hdr, i32t);
    let first = s.op(hdr, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[tid]);
    let mine = s.m.cmp(hdr, pred::EQ, first, tid);
    let k3 = s.m.i32(3);
    let payload = s.m.bin(hdr, Bin::Mul, tid, k3);
    let upd = s.m.select(hdr, mine, payload, acc_phi);
    let i_next = s.m.bin(hdr, Bin::Add, i_phi, k1);
    let k64 = s.m.i32(64);
    let bound = s.m.cmp(hdr, pred::IUGE, i_next, k64);
    let done = s.m.bin(hdr, Bin::Or, mine, bound);
    s.m.terminate(hdr, Term::CondBr(done, after, hdr));
    s.m.set_phi(i_phi, vec![(k0, join), (i_next, hdr)]);
    s.m.set_phi(acc_phi, vec![(k0, join), (upd, hdr)]);
    acc = s.m.bin(after, Bin::Add, acc, upd);
    // the interval lookup: records of 176 bytes, start and length at 64
    let count_r = s.op(after, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[srv, k64, undef, m1, k4]);
    let count = s.m.extract(after, count_r, 0);
    let count = s.m.cast(after, Cast::Bitcast, count, i32t);
    let (shdr, slatch, found, miss, sjoin) = (s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block());
    s.m.terminate(after, Term::Br(shdr));
    let si = s.m.phi(shdr, i32t);
    let idx = s.m.bin(shdr, Bin::Add, si, k4);
    let k176 = s.m.i32(176);
    let scaled = s.m.bin(shdr, Bin::Mul, idx, k176);
    let at = s.m.bin(shdr, Bin::Add, scaled, k64);
    let f32_ret = s.t.res_ret;
    let rec = s.op(shdr, "rawBufferLoad.f32", Attr::ReadOnly, f32_ret, 139, &[srv, at, undef, m3, k4]);
    let fs = s.m.extract(shdr, rec, 0);
    let start = s.m.cast(shdr, Cast::Bitcast, fs, i32t);
    let fl = s.m.extract(shdr, rec, 1);
    let len = s.m.cast(shdr, Cast::Bitcast, fl, i32t);
    let end = s.m.bin(shdr, Bin::Add, start, len);
    let c1 = s.m.cmp(shdr, pred::IULE, start, tid);
    let c2 = s.m.cmp(shdr, pred::IUGT, end, tid);
    let hit = s.m.bin(shdr, Bin::And, c1, c2);
    s.m.terminate(shdr, Term::CondBr(hit, found, slatch));
    let snext = s.m.bin(slatch, Bin::Add, si, k1);
    let out = s.m.cmp(slatch, pred::IUGE, snext, count);
    s.m.terminate(slatch, Term::CondBr(out, miss, shdr));
    s.m.set_phi(si, vec![(k0, after), (snext, slatch)]);
    s.m.terminate(found, Term::Br(sjoin));
    s.m.terminate(miss, Term::Br(sjoin));
    let res = s.m.phi(sjoin, i32t);
    let kneg1 = s.m.i32(u32::MAX);
    s.m.set_phi(res, vec![(idx, found), (kneg1, miss)]);
    acc = s.m.bin(sjoin, Bin::Add, acc, res);
    s.op(sjoin, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, tid, undef, acc, acc, acc, acc, m15, k4]);
    s.m.terminate(sjoin, Term::Ret);
    s
}

fn finished(passes: u32) -> Vec<u8> {
    let was = crate::emit::TEST_SHADER_OPT.replace(Some(passes));
    let dxil = every_pass_shader().finish();
    crate::emit::TEST_SHADER_OPT.set(was);
    dxil
}

#[test]
fn every_pass_on_writes_dxil_the_validator_takes() {
    let off = finished(DEFAULT);
    let on = finished(DEFAULT | MORE);
    assert_ne!(off, on, "the passes changed the program");
    let mut each = Vec::new();
    for bit in BITS.into_iter().chain([GUARDS, MORE | GUARDS]) {
        each.push((bit, finished(DEFAULT | bit)));
    }
    let Ok(mut v) = crate::emit::validator::Validator::load(crate::emit::validator::Validator::default_path().as_deref()) else {
        eprintln!("no dxil.dll: not validated");
        return;
    };
    for (what, dxil) in [("off", &off), ("every pass", &on)] {
        let mut copy = dxil.clone();
        v.validate(&mut copy).unwrap_or_else(|e| panic!("{what}: DXIL validation failed: {e}"));
    }
    for (bit, dxil) in &each {
        let mut copy = dxil.clone();
        v.validate(&mut copy).unwrap_or_else(|e| panic!("pass {bit:#x}: DXIL validation failed: {e}"));
    }
}

// ---- UAV fences ----

/// A barrier of `mode` in block `b`. (The kit comes last here and below: `k.b` and its
/// functions are read before it is borrowed.)
fn fence(b: usize, mode: u32, k: &mut Kit) {
    let (op80, mode) = (k.m.i32(80), k.m.i32(mode));
    fence_of(b, op80, mode, k);
}

fn fence_of(b: usize, op80: V, mode: V, k: &mut Kit) {
    let i32t = k.m.int(32);
    let void = k.m.void();
    let fty = k.m.func_ty(void, vec![i32t, i32t]);
    k.m.ptr(fty);
    let barrier = k.m.function("dx.op.barrier", fty, Some(Attr::NoDuplicate), false);
    k.m.call(b, barrier, vec![op80, mode]);
}

/// A call of `f` (one of the kit's functions) in block `b`.
fn touch(b: usize, f: V, k: &mut Kit) {
    let zero = k.m.i32(0);
    k.m.call(b, f, vec![zero, zero]);
}

/// Ends block `b` with a branch on a value no pass knows.
fn fork(b: usize, t: usize, f: usize, k: &mut Kit) {
    let zero = k.m.i32(0);
    let x = k.m.call(b, k.pure, vec![zero, zero]);
    let c = k.m.cmp(b, pred::EQ, x, zero);
    k.m.terminate(b, Term::CondBr(c, t, f));
}

/// The barriers' modes, block by block (`u32::MAX`: not a constant).
fn modes(m: &Module) -> Vec<u32> {
    m.blocks
        .iter()
        .flat_map(|blk| &blk.body)
        .filter(|&&i| m.is_barrier(i))
        .map(|&i| m.barrier_mode(i).unwrap_or(u32::MAX))
        .collect()
}

/// The modes after [`FENCES`] alone of the program `build` makes (which ends its own blocks).
fn fenced(build: impl Fn(&mut Kit)) -> Vec<u32> {
    let mut k = kit();
    build(&mut k);
    k.m.optimise(FENCES);
    modes(&k.m)
}

#[test]
fn a_uav_fence_stays_only_after_an_access() {
    // no access at all
    assert_eq!(fenced(|k| {
        fence(k.b, 11, k);
        k.m.terminate(k.b, Term::Ret);
    }), [9]);
    // a write after
    assert_eq!(fenced(|k| {
        fence(k.b, 11, k);
        touch(k.b, k.writes, k);
        k.m.terminate(k.b, Term::Ret);
    }), [9]);
    // a write before
    assert_eq!(fenced(|k| {
        touch(k.b, k.writes, k);
        fence(k.b, 11, k);
        k.m.terminate(k.b, Term::Ret);
    }), [11]);
    // a read before, through a view not known to be read-only: a lane may write after the
    // fence what another read before it
    assert_eq!(fenced(|k| {
        touch(k.b, k.reads, k);
        fence(k.b, 11, k);
        touch(k.b, k.writes, k);
        k.m.terminate(k.b, Term::Ret);
    }), [11]);
    // a write between two: both stay
    assert_eq!(fenced(|k| {
        fence(k.b, 11, k);
        touch(k.b, k.writes, k);
        fence(k.b, 11, k);
        k.m.terminate(k.b, Term::Ret);
    }), [11, 11]);
}

/// Without the bit, the other passes that look at barriers leave the fence.
#[test]
fn a_uav_fence_stays_without_the_bit() {
    let mut k = kit();
    fence(k.b, 11, &mut k);
    k.m.terminate(k.b, Term::Ret);
    k.m.optimise(DEAD | (MORE & !FENCES));
    assert_eq!(modes(&k.m), [11]);
}

#[test]
fn a_write_in_one_branch_keeps_the_fence_after_the_join() {
    // entry -> (left | right) -> join: `left` writes, the fence is in `join`
    let diamond = |fences: [usize; 2]| {
        fenced(move |k| {
            let (left, right, join) = (k.m.new_block(), k.m.new_block(), k.m.new_block());
            fork(k.b, left, right, k);
            touch(left, k.writes, k);
            for b in fences {
                if b != 0 {
                    fence(b, 11, k);
                }
            }
            k.m.terminate(left, Term::Br(join));
            k.m.terminate(right, Term::Br(join));
            k.m.terminate(join, Term::Ret);
        })
    };
    // (the kit's own block is 0; left, right and join are 1, 2 and 3)
    assert_eq!(diamond([3, 0]), [11], "after the join");
    assert_eq!(diamond([2, 0]), [9], "in the arm that does not write");
    assert_eq!(diamond([1, 0]), [11], "in the arm that writes");
    // Lanes that meet one at each barrier: the one that wrote needs its fence, both keep it.
    assert_eq!(diamond([1, 2]), [11, 11], "one in each arm");
}

#[test]
fn a_write_in_a_loop_reaches_the_fences_of_its_next_round() {
    // entry -> head -> latch -> (head | exit), with `fence` and `write` in the blocks named
    // (0: entry, 1: head, 2: latch, 3: exit)
    let looped = |at: usize, write: usize| {
        fenced(move |k| {
            let (head, latch, exit) = (k.m.new_block(), k.m.new_block(), k.m.new_block());
            // (in a block that holds both, the fence is first)
            fence(at, 11, k);
            touch(write, k.writes, k);
            k.m.terminate(k.b, Term::Br(head));
            k.m.terminate(head, Term::Br(latch));
            fork(latch, head, exit, k);
            k.m.terminate(exit, Term::Ret);
        })
    };
    assert_eq!(looped(1, 2), [11], "written later in the loop's body");
    assert_eq!(looped(1, 1), [11], "written after the fence in its own block");
    assert_eq!(looped(2, 1), [11], "written earlier in the loop's body");
    assert_eq!(looped(1, 0), [11], "written before the loop");
    assert_eq!(looped(3, 2), [11], "written in the loop, the fence after it");
    assert_eq!(looped(0, 2), [9], "the fence before the loop");
    assert_eq!(looped(1, 3), [9], "written after the loop");
}

/// Every way to write, and what the pass has never heard of. By-address stores are
/// `rawBufferStore` too, through a page's view.
#[test]
fn every_kind_of_write_keeps_the_fence() {
    for name in [
        "dx.op.textureStore.f32",
        "dx.op.textureStore.i32",
        "dx.op.bufferStore.f32",
        "dx.op.rawBufferStore.i32",
        "dx.op.atomicBinOp.i32",
        "dx.op.atomicBinOp.i64",
        "dx.op.atomicCompareExchange.i32",
        "dx.op.bufferUpdateCounter",
        "dx.op.neverHeardOf",
        "helper",
    ] {
        let modes = fenced(|k| {
            let i32t = k.m.int(32);
            let fty = k.m.func_ty(i32t, vec![i32t, i32t]);
            let f = k.m.function(name, fty, Some(Attr::NoUnwind), false);
            touch(k.b, f, k);
            fence(k.b, 11, k);
            k.m.terminate(k.b, Term::Ret);
        });
        assert_eq!(modes, [11], "{name}");
    }
}

/// Group memory is not a UAV; its fence (bit 3) stays in both modes.
#[test]
fn a_group_memory_write_needs_no_uav_fence() {
    assert_eq!(fenced(|k| {
        let i32t = k.m.int(32);
        let shared = k.m.global("shared", i32t, 3);
        let one = k.m.i32(1);
        k.m.store(k.b, shared, one);
        fence(k.b, 11, k);
        k.m.terminate(k.b, Term::Ret);
    }), [9]);
}

#[test]
fn barriers_of_other_modes_stay_as_they_are() {
    assert_eq!(fenced(|k| {
        for mode in [1, 2, 3, 8, 9, 10, 11] {
            fence(k.b, mode, k);
        }
        k.m.terminate(k.b, Term::Ret);
    }), [1, 2, 3, 8, 9, 10, 9]);
    // A UAV fence of another mode after a write keeps the others too; a barrier without one
    // does not.
    for (mode, first) in [(3, 11), (5, 11), (9, 9), (1, 9)] {
        assert_eq!(fenced(|k| {
            fence(k.b, 11, k);
            touch(k.b, k.writes, k);
            fence(k.b, mode, k);
            k.m.terminate(k.b, Term::Ret);
        }), [first, mode]);
    }
    // A mode that is no constant: not known, all stay.
    assert_eq!(fenced(|k| {
        fence(k.b, 11, k);
        let (zero, op80) = (k.m.i32(0), k.m.i32(80));
        let x = k.m.call(k.b, k.pure, vec![zero, zero]);
        fence_of(k.b, op80, x, k);
        k.m.terminate(k.b, Term::Ret);
    }), [11, u32::MAX]);
}

/// With [`BARRIERS`], the barrier that covers its neighbour is found first.
#[test]
fn barriers_in_a_row_are_joined_before_the_fence_goes() {
    let mut k = kit();
    for mode in [3, 11, 9] {
        fence(k.b, mode, &mut k);
    }
    k.m.terminate(k.b, Term::Ret);
    k.m.optimise(BARRIERS | FENCES);
    assert_eq!(modes(&k.m), [9]);
}

/// A compute program with a raw read, a barrier of mode 11 and a raw write; the read through
/// a read-only view or the UAV, the write before the barrier or after it.
fn fence_shader(read_uav: bool, write_first: bool) -> Shader {
    let mut s = Shader::new(false);
    s.threads = Some([64, 1, 1]);
    let b = s.entry;
    let (i32t, void, res_ret) = (s.t.i32, s.t.void, s.t.res_ret);
    let srv = s.root_srv_handle(0);
    let uav = s.root_uav_handle(1);
    let undef = s.m.undef(i32t);
    let (k0, k4, k11, m1) = (s.m.i32(0), s.m.i32(4), s.m.i32(11), s.m.i8(1));
    let tid = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let from = if read_uav { uav } else { srv };
    let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[from, k0, undef, m1, k4]);
    let x = s.m.extract(b, r, 0);
    let x = s.m.cast(b, Cast::Bitcast, x, i32t);
    let at = s.m.bin(b, Bin::Mul, tid, k4);
    let write = [uav, at, undef, x, undef, undef, undef, m1, k4];
    if write_first {
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &write);
    }
    s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[k11]);
    if !write_first {
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &write);
    }
    s.m.terminate(b, Term::Ret);
    s
}

#[test]
fn a_read_counts_unless_its_view_is_read_only() {
    for (read_uav, write_first, mode) in [(false, false, 9), (true, false, 11), (false, true, 11)] {
        let mut s = fence_shader(read_uav, write_first);
        s.m.optimise(DEFAULT | MORE);
        assert_eq!(modes(&s.m), [mode], "UAV read {read_uav}, write first {write_first}");
    }
}

/// Typed reads, by the calls and views the lowering makes: through a UAV they count, through a
/// read-only view they do not.
#[test]
fn a_typed_read_of_a_uav_keeps_the_fence() {
    // (kind 2: a 2D texture, 10: a typed buffer; 0x1000: a UAV; 0x409: four floats)
    for (texture, uav, mode) in [(true, true, 11), (true, false, 9), (false, true, 11), (false, false, 9)] {
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let (i32t, void, res_ret) = (s.t.i32, s.t.void, s.t.res_ret);
        let undef = s.m.undef(i32t);
        let (k0, k11) = (s.m.i32(0), s.m.i32(11));
        let kind = (if texture { 2 } else { 10 }) | (if uav { 0x1000 } else { 0 });
        let view = s.heap_handle(b, k0, false, false, (kind, 0x409));
        if texture {
            let mip = if uav { undef } else { k0 };
            let args = [view, mip, k0, k0, undef, undef, undef, undef];
            s.op(b, "textureLoad.f32", Attr::ReadOnly, res_ret, 66, &args);
        } else {
            s.op(b, "bufferLoad.f32", Attr::ReadOnly, res_ret, 68, &[view, k0, undef]);
        }
        s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[k11]);
        s.m.terminate(b, Term::Ret);
        s.m.optimise(FENCES);
        assert_eq!(modes(&s.m), [mode], "texture {texture}, UAV {uav}");
    }
}

/// A view that comes from a join is not looked into: a read through it counts, though both
/// sides are read-only here.
#[test]
fn a_read_through_a_view_from_a_join_keeps_the_fence() {
    let mut s = Shader::new(false);
    s.threads = Some([64, 1, 1]);
    let b = s.entry;
    let (i32t, i1t, void, res_ret, handle) = (s.t.i32, s.m.int(1), s.t.void, s.t.res_ret, s.t.handle);
    let (one, other) = (s.root_srv_handle(0), s.root_srv_handle(1));
    let undef = s.m.undef(i32t);
    let (k0, k4, k11, m1) = (s.m.i32(0), s.m.i32(4), s.m.i32(11), s.m.i8(1));
    let c = s.m.undef(i1t);
    let (left, right, join) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
    s.m.terminate(b, Term::CondBr(c, left, right));
    s.m.terminate(left, Term::Br(join));
    s.m.terminate(right, Term::Br(join));
    let view = s.m.phi(join, handle);
    s.m.set_phi(view, vec![(one, left), (other, right)]);
    s.op(join, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[view, k0, undef, m1, k4]);
    s.op(join, "barrier", Attr::NoDuplicate, void, 80, &[k11]);
    s.m.terminate(join, Term::Ret);
    s.m.optimise(FENCES);
    assert_eq!(modes(&s.m), [11]);
}

/// A block no lane comes to: its write counts nowhere, not in the block it jumps to either, its
/// own fence after the write holds back no other, and is left as it is.
#[test]
fn a_block_nothing_reaches_does_not_count() {
    assert_eq!(fenced(|k| {
        let (dead, join) = (k.m.new_block(), k.m.new_block());
        fence(k.b, 11, k);
        k.m.terminate(k.b, Term::Br(join));
        touch(dead, k.writes, k);
        fence(dead, 11, k);
        k.m.terminate(dead, Term::Br(join));
        fence(join, 11, k);
        k.m.terminate(join, Term::Ret);
    }), [9, 11, 9]);
}

/// The finished program: another one with the bit only where the fence goes, and one the
/// validator takes.
#[test]
fn a_program_without_its_uav_fence_validates() {
    let finish = |passes: u32, write_first: bool| {
        let was = crate::emit::TEST_SHADER_OPT.replace(Some(passes));
        let dxil = fence_shader(false, write_first).finish();
        crate::emit::TEST_SHADER_OPT.set(was);
        dxil
    };
    let others = DEFAULT | (MORE & !FENCES);
    assert_eq!(finish(others, true), finish(DEFAULT | MORE, true));
    let mut dxil = finish(DEFAULT | MORE, false);
    assert_ne!(finish(others, false), dxil);
    let Ok(mut v) = crate::emit::validator::Validator::load(crate::emit::validator::Validator::default_path().as_deref()) else {
        eprintln!("no dxil.dll: not validated");
        return;
    };
    v.validate(&mut dxil).unwrap_or_else(|e| panic!("DXIL validation failed: {e}"));
}

// ---- the switches ----

/// Unset, the switches add the extra passes and [`GUARDS`] to the default ones; the default
/// passes alone write something else for a program the extra passes find work in.
#[test]
fn unset_gives_the_default_passes_and_the_extra_ones() {
    let default = finished(DEFAULT);
    let was = crate::emit::TEST_SHADER_OPT.replace(None);
    let unset = every_pass_shader().finish();
    crate::emit::TEST_SHADER_OPT.set(was);
    if ["DARNER_SHADER_OPT", "DARNER_OPT_MORE", "DARNER_GUARDED_SELECTS"].iter().any(|n| std::env::var_os(n).is_some()) {
        return;
    }
    assert_eq!(finished(DEFAULT | MORE | GUARDS), unset, "the switches unset give the default passes and the extra ones");
    assert_ne!(default, unset);
}

/// `UMin(x, k)` goes where `x` cannot pass `k`, and stays where it can.
#[test]
fn a_clamp_that_never_acts_goes() {
    for (mask, stays) in [(0x7fff_ffc0u32, 0), (0x7fff_ffff, 1), (0xffff_ffff, 1)] {
        let mut k = kit();
        let (umin, limit, zero, m) = (k.m.i32(40), k.m.i32(0x7fff_ffc0), k.m.i32(0), k.m.i32(mask));
        let x = k.m.call(k.b, k.reads, vec![zero, zero]);
        let x = k.m.bin(k.b, Bin::And, x, m);
        let at = k.m.call(k.b, k.pure, vec![umin, x, limit]);
        k.m.call(k.b, k.writes, vec![at, zero]);
        k.m.terminate(k.b, Term::Ret);
        k.m.optimise(DEAD | NARROW);
        assert_eq!(calls(&k.m, k.b, "dx.op.binary.i32"), stays, "{mask:#x}");
        assert_eq!(calls(&k.m, k.b, "dx.op.bufferStore.i32"), 1);
    }
}

/// The check of a sum that cannot wrap goes, and the clamp of it; one that can wrap keeps both.
#[test]
fn a_sum_that_cannot_wrap_is_not_checked() {
    for (mask, stays) in [(12u32, 0), (u32::MAX - 1520, 0), (u32::MAX - 1519, 1), (u32::MAX, 1)] {
        let mut k = kit();
        let (umin, limit, zero, m, off) = (k.m.i32(40), k.m.i32(0x7fff_ffc0), k.m.i32(0), k.m.i32(mask), k.m.i32(1520));
        let shift = k.m.call(k.b, k.reads, vec![zero, zero]);
        let shift = k.m.bin(k.b, Bin::And, shift, m);
        let sum = k.m.bin(k.b, Bin::Add, off, shift);
        let wrapped = k.m.cmp(k.b, pred::IULT, sum, shift);
        let to = k.m.select(k.b, wrapped, off, sum);
        let at = k.m.call(k.b, k.pure, vec![umin, to, limit]);
        k.m.call(k.b, k.writes, vec![at, zero]);
        k.m.terminate(k.b, Term::Ret);
        k.m.drop_idle_wraps();
        let count = |f: fn(&Op) -> bool| k.m.blocks[k.b].body.iter().filter(|&&i| f(&k.m.insts[i as usize].op)).count();
        assert_eq!(count(|o| matches!(o, Op::Select(..))), stays, "{mask:#x}");
        assert_eq!(count(|o| matches!(o, Op::Cmp(..))), stays, "{mask:#x}");
        assert_eq!(calls(&k.m, k.b, "dx.op.binary.i32"), usize::from(mask != 12), "{mask:#x}");
        assert_eq!(calls(&k.m, k.b, "dx.op.bufferStore.i32"), 1);
    }
}

/// Reads of one view at several places: the shift's bound is made once, and nothing but it, a clamp and a sum is left of each. And the
/// form is the same number for every place and every shift below 2 GiB.
#[test]
fn reads_of_a_view_share_the_bound_of_its_shift() {
    const LIMIT: u32 = 0x7fff_ffc0;
    let edges = [0, 4, 12, 16, LIMIT - 16, LIMIT - 4, LIMIT, LIMIT + 4, 0x7fff_fff0, 0x8000_0000, 0x8000_0040, u32::MAX - 12, u32::MAX];
    for off in edges {
        for shift in edges.into_iter().filter(|&s| s < 1 << 31) {
            let sum = off.wrapping_add(shift);
            let was = if sum < shift { off } else { sum }.min(LIMIT);
            let s = shift.min(LIMIT);
            assert_eq!(off.min(LIMIT - s).wrapping_add(s), was, "{off:#x} {shift:#x}");
        }
    }
    for reads in [1usize, 5] {
        let mut k = kit();
        let (umin, limit, zero) = (k.m.i32(40), k.m.i32(LIMIT), k.m.i32(0));
        let shift = k.m.call(k.b, k.reads, vec![zero, zero]);
        for n in 0..reads as u32 {
            let place = k.m.i32(n);
            let off = k.m.call(k.b, k.reads, vec![place, zero]);
            let sum = k.m.bin(k.b, Bin::Add, off, shift);
            let wrapped = k.m.cmp(k.b, pred::IULT, sum, shift);
            let to = k.m.select(k.b, wrapped, off, sum);
            let at = k.m.call(k.b, k.pure, vec![umin, to, limit]);
            k.m.call(k.b, k.writes, vec![at, zero]);
        }
        k.m.terminate(k.b, Term::Ret);
        k.m.share_address_bounds();
        let count = |f: fn(&Op) -> bool| k.m.blocks[k.b].body.iter().filter(|&&i| f(&k.m.insts[i as usize].op)).count();
        let selects = count(|o| matches!(o, Op::Select(..)));
        let shared = usize::from(reads > 1);
        assert_eq!(selects, if shared == 1 { 0 } else { 1 });
        assert_eq!(count(|o| matches!(o, Op::Bin(Bin::Sub, ..))), shared);
        assert_eq!(count(|o| matches!(o, Op::Bin(Bin::Add, ..))), reads);
        assert_eq!(calls(&k.m, k.b, "dx.op.binary.i32"), reads + shared);
        assert_eq!(calls(&k.m, k.b, "dx.op.bufferStore.i32"), reads);
    }
}

/// `(i * 36 + 8) << 4`, plus 20: the second dword of its row, whose first byte is the shift plus
/// 16. A record of 12 bytes stands anywhere in a row, so nothing is known of it.
#[test]
fn a_records_place_in_its_row_is_known_from_its_stride() {
    let mut k = kit();
    let [zero, stride, eight, four, more, twelve] = [0u32, 36, 8, 4, 20, 12].map(|x| k.m.i32(x));
    let i = k.m.call(k.b, k.reads, vec![zero, zero]);
    let at = k.m.bin(k.b, Bin::Mul, i, stride);
    let at = k.m.bin(k.b, Bin::Add, at, eight);
    let row = k.m.bin(k.b, Bin::Shl, at, four);
    assert_eq!(k.m.row_place(row), Some((0, None)));
    let dword = k.m.bin(k.b, Bin::Add, row, more);
    assert_eq!(k.m.row_place(dword), Some((4, Some((row, 16)))));
    let packed = k.m.bin(k.b, Bin::Mul, i, twelve);
    let packed = k.m.bin(k.b, Bin::Add, packed, more);
    assert_eq!(k.m.row_place(packed), None);
    assert_eq!(k.m.row_place(i), None);
}

/// A loop over `i` whose rounds hold a branch each lane takes its own way, with a first-lane read
/// of `i` in every round and one of a value joined after the loop. `way` is what the branch does:
/// it goes round a part of the round, leaves the loop, or goes back to the top by itself.
/// Gives the reads left in the round and after the loop.
fn reads_left_of_a_light_loop(way: &str) -> (usize, usize) {
    let Kit { mut m, b: entry, reads, writes, .. } = kit();
    let i32t = m.int(32);
    let [k0, k1, k2, most] = [0u32, 1, 2, 100].map(|x| m.i32(x));
    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let [top, part, latch, exit] = [0; 4].map(|_| m.new_block());
    m.terminate(entry, Term::Br(top));
    let i = m.phi(top, i32t);
    let first = m.emit_dx_op(top, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[i]);
    m.call(top, writes, vec![first, k0]);
    // each lane's own: what it reads at its place
    let own = m.call(top, reads, vec![tid, first]);
    let mine = m.cmp(top, pred::EQ, own, k0);
    let next_part = m.bin(part, Bin::Add, i, k2);
    let next = m.bin(latch, Bin::Add, i, k1);
    let more = m.cmp(latch, pred::IULT, next, most);
    m.terminate(latch, Term::CondBr(more, top, exit));
    let mut into_top = vec![(k0, entry), (next, latch)];
    let mut into_exit = vec![(k1, latch)];
    match way {
        "round" => {
            m.terminate(top, Term::CondBr(mine, part, latch));
            m.terminate(part, Term::Br(latch));
        }
        "leave" => {
            m.terminate(top, Term::CondBr(mine, part, latch));
            m.terminate(part, Term::Br(exit));
            into_exit.push((k2, part));
        }
        "again" => {
            m.terminate(top, Term::CondBr(mine, part, latch));
            m.terminate(part, Term::Br(top));
            into_top.push((next_part, part));
        }
        _ => unreachable!(),
    }
    m.set_phi(i, into_top);
    let after = m.phi(exit, i32t);
    m.set_phi(after, into_exit);
    let last = m.emit_dx_op(exit, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[after]);
    m.call(exit, writes, vec![last, k1]);
    m.terminate(exit, Term::Ret);
    m.fold_uniform_wave_reads();
    // (a folded read stays in its block until the dead go)
    m.optimise(DEAD);
    (calls(&m, top, "dx.op.waveReadLaneFirst.i32"), calls(&m, exit, "dx.op.waveReadLaneFirst.i32"))
}

#[test]
fn a_loop_counter_is_alike_though_lanes_skip_or_leave() {
    // round a part and back together: the counter and what follows the loop are alike
    assert_eq!(reads_left_of_a_light_loop("round"), (0, 0));
    // some leave: the counter of those that stay is alike, but not which way each one left
    assert_eq!(reads_left_of_a_light_loop("leave"), (0, 1));
    // two ways back to the top with counts of their own: neither is alike (nor when each leaves)
    assert_eq!(reads_left_of_a_light_loop("again").0, 1);
}

/// A pixel program that opens places in the heaps the ways the lowering does, and what the pass for AMD's cards leaves of them: how many are read
/// of the first lane, and the bounds behind those.
fn first_lanes(pixel: bool, differs: bool) -> (usize, Vec<u64>) {
    let mut s = Shader::new(pixel);
    if !pixel {
        s.threads = Some([64, 1, 1]);
    }
    let b = s.entry;
    let (i32t, void, res_ret) = (s.t.i32, s.t.void, s.t.res_ret);
    let (undef, m1) = (s.m.undef(i32t), s.m.i8(1));
    let (k0, k4) = (s.m.i32(0), s.m.i32(4));
    let (table, out) = (s.root_srv_handle(0), s.root_uav_handle(1));
    let read = |s: &mut Shader, view: V, at: V| {
        let r = s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, res_ret, 139, &[view, at, undef, m1, k4]);
        s.m.extract(b, r, 0)
    };
    let slot = read(&mut s, table, k0);
    // (one place twice, the second time by a tighter bound; and one the code fixes)
    let other = s.m.i32(600_000);
    let tight = s.op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[slot, other]);
    for index in [slot, slot, tight, k4] {
        let view = s.heap_handle(b, index, false, differs, (11, 0));
        let got = read(&mut s, view, k0);
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[out, k0, undef, got, undef, undef, undef, m1, k4]);
    }
    s.m.terminate(b, Term::Ret);
    s.m.views_of_the_first_lane(999_999);
    let bounds = s.m.blocks[b].body.iter().filter_map(|&i| s.m.umin_limit(&s.m.insts[i as usize].op)).filter(|&(of, _)| {
        matches!(s.m.op_of(of), Some(Op::Call(f, _)) if s.m.funcs[*f as usize].name == "dx.op.waveReadLaneFirst.i32")
    });
    let bounds: Vec<u64> = bounds.map(|b| b.1).collect();
    let firsts = s.m.blocks[b].body.iter().filter(|&&i| matches!(&s.m.insts[i as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.waveReadLaneFirst.i32"));
    (firsts.count(), bounds)
}

#[test]
fn places_in_a_heap_are_read_of_the_first_lane_and_bounded_behind_that() {
    assert_eq!(first_lanes(true, false), (2, vec![999_999, 600_000]));
    // Places that differ between the lanes stay each lane's own.
    assert_eq!(first_lanes(true, true), (0, vec![]));
}
