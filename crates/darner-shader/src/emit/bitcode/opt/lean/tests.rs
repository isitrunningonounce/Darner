//! The pack's own clean-up stage: random programs store what they did, a product's zero rule stays beside what can be infinite, and
//! mesh programs become ones of 32 threads only where no thread can tell.

use super::super::super::{Attr, Bin, Cast, Module, Op, Term, V, pred};
use super::super::more::tests::{Kit, kit, random_program, run};
use crate::emit::shader::{Mesh, Shader};

/// The stage over programs of integers, joins and stores, alone and behind the usual passes, as the interpreter runs them.
#[test]
fn random_programs_store_what_they_did() {
    let mut changed = 0;
    for seed in 1..=600u64 {
        let plain = random_program(seed);
        let inputs: Vec<Vec<u32>> = (0..6u32)
            .map(|n| {
                let of = |i: u32| match n {
                    0 => 0,
                    1 => i,
                    2 => u32::MAX - i,
                    _ => (seed as u32 ^ n).wrapping_mul(0x9E37_79B9).rotate_left(i * 5) ^ (i << 28),
                };
                (0..7).map(of).collect()
            })
            .collect();
        for before in [0, super::super::DEFAULT, super::super::DEFAULT | super::super::MORE | super::super::GUARDS] {
            for (skips, no_helpers) in [(false, false), (true, true)] {
                let mut m = random_program(seed);
                m.set_no_helper_lanes(no_helpers);
                if before != 0 {
                    m.optimise_in(before, true);
                }
                m.single_latches();
                let was = m.write();
                m.optimise_lean(u32::MAX, skips);
                for i in &inputs {
                    assert_eq!(run(&m, i), run(&plain, i), "seed {seed}, behind {before:#x}, skips {skips}");
                }
                m.single_latches();
                changed += usize::from(m.write() != was);
            }
        }
    }
    assert!(changed > 1000, "{changed} programs changed");
}

/// `a * b` with the legacy rule as the lowering writes it, stored; the module afterwards.
fn product(make: impl Fn(&mut Shader, usize, [V; 2]) -> [V; 2]) -> (Shader, usize) {
    let mut s = Shader::new(false);
    let b = s.entry;
    let (i32t, f32t) = (s.t.i32, s.t.f32);
    let uav = s.root_uav_handle(0);
    let read = [0, 1].map(|n| {
        let n = s.m.i32(n);
        let x = s.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[n]);
        s.m.cast(b, Cast::Bitcast, x, f32t)
    });
    let [x, y] = make(&mut s, b, read);
    let zero = s.m.f32(0);
    let p = s.m.bin(b, Bin::Mul, x, y);
    let (xz, yz) = (s.m.cmp(b, pred::OEQ, x, zero), s.m.cmp(b, pred::OEQ, y, zero));
    let z = s.m.bin(b, Bin::Or, xz, yz);
    let r = s.m.select(b, z, zero, p);
    let r = s.m.cast(b, Cast::Bitcast, r, i32t);
    let (at, u, mask, align) = (s.m.i32(0), s.m.undef(i32t), s.m.i8(1), s.m.i32(4));
    let void = s.t.void;
    s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, at, u, r, u, u, u, mask, align]);
    s.m.terminate(b, Term::Ret);
    s.m.set_fast_fp(true);
    (s, b)
}

/// How many factors are compared with 0 when the stage is through.
fn compares(mut of: (Shader, usize)) -> usize {
    of.0.m.optimise_lean(u32::MAX, false);
    let m: &Module = &of.0.m;
    m.blocks[of.1].body.iter().filter(|&&i| matches!(m.insts[i as usize].op, Op::Cmp(pred::OEQ, ..))).count()
}

#[test]
fn the_zero_rule_stays_beside_a_factor_that_can_be_infinite() {
    assert_eq!(compares(product(|_, _, v| v)), 0, "two numbers read");
    let quotient = |s: &mut Shader, b: usize, [x, y]: [V; 2]| {
        let one = s.m.f32(1.0f32.to_bits());
        [x, s.m.bin(b, Bin::SDiv, one, y)]
    };
    assert_eq!(compares(product(quotient)), 1, "a quotient: the other factor alone is asked");
    let two = |s: &mut Shader, b: usize, [x, y]: [V; 2]| {
        let one = s.m.f32(1.0f32.to_bits());
        [s.m.bin(b, Bin::SDiv, one, x), s.m.bin(b, Bin::SDiv, one, y)]
    };
    assert_eq!(compares(product(two)), 2, "two quotients: both are");
}

