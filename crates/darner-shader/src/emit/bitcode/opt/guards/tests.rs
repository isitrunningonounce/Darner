//! [`super::super::GUARDS`]: the selects it takes out and those it must leave. What programs
//! compute with it is checked over random ones in `more/tests.rs`
//! (`every_extra_pass_leaves_what_random_programs_store`).

use super::super::super::{Attr, Bin, Cast, Module, Op, Term, V, pred};
use super::super::{DEAD, DEFAULT, GUARDS};

/// `main` with its entry block and calls of each kind.
struct Kit {
    m: Module,
    b: usize,
    input: V,
    read: V,
    write: V,
    wave: V,
}

fn kit() -> Kit {
    let mut m = Module::default();
    let i32t = m.int(32);
    let void = m.void();
    let fty = m.func_ty(i32t, vec![i32t, i32t]);
    m.ptr(fty);
    let input = m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
    let read = m.function("dx.op.bufferLoad.i32", fty, Some(Attr::ReadOnly), false);
    let write = m.function("dx.op.bufferStore.i32", fty, Some(Attr::NoUnwind), false);
    let wave = m.function("dx.op.waveReadLaneFirst.i32", fty, Some(Attr::NoUnwind), false);
    let main_ty = m.func_ty(void, vec![]);
    m.ptr(main_ty);
    m.function("main", main_ty, None, true);
    let b = m.new_block();
    Kit { m, b, input, read, write, wave }
}

impl Kit {
    /// An i32 the program is given.
    fn value(&mut self, n: u32) -> V {
        let (n, zero) = (self.m.i32(n), self.m.i32(0));
        self.m.call(self.b, self.input, vec![n, zero])
    }

    /// A condition of its own on an input, in block `b`.
    fn guard(&mut self, b: usize, n: u32) -> V {
        let x = self.value(n);
        let zero = self.m.i32(0);
        self.m.cmp(b, pred::NE, x, zero)
    }

    fn store(&mut self, b: usize, v: V) {
        let zero = self.m.i32(0);
        self.m.call(b, self.write, vec![zero, v]);
    }
}

/// Whether instruction `v` is still in a block.
fn there(m: &Module, v: V) -> bool {
    let V::Inst(i) = v else { panic!("an instruction") };
    m.blocks.iter().any(|b| b.body.contains(&i))
}

/// The operands of the arithmetic or select `v`.
fn operands(m: &Module, v: V) -> Vec<V> {
    let V::Inst(i) = v else { panic!("an instruction") };
    let mut out = Vec::new();
    super::for_each_operand(&m.insts[i as usize].op, |x| out.push(x));
    out
}

#[test]
fn a_write_read_only_under_its_guard_is_the_new_value() {
    let build = || {
        let mut k = kit();
        let b = k.b;
        let (x, old, z) = (k.value(1), k.value(2), k.value(3));
        let g = k.guard(b, 4);
        let v = k.m.select(b, g, x, old);
        let sum = k.m.bin(b, Bin::Add, v, z);
        let r = k.m.select(b, g, sum, z);
        k.store(b, r);
        k.m.terminate(b, Term::Ret);
        (k.m, [x, z, v, sum, r])
    };
    let (mut m, [x, z, v, sum, r]) = build();
    assert!(m.drop_guarded_selects());
    assert!(!there(&m, v) && there(&m, r));
    assert_eq!(operands(&m, sum), [x, z]);
    assert!(!m.drop_guarded_selects(), "nothing left to do");
    // By its bit alone.
    let (mut off, [_, _, v, ..]) = build();
    off.optimise_in(DEFAULT, false);
    assert!(there(&off, v));
    let (mut on, [_, _, v, ..]) = build();
    on.optimise_in(DEFAULT | GUARDS, false);
    assert!(!there(&on, v));
}

#[test]
fn a_write_read_only_under_the_opposite_guard_is_the_old_value() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let yes = k.m.bool(true);
    let not = k.m.bin(b, Bin::Xor, g, yes);
    let v = k.m.select(b, g, x, old);
    let sum = k.m.bin(b, Bin::Add, v, z);
    let r = k.m.select(b, not, sum, z);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    assert!(k.m.drop_guarded_selects());
    assert!(!there(&k.m, v));
    assert_eq!(operands(&k.m, sum), [old, z]);
}

#[test]
fn a_value_used_on_both_sides_stays() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let v = k.m.select(b, g, x, old);
    let sum = k.m.bin(b, Bin::Add, v, z);
    let product = k.m.bin(b, Bin::Mul, v, z);
    let r = k.m.select(b, g, sum, product);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    assert!(!k.m.drop_guarded_selects());
    assert!(there(&k.m, v));
}

