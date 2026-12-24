//! The pack's own clean-up stage: random programs store what they did, a product's zero rule stays beside what can be infinite, and
//! mesh programs become ones of 32 threads only where no thread can tell.

use super::super::super::{Attr, Bin, Module, Op, Term, V, pred};
use super::super::more::tests::{random_program, run};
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
        s.m.cast(b, super::Cast::Bitcast, x, f32t)
    });
    let [x, y] = make(&mut s, b, read);
    let zero = s.m.f32(0);
    let p = s.m.bin(b, Bin::Mul, x, y);
    let (xz, yz) = (s.m.cmp(b, pred::OEQ, x, zero), s.m.cmp(b, pred::OEQ, y, zero));
    let z = s.m.bin(b, Bin::Or, xz, yz);
    let r = s.m.select(b, z, zero, p);
    let r = s.m.cast(b, super::Cast::Bitcast, r, i32t);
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