/// A mesh program of 128 threads that writes a triangle each, with `more` in its block.
fn mesh(more: impl Fn(&mut Shader, usize, V)) -> Shader {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let b = s.entry;
    let (void, i32t) = (s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let thread = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    more(&mut s, b, thread);
    let z = s.m.i32(0);
    s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[thread, z, z, z]);
    s.m.terminate(b, Term::Ret);
    s
}

#[test]
fn a_mesh_program_whose_threads_stand_alone_goes_round_in_groups_of_32() {
    let mut s = mesh(|_, _, _| ());
    assert!(s.m.lean_fold_mesh(4, s.t.i32));
    let calls = |b: usize, code| s.m.blocks[b].body.iter().filter(|&&i| s.m.lean_code(i) == Some(code)).count();
    assert_eq!((calls(0, 168), calls(0, 96)), (1, 1), "said and asked once, before the loop");
    assert_eq!((1..s.m.blocks.len()).map(|b| calls(b, 168) + calls(b, 96)).sum::<usize>(), 0);
    assert_eq!((0..s.m.blocks.len()).map(|b| calls(b, 169)).sum::<usize>(), 1);
}

#[test]
fn a_mesh_program_whose_threads_meet_stays() {
    type More = fn(&mut Shader, usize, V);
    let cases: [(&str, More); 5] = [
        ("a barrier", |s, b, _| {
            let (void, mode) = (s.t.void, s.m.i32(9));
            s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
        }),
        ("a store", |s, b, t| {
            let (uav, z, u, mask, align) = (s.root_uav_handle(0), s.m.i32(0), s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
            let void = s.t.void;
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, z, u, t, u, u, u, mask, align]);
        }),
        ("another lane's value", |s, b, t| {
            let (i32t, z) = (s.t.i32, s.m.i32(0));
            s.op(b, "waveReadLaneAt.i32", Attr::NoUnwind, i32t, 117, &[t, z]);
        }),
        ("a sum over the wave", |s, b, t| {
            let (i32t, z) = (s.t.i32, s.m.i8(0));
            s.op(b, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[t, z, z]);
        }),
        ("the thread's place in the world", |s, b, _| {
            let (i32t, z) = (s.t.i32, s.m.i32(0));
            s.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[z]);
        }),
    ];
    for (what, more) in cases {
        let mut s = mesh(more);
        let was = s.m.write();
        assert!(!s.m.lean_fold_mesh(4, s.t.i32), "{what}");
        assert_eq!(s.m.write(), was, "{what}: nothing changed");
    }
}

/// Two dwords read, and `then` with them; every value it gives is stored.
fn with_two(then: impl Fn(&mut Module, usize, V, V) -> Vec<V>) -> Module {
    let Kit { mut m, b, writes, .. } = kit();
    let i32t = m.int(32);
    let fty = m.func_ty(i32t, vec![i32t, i32t]);
    let input = m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
    let zero = m.i32(0);
    let [x, y] = [0, 1].map(|n| {
        let n = m.i32(n);
        m.call(b, input, vec![n, zero])
    });
    for (n, v) in then(&mut m, b, x, y).into_iter().enumerate() {
        let n = m.i32(n as u32);
        m.call(b, writes, vec![n, v]);
    }
    m.terminate(b, Term::Ret);
    m
}

fn high(m: &mut Module, b: usize, x: V, y: V) -> V {
    let (i32t, i64t) = (m.int(32), m.int(64));
    let [x, y] = [x, y].map(|v| match m.lean_int_k(v) {
        Some((_, k)) => m.int_const(i64t, k as i64),
        None => m.cast(b, Cast::ZExt, v, i64t),
    });
    let p = m.bin(b, Bin::Mul, x, y);
    let by = m.int_const(i64t, 32);
    let h = m.bin(b, Bin::LShr, p, by);
    m.cast(b, Cast::Trunc, h, i32t)
}