/// Two uses under two guards, both of which hold only where the value's own does.
#[test]
fn guards_that_share_the_condition_agree_on_it() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let (exec, p, q) = (k.guard(b, 4), k.guard(b, 5), k.guard(b, 6));
    let v = k.m.select(b, exec, x, old);
    let sum = k.m.bin(b, Bin::Add, v, z);
    let product = k.m.bin(b, Bin::Mul, v, z);
    let gp = k.m.bin(b, Bin::And, exec, p);
    let gq = k.m.bin(b, Bin::And, exec, q);
    let r1 = k.m.select(b, gp, sum, z);
    let r2 = k.m.select(b, gq, product, z);
    k.store(b, r1);
    k.store(b, r2);
    k.m.terminate(b, Term::Ret);
    assert!(k.m.drop_guarded_selects());
    assert!(!there(&k.m, v) && there(&k.m, r1) && there(&k.m, r2));
}

/// What nothing reads asks for nothing, and takes nothing from what is read.
#[test]
fn an_unread_select_changes_nothing_for_the_values_it_reads() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let v = k.m.select(b, g, x, old);
    let unread = k.m.select(b, g, v, z);
    k.store(b, v);
    k.m.terminate(b, Term::Ret);
    assert!(!k.m.drop_guarded_selects());
    assert_eq!(operands(&k.m, v), [g, x, old]);
    assert_eq!(operands(&k.m, unread), [g, v, z]);
}

/// A loop of one block: `v = select(g, x + round, old)` with `g` made each round. Its exit
/// stores `v` itself, or `v` under `g` (the last round's of both), or under another guard.
#[test]
fn a_use_after_a_loop_has_the_last_rounds_guard_alone() {
    #[derive(Clone, Copy, PartialEq)]
    enum After {
        Plain,
        SameGuard,
        OtherGuard,
    }
    for after in [After::Plain, After::SameGuard, After::OtherGuard] {
        let mut k = kit();
        let i32t = k.m.int(32);
        let (x, old, z) = (k.value(1), k.value(2), k.value(3));
        let other = k.guard(k.b, 4);
        let (head, exit) = (k.m.new_block(), k.m.new_block());
        k.m.terminate(k.b, Term::Br(head));
        let round = k.m.phi(head, i32t);
        let (zero, one, four) = (k.m.i32(0), k.m.i32(1), k.m.i32(4));
        let g = k.m.cmp(head, pred::IULT, round, x);
        let new = k.m.bin(head, Bin::Add, x, round);
        let v = k.m.select(head, g, new, old);
        let next = k.m.bin(head, Bin::Add, round, one);
        let more = k.m.cmp(head, pred::IULT, next, four);
        k.m.set_phi(round, vec![(zero, k.b), (next, head)]);
        k.m.terminate(head, Term::CondBr(more, head, exit));
        let stored = match after {
            After::Plain => v,
            After::SameGuard => k.m.select(exit, g, v, z),
            After::OtherGuard => k.m.select(exit, other, v, z),
        };
        k.store(exit, stored);
        k.m.terminate(exit, Term::Ret);
        let removed = k.m.drop_guarded_selects();
        assert_eq!(removed, after == After::SameGuard);
        assert_eq!(there(&k.m, v), !removed);
    }
}

/// A load's result read only under the guard says nothing of its address: the load runs.
/// One in a block behind the guard runs only there.
#[test]
fn a_load_address_has_the_conditions_of_its_block_alone() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let at = k.m.select(b, g, x, old);
    let zero = k.m.i32(0);
    let loaded = k.m.call(b, k.read, vec![at, zero]);
    let r = k.m.select(b, g, loaded, z);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    assert!(!k.m.drop_guarded_selects());
    assert!(there(&k.m, at));

    let (m, at, loaded, x) = behind_a_branch(|k| k.read);
    assert!(!there(&m, at));
    assert_eq!(operands(&m, loaded)[0], x);
}

/// `at = select(g, x, old)`, then `if g { store(call(at)) }`, after the pass: the module,
/// `at`, the call and `x`.
fn behind_a_branch(call: impl Fn(&Kit) -> V) -> (Module, V, V, V) {
    let mut k = kit();
    let b = k.b;
    let (x, old) = (k.value(1), k.value(2));
    let g = k.guard(b, 4);
    let at = k.m.select(b, g, x, old);
    let (then, end) = (k.m.new_block(), k.m.new_block());
    k.m.terminate(b, Term::CondBr(g, then, end));
    let zero = k.m.i32(0);
    let f = call(&k);
    let result = k.m.call(then, f, vec![at, zero]);
    k.store(then, result);
    k.m.terminate(then, Term::Br(end));
    k.m.terminate(end, Term::Ret);
    k.m.drop_guarded_selects();
    (k.m, at, result, x)
}