/// `a / d` and `a % d` as the console's compiler writes them, with `minus` for `-d`.
fn console_division(m: &mut Module, b: usize, a: V, d: V, minus: V) -> Vec<V> {
    let (i32t, f32t) = (m.int(32), m.float());
    let (one, near, step) = (m.f32(1.0f32.to_bits()), m.f32(0x4F7F_FFFE), m.i32(1));
    let f = m.cast(b, Cast::UiToFp, d, f32t);
    let r = m.bin(b, Bin::SDiv, one, f);
    let r = m.bin(b, Bin::Mul, near, r);
    let n = m.cast(b, Cast::FpToUi, r, i32t);
    let error = m.bin(b, Bin::Mul, minus, n);
    let more = high(m, b, n, error);
    let e = m.bin(b, Bin::Add, n, more);
    let mut q = high(m, b, a, e);
    let p = m.bin(b, Bin::Mul, q, d);
    let mut rest = m.bin(b, Bin::Sub, a, p);
    for _ in 0..2 {
        let above = m.cmp(b, pred::IULE, d, rest);
        let (up, less) = (m.bin(b, Bin::Add, step, q), m.bin(b, Bin::Sub, rest, d));
        q = m.select(b, above, up, q);
        rest = m.select(b, above, less, rest);
    }
    vec![q, rest]
}

fn count(m: &Module, is: impl Fn(&Op) -> bool) -> usize {
    m.blocks.iter().flat_map(|b| &b.body).filter(|&&i| is(&m.insts[i as usize].op)).count()
}

const NUMBERS: [u32; 14] =
    [1, 2, 3, 7, 10, 127, 641, 65535, 65536, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, 0xFFFF_FFFE, u32::MAX];

#[test]
fn a_division_spelled_out_becomes_the_hosts_and_gives_the_same() {
    let below = |m: &mut Module, b: usize, a: V, d: V| {
        let zero = m.i32(0);
        let minus = m.bin(b, Bin::Sub, zero, d);
        console_division(m, b, a, d, minus)
    };
    // (`d = x + 1`, and `-d` as `x` with all its bits turned)
    let turned = |m: &mut Module, b: usize, a: V, x: V| {
        let (one, all) = (m.i32(1), m.i32(u32::MAX));
        let (d, minus) = (m.bin(b, Bin::Add, x, one), m.bin(b, Bin::Xor, x, all));
        console_division(m, b, a, d, minus)
    };
    type Make<'a> = &'a dyn Fn(&mut Module, usize, V, V) -> Vec<V>;
    for (what, plus, make) in [("-d", 0u32, &below as Make), ("not x", 1, &turned as Make)] {
        let was = with_two(make);
        let mut m = with_two(make);
        m.lean_divide();
        assert_eq!(count(&m, |op| matches!(op, Op::Bin(Bin::UDiv, ..))), 1, "{what}");
        assert_eq!(count(&m, |op| matches!(op, Op::Cmp(..) | Op::Select(..) | Op::Cast(..))), 0, "{what}: nothing of it is left");
        for a in NUMBERS.into_iter().chain([0]) {
            for d in NUMBERS.into_iter().filter(|d| d.checked_add(plus).is_some()) {
                assert_eq!(run(&m, &[a, d]), run(&was, &[a, d]), "{what}: {a} by {d}");
            }
        }
    }
}

#[test]
fn a_rest_nobody_wants_the_quotient_of_is_the_hosts() {
    let make = |m: &mut Module, b: usize, a: V, d: V| {
        let zero = m.i32(0);
        let minus = m.bin(b, Bin::Sub, zero, d);
        vec![console_division(m, b, a, d, minus)[1]]
    };
    let mut m = with_two(make);
    m.lean_divide();
    assert_eq!(count(&m, |op| matches!(op, Op::Bin(..))), 1);
    assert_eq!(count(&m, |op| matches!(op, Op::Bin(Bin::URem, ..))), 1);
    let was = with_two(make);
    for (a, d) in NUMBERS.into_iter().flat_map(|a| NUMBERS.map(|d| (a, d))) {
        assert_eq!(run(&m, &[a, d]), run(&was, &[a, d]), "{a} by {d}");
    }
}

#[test]
fn a_high_half_without_the_steps_stays() {
    // The nearer reciprocal alone, and the quotient taken as it is.
    let make = |m: &mut Module, b: usize, a: V, d: V| {
        let (i32t, f32t) = (m.int(32), m.float());
        let (near, zero) = (m.f32(0x4F7F_FFFE), m.i32(0));
        let f = m.cast(b, Cast::UiToFp, d, f32t);
        let r = m.bin(b, Bin::SDiv, near, f);
        let n = m.cast(b, Cast::FpToUi, r, i32t);
        let minus = m.bin(b, Bin::Sub, zero, d);
        let error = m.bin(b, Bin::Mul, minus, n);
        let more = high(m, b, n, error);
        let e = m.bin(b, Bin::Add, n, more);
        vec![high(m, b, a, e)]
    };
    let mut m = with_two(make);
    m.lean_divide();
    assert_eq!(count(&m, |op| matches!(op, Op::Bin(Bin::UDiv, ..))), 0);
}