/// Other lanes read it: wanted whatever this lane does, behind a branch too.
#[test]
fn a_wave_operand_is_always_wanted() {
    let mut k = kit();
    let b = k.b;
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let v = k.m.select(b, g, x, old);
    let zero = k.m.i32(0);
    let first = k.m.call(b, k.wave, vec![v, zero]);
    let r = k.m.select(b, g, first, z);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    assert!(!k.m.drop_guarded_selects());
    assert!(there(&k.m, v));

    let (m, v, _, _) = behind_a_branch(|k| k.wave);
    assert!(there(&m, v));
}

/// So is what the operand is computed from behind the branch; what a load's address is
/// computed from has the branch's condition.
#[test]
fn what_a_wave_operand_is_computed_from_is_always_wanted() {
    for (wave, goes) in [(true, false), (false, true)] {
        let mut k = kit();
        let b = k.b;
        let (x, old) = (k.value(1), k.value(2));
        let g = k.guard(b, 4);
        let v = k.m.select(b, g, x, old);
        let (then, end) = (k.m.new_block(), k.m.new_block());
        k.m.terminate(b, Term::CondBr(g, then, end));
        let (zero, one) = (k.m.i32(0), k.m.i32(1));
        let next = k.m.bin(then, Bin::Add, v, one);
        let f = if wave { k.wave } else { k.read };
        let result = k.m.call(then, f, vec![next, zero]);
        k.store(then, result);
        k.m.terminate(then, Term::Br(end));
        k.m.terminate(end, Term::Ret);
        assert_eq!(k.m.drop_guarded_selects(), goes);
        assert_eq!(there(&k.m, v), !goes);
    }
}

/// A derivative (`dx.op.unary.f32` 83) is of the neighbours' values too; a square root (24)
/// is of the lane's own.
#[test]
fn a_derivatives_operand_is_always_wanted() {
    for (code, goes) in [(83, false), (24, true)] {
        let mut k = kit();
        let b = k.b;
        let (i32t, f32t) = (k.m.int(32), k.m.float());
        let fty = k.m.func_ty(f32t, vec![i32t, f32t]);
        k.m.ptr(fty);
        let unary = k.m.function("dx.op.unary.f32", fty, Some(Attr::ReadNone), false);
        let (x, old, z) = (k.value(1), k.value(2), k.value(3));
        let g = k.guard(b, 4);
        let v = k.m.select(b, g, x, old);
        let float = k.m.cast(b, Cast::Bitcast, v, f32t);
        let code = k.m.i32(code);
        let made = k.m.call(b, unary, vec![code, float]);
        let bits = k.m.cast(b, Cast::Bitcast, made, i32t);
        let r = k.m.select(b, g, bits, z);
        k.store(b, r);
        k.m.terminate(b, Term::Ret);
        assert_eq!(k.m.drop_guarded_selects(), goes);
        assert_eq!(there(&k.m, v), !goes);
    }
}

/// `n / select(d != 0, d, 1)` read only where `d != 0`: the 1 is what keeps the division
/// from faulting in the other lanes.
#[test]
fn a_guarded_divisor_stays() {
    let mut k = kit();
    let b = k.b;
    let (n, d) = (k.value(1), k.value(2));
    let (zero, one, ones) = (k.m.i32(0), k.m.i32(1), k.m.i32(u32::MAX));
    let g = k.m.cmp(b, pred::NE, d, zero);
    let by = k.m.select(b, g, d, one);
    let q = k.m.bin(b, Bin::UDiv, n, by);
    let r = k.m.select(b, g, q, ones);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    assert!(!k.m.drop_guarded_selects());
    assert_eq!(operands(&k.m, q), [n, by]);
}