#[test]
fn a_division_by_a_constant_is_one_only_where_it_is_exact() {
    let by = |factor: u32, shift: u32| {
        move |m: &mut Module, b: usize, a: V, _: V| {
            let (factor, shift) = (m.i32(factor), m.i32(shift));
            let h = high(m, b, a, factor);
            vec![m.bin(b, Bin::LShr, h, shift)]
        }
    };
    // 3, 5 and 10 as compilers have them; one that is wrong for large numbers; one that divides by nothing whole.
    for (factor, shift, divides) in
        [(0xAAAA_AAABu32, 1u32, true), (0xCCCC_CCCD, 2, true), (0xCCCC_CCCD, 3, true), (0x2492_4925, 1, false), (0x0012_3457, 1, false)]
    {
        let mut m = with_two(by(factor, shift));
        m.lean_divide();
        assert_eq!(count(&m, |op| matches!(op, Op::Bin(Bin::UDiv, ..))) == 1, divides, "{factor:#x} >> {shift}");
        let was = with_two(by(factor, shift));
        for a in NUMBERS {
            assert_eq!(run(&m, &[a, 0]), run(&was, &[a, 0]), "{factor:#x} >> {shift}: {a}");
        }
    }
}

#[test]
fn a_check_whether_a_sum_wrapped_is_the_larger_of_two() {
    let make = |m: &mut Module, b: usize, off: V, by: V| {
        let sum = m.bin(b, Bin::Add, off, by);
        let wrapped = m.cmp(b, pred::IULT, sum, by);
        vec![m.select(b, wrapped, off, sum)]
    };
    let mut m = with_two(make);
    m.lean_wraps_as_max();
    assert_eq!(count(&m, |op| matches!(op, Op::Cmp(..) | Op::Select(..))), 0);
    let was = with_two(make);
    for (off, by) in NUMBERS.into_iter().chain([0]).flat_map(|a| NUMBERS.map(|d| (a, d))) {
        assert_eq!(run(&m, &[off, by]), run(&was, &[off, by]), "{off} and {by}");
    }
}

#[test]
fn a_pixel_program_that_kills_or_stores_does_more_than_its_outputs() {
    let make = |more: &dyn Fn(&mut Shader, usize)| {
        let mut s = Shader::new(true);
        let b = s.entry;
        let (void, z, x) = (s.t.void, s.m.i32(0), s.m.f32(0));
        let col = s.m.i8(0);
        more(&mut s, b);
        s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &[z, z, col, x]);
        s.m.terminate(b, Term::Ret);
        s.m.lean_writes_outputs_alone()
    };
    assert!(make(&|_, _| ()));
    assert!(!make(&|s, b| {
        let (void, yes) = (s.t.void, s.m.bool(true));
        s.op(b, "discard", Attr::NoUnwind, void, 82, &[yes]);
    }));
    assert!(!make(&|s, b| {
        let (uav, z, u, mask, align) = (s.root_uav_handle(0), s.m.i32(0), s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
        let void = s.t.void;
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, z, u, z, u, u, u, mask, align]);
    }));
}

/// The pack's decode of normalized codes (`lower.rs`, `format_load`): the ends exact, all between at most one ulp from the nearest float,
/// and every code of 8 bits itself again when it is truncated back.
#[test]
fn normalized_codes_by_a_reciprocal_are_one_ulp_off_at_most() {
    for w in 2..=16u32 {
        let top = (1u32 << w) - 1;
        let part = 1.0 / top as f32;
        assert_eq!(top as f32 * part, 1.0);
        let mut lower = 0;
        for a in 0..=top {
            let q = a as f32 * part;
            let nearest = (f64::from(a) / f64::from(top)) as f32;
            assert!(q.to_bits().abs_diff(nearest.to_bits()) <= 1, "{w} bits, {a}");
            lower += u32::from((q * top as f32) as u32 != a);
        }
        match w {
            8 => assert_eq!(lower, 0),
            16 => assert_eq!(lower, 512),
            _ => {}
        }
    }
}