/// A loop whose `v = select(g, new, old)` goes round in a join, read there under `g` before
/// `v` is made: that `g` is the next round's, or (`kept_guard`) the last round's, which goes
/// round in a join of its own. `v` is also read under `g` in its own round.
fn rounds(kept_guard: bool, carried: bool) -> (Module, V) {
    let mut k = kit();
    let (i32t, i1t) = (k.m.int(32), k.m.int(1));
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let (head, exit) = (k.m.new_block(), k.m.new_block());
    k.m.terminate(k.b, Term::Br(head));
    let round = k.m.phi(head, i32t);
    let last = k.m.phi(head, i32t);
    let last_g = k.m.phi(head, i1t);
    let (zero, one, four, no) = (k.m.i32(0), k.m.i32(1), k.m.i32(4), k.m.bool(false));
    let g = k.m.cmp(head, pred::EQ, round, x);
    let before = k.m.select(head, if kept_guard { last_g } else { g }, last, z);
    k.store(head, before);
    let new = k.m.bin(head, Bin::Add, x, round);
    let v = k.m.select(head, g, new, old);
    let product = k.m.bin(head, Bin::Mul, v, x);
    let now = k.m.select(head, g, product, z);
    k.store(head, now);
    let next = k.m.bin(head, Bin::Add, round, one);
    let more = k.m.cmp(head, pred::IULT, next, four);
    k.m.set_phi(round, vec![(zero, k.b), (next, head)]);
    k.m.set_phi(last, vec![(old, k.b), (if carried { v } else { x }, head)]);
    k.m.set_phi(last_g, vec![(no, k.b), (g, head)]);
    k.m.terminate(head, Term::CondBr(more, head, exit));
    k.m.terminate(exit, Term::Ret);
    (k.m, v)
}

#[test]
fn a_loop_headers_join_always_wants_its_operands() {
    for kept_guard in [false, true] {
        let (mut m, v) = rounds(kept_guard, true);
        assert!(!m.drop_guarded_selects());
        assert!(there(&m, v));
    }
}

/// The guard made again each round is this round's for what is read in this round, and is
/// not taken for the one before.
#[test]
fn a_guard_made_again_each_round_counts_for_its_own_round() {
    let (mut m, v) = rounds(false, false);
    assert!(m.drop_guarded_selects(), "read in its own round alone");
    assert!(!there(&m, v));
    let (mut m, v) = rounds(false, true);
    assert!(!m.drop_guarded_selects(), "read in the next round too, under that round's guard");
    assert!(there(&m, v));
}

/// A join that is no loop's: read under a guard made above it, its operands are too; and a
/// value it takes over the edge a branch leads to has that side of the branch.
#[test]
fn a_forward_join_passes_its_guard_and_its_edges() {
    // if p { v = select(g, x, old) }; r = select(g, join, z)
    let mut k = kit();
    let i32t = k.m.int(32);
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let (g, p) = (k.guard(k.b, 4), k.guard(k.b, 5));
    let (then, join) = (k.m.new_block(), k.m.new_block());
    k.m.terminate(k.b, Term::CondBr(p, then, join));
    let v = k.m.select(then, g, x, old);
    k.m.terminate(then, Term::Br(join));
    let both = k.m.phi(join, i32t);
    k.m.set_phi(both, vec![(v, then), (old, k.b)]);
    let r = k.m.select(join, g, both, z);
    k.store(join, r);
    k.m.terminate(join, Term::Ret);
    assert!(k.m.drop_guarded_selects());
    assert!(!there(&k.m, v));
    assert_eq!(operands(&k.m, both), [x, old]);

    // v = select(g, x, old); if g { goto join(v) } else { goto join(z) }
    let mut k = kit();
    let (x, old, z) = (k.value(1), k.value(2), k.value(3));
    let i32t = k.m.int(32);
    let g = k.guard(k.b, 4);
    let v = k.m.select(k.b, g, x, old);
    let (other, join) = (k.m.new_block(), k.m.new_block());
    k.m.terminate(k.b, Term::CondBr(g, join, other));
    k.m.terminate(other, Term::Br(join));
    let both = k.m.phi(join, i32t);
    k.m.set_phi(both, vec![(v, k.b), (z, other)]);
    k.store(join, both);
    k.m.terminate(join, Term::Ret);
    assert!(k.m.drop_guarded_selects());
    assert!(!there(&k.m, v));
    assert_eq!(operands(&k.m, both), [x, z]);
}

/// What the gone select alone read goes with it, under [`DEAD`].
#[test]
fn the_unread_side_goes_too() {
    let mut k = kit();
    let b = k.b;
    let (x, y, z) = (k.value(1), k.value(2), k.value(3));
    let g = k.guard(b, 4);
    let old = k.m.bin(b, Bin::Mul, y, z);
    let v = k.m.select(b, g, x, old);
    let sum = k.m.bin(b, Bin::Add, v, z);
    let r = k.m.select(b, g, sum, z);
    k.store(b, r);
    k.m.terminate(b, Term::Ret);
    k.m.optimise_in(DEAD | GUARDS, false);
    assert!(!there(&k.m, v) && !there(&k.m, old) && there(&k.m, r));
    let selects = k.m.blocks[b].body.iter().filter(|&&i| matches!(k.m.insts[i as usize].op, Op::Select(..)));
    assert_eq!(selects.count(), 1);
}
