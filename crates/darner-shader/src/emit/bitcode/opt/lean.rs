//! Passes for the programs of the native renderer's pack alone (`emit::lean`): what the other project's converter does beyond ours, so
//! that our programs are as short as its. Ported from Hustler by CoinTosser (GPL-3.0-or-later; most of it Vodka's by skuza): `NOTICE.md`.
//! These are not exact, unlike those of `more`: an infinity a program reads from memory is not seen, nor one that is made more
//! than some steps before the product.

use std::collections::HashMap;

use super::super::{Attr, Bin, Cast, Inst, Module, Op, Term, TypeDef, V, for_each_operand, pred};

impl Module {
    /// Proves `v >= 0.0` (possibly `+Inf`, never negative and never `NaN`).
    fn is_nonneg_not_nan(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_const(v) {
            return x.is_finite() && x >= 0.0;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Cast(Cast::UiToFp, _) => true,
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                (*a == *b && !self.can_be_non_finite(*a, next))
                    || (self.is_nonneg_not_nan(*a, next) && self.is_nonneg_not_nan(*b, next))
            }
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                self.is_nonneg_not_nan(*a, next) && self.is_nonneg_not_nan(*b, next)
            }
            Op::Select(_, t, f) => self.is_nonneg_not_nan(*t, next) && self.is_nonneg_not_nan(*f, next),
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.unary.f32", Some(7)) => true,
                    ("dx.op.unary.f32", Some(6 | 21 | 22)) => {
                        args.get(1).is_some_and(|&a| !self.can_be_non_finite(a, next))
                    }
                    ("dx.op.unary.f32", Some(24 | 25)) => {
                        args.get(1).is_some_and(|&a| self.is_nonneg_not_nan(a, next))
                    }
                    ("dx.op.binary.f32", Some(35)) => {
                        args.get(1).is_some_and(|&a| self.is_nonneg_not_nan(a, next))
                            || args.get(2).is_some_and(|&b| self.is_nonneg_not_nan(b, next))
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        if let [_, a, b, c] = args.as_slice() {
                            let prod_nonneg = (*a == *b && !self.can_be_non_finite(*a, next))
                                || (self.is_nonneg_not_nan(*a, next)
                                    && self.is_nonneg_not_nan(*b, next));
                            prod_nonneg && self.is_nonneg_not_nan(*c, next)
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Proves `v <= 0.0` (possibly `-Inf`, never positive and never `NaN`).
    fn is_nonpos_not_nan(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_const(v) {
            return x.is_finite() && x <= 0.0;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Bin(Bin::Sub, a, b)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && self.f32_const(*a) == Some(0.0) =>
            {
                self.is_nonneg_not_nan(*b, next)
            }
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                (self.f32_const(*a).is_some_and(|k| k.is_finite() && k <= 0.0)
                    && self.is_nonneg_not_nan(*b, next))
                    || (self.f32_const(*b).is_some_and(|k| k.is_finite() && k <= 0.0)
                        && self.is_nonneg_not_nan(*a, next))
            }
            Op::Select(_, t, f) => self.is_nonpos_not_nan(*t, next) && self.is_nonpos_not_nan(*f, next),
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(36) =>
            {
                args.get(1).is_some_and(|&a| self.is_nonpos_not_nan(a, next))
                    || args.get(2).is_some_and(|&b| self.is_nonpos_not_nan(b, next))
            }
            _ => false,
        }
    }

    /// Conservative guaranteed-finite interval `[lo, hi]` (`lo <= hi`, no NaN,
    /// no ±Inf) for f32 SSA value `v`.
    fn float_bounds(&self, v: V, depth: u32) -> Option<(f32, f32)> {
        if let Some(x) = self.f32_const(v) {
            return x.is_finite().then_some((x, x));
        }
        let V::Inst(idx) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[idx as usize];
        let mul_iv = |l1: f32, h1: f32, l2: f32, h2: f32| -> Option<(f32, f32)> {
            let p = [l1 * l2, l1 * h2, h1 * l2, h1 * h2];
            if !p.iter().all(|x| x.is_finite()) {
                return None;
            }
            let lo = p.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = p.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
        };
        let sq_iv = |l: f32, h: f32| -> Option<(f32, f32)> {
            let a = l * l;
            let b = h * h;
            if !a.is_finite() || !b.is_finite() {
                return None;
            }
            let lo = if l <= 0.0 && h >= 0.0 { 0.0 } else { a.min(b) };
            Some((lo, a.max(b)))
        };
        match &inst.op {
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*a, next)?;
                let (l2, h2) = self.float_bounds(*b, next)?;
                let (lo, hi) = (l1 + l2, h1 + h2);
                (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
            }
            Op::Bin(Bin::Sub, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*a, next)?;
                let (l2, h2) = self.float_bounds(*b, next)?;
                let (lo, hi) = (l1 - h2, h1 - l2);
                (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
            }
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                if a == b {
                    let (l, h) = self.float_bounds(*a, next)?;
                    sq_iv(l, h)
                } else {
                    let (l1, h1) = self.float_bounds(*a, next)?;
                    let (l2, h2) = self.float_bounds(*b, next)?;
                    mul_iv(l1, h1, l2, h2)
                }
            }
            Op::Cast(Cast::UiToFp, x) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let TypeDef::Int(bits) = self.types[self.type_of(*x).0 as usize] else {
                    return None;
                };
                let hi = if bits >= 32 { 4_294_967_296.0f32 } else { ((1u64 << bits) - 1) as f32 };
                let lo = if let V::Inst(xi) = *x
                    && let Op::Bin(Bin::Or, oa, ob) = self.insts[xi as usize].op
                    && (self.int_k(oa).is_some_and(|(_, k)| k != 0)
                        || self.int_k(ob).is_some_and(|(_, k)| k != 0))
                {
                    1.0f32
                } else {
                    0.0f32
                };
                Some((lo, hi))
            }
            Op::Cast(Cast::SiToFp, x) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let TypeDef::Int(bits) = self.types[self.type_of(*x).0 as usize] else {
                    return None;
                };
                let hi = if bits >= 32 { 2_147_483_648.0f32 } else { (1u64 << (bits - 1)) as f32 };
                Some((-hi, hi))
            }
            Op::Select(_, t, f) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*t, next)?;
                let (l2, h2) = self.float_bounds(*f, next)?;
                Some((l1.min(l2), h1.max(h2)))
            }
            Op::Phi(arms)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && !arms.is_empty()
                    && arms.len() <= 4 =>
            {
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for &(a, _) in arms {
                    let (al, ah) = self.float_bounds(a, next)?;
                    lo = lo.min(al);
                    hi = hi.max(ah);
                }
                (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.unary.f32", Some(7)) => Some((0.0, 1.0)),
                    ("dx.op.unary.f32", Some(6)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        let lo = if l <= 0.0 && h >= 0.0 { 0.0 } else { l.abs().min(h.abs()) };
                        Some((lo, l.abs().max(h.abs())))
                    }
                    ("dx.op.unary.f32", Some(12 | 13)) => {
                        let _ = self.float_bounds(*args.get(1)?, next)?;
                        Some((-1.0, 1.0))
                    }
                    ("dx.op.unary.f32", Some(21)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        if h <= 120.0 {
                            let lo = if l < -150.0 { 0.0 } else { l.exp2() };
                            let hi = h.exp2();
                            (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
                        } else {
                            None
                        }
                    }
                    ("dx.op.unary.f32", Some(24)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        (l >= 0.0).then(|| (l.sqrt(), h.sqrt()))
                    }
                    ("dx.op.binary.f32", Some(35)) => {
                        let (l1, h1) = self.float_bounds(*args.get(1)?, next)?;
                        let (l2, h2) = self.float_bounds(*args.get(2)?, next)?;
                        Some((l1.max(l2), h1.max(h2)))
                    }
                    ("dx.op.binary.f32", Some(36)) => {
                        let (l1, h1) = self.float_bounds(*args.get(1)?, next)?;
                        let (l2, h2) = self.float_bounds(*args.get(2)?, next)?;
                        Some((l1.min(l2), h1.min(h2)))
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        let [_, a, b, c] = args.as_slice() else { return None };
                        let (pl, ph) = if a == b {
                            let (l, h) = self.float_bounds(*a, next)?;
                            sq_iv(l, h)?
                        } else {
                            let (l1, h1) = self.float_bounds(*a, next)?;
                            let (l2, h2) = self.float_bounds(*b, next)?;
                            mul_iv(l1, h1, l2, h2)?
                        };
                        let (cl, ch) = self.float_bounds(*c, next)?;
                        let (lo, hi) = (pl + cl, ph + ch);
                        (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Proves float `v` is strictly positive (`>= eps > 0.0`,
    /// never `0.0`, negative, or `NaN`) for every possible input.
    fn min_positive_bound(&self, v: V, depth: u32) -> Option<f32> {
        if let Some(x) = self.f32_const(v) {
            return (x.is_finite() && x > 0.0).then_some(x);
        }
        let V::Inst(idx) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                if let Some(e) = self.min_positive_bound(*a, next)
                    && self.is_nonneg_not_nan(*b, next)
                {
                    return Some(e);
                }
                if let Some(e) = self.min_positive_bound(*b, next)
                    && self.is_nonneg_not_nan(*a, next)
                {
                    return Some(e);
                }
            }
            Op::Select(_, t, f) => {
                if let (Some(a), Some(b)) = (self.min_positive_bound(*t, next), self.min_positive_bound(*f, next)) {
                    return Some(a.min(b));
                }
            }
            Op::Phi(arms) if !arms.is_empty() && arms.len() <= 4 => {
                let mut best = f32::INFINITY;
                let mut ok = true;
                for &(a, _) in arms {
                    if let Some(e) = self.min_positive_bound(a, next) {
                        best = best.min(e);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok && best.is_finite() && best > 0.0 {
                    return Some(best);
                }
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.binary.f32", Some(35)) => {
                        let a = args.get(1).and_then(|&x| self.min_positive_bound(x, next));
                        let b = args.get(2).and_then(|&x| self.min_positive_bound(x, next));
                        match (a, b) {
                            (Some(x), Some(y)) => return Some(x.max(y)),
                            (Some(x), None) | (None, Some(x)) => return Some(x),
                            (None, None) => {}
                        }
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        if let [_, a, b, c] = args.as_slice()
                            && let Some(e) = self.min_positive_bound(*c, next)
                        {
                            let prod_nonneg = (*a == *b && !self.can_be_non_finite(*a, next))
                                || (self.is_nonneg_not_nan(*a, next)
                                    && self.is_nonneg_not_nan(*b, next));
                            if prod_nonneg {
                                return Some(e);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        self.float_bounds(v, depth).and_then(|(lo, _)| (lo > 0.0).then_some(lo))
    }

    /// Proves float `v` can never be `±0.0` (so `fcmp oeq v, 0.0` is always false).
    fn is_provably_nonzero_float(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_const(v) {
            return x.is_finite() && x != 0.0;
        }
        if self.min_positive_bound(v, depth).is_some() {
            return true;
        }
        if self.float_bounds(v, depth).is_some_and(|(lo, hi)| lo > 0.0 || hi < 0.0) {
            return true;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Select(_, t, f) => {
                self.is_provably_nonzero_float(*t, next) && self.is_provably_nonzero_float(*f, next)
            }
            Op::Bin(Bin::Sub, a, b)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && self.f32_const(*a) == Some(0.0) =>
            {
                self.is_provably_nonzero_float(*b, next)
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(36) =>
            {
                args.get(1)
                    .and_then(|&a| self.f32_const(a))
                    .is_some_and(|k| k.is_finite() && k < 0.0)
                    || args
                        .get(2)
                        .and_then(|&b| self.f32_const(b))
                        .is_some_and(|k| k.is_finite() && k < 0.0)
            }
            _ => false,
        }
    }

    /// Whether `v` may hold a non-finite float (`±Inf` or `NaN`) from a direct
    /// non-finite-producing op (`fdiv`/`v_rcp_f32`, `log2`, `rsqrt`, `exp2`, or
    /// a non-finite constant), traced up to `depth` hops through selects, phis,
    /// bitcasts, negations, and `fabs`.
    fn can_be_non_finite(&self, v: V, depth: u32) -> bool {
        match v {
            V::Const(_) => self.f32_const(v).is_some_and(|x| !x.is_finite()),
            V::Inst(idx) => {
                let inst = &self.insts[idx as usize];
                match &inst.op {
                    Op::Bin(Bin::SDiv, a, b) => {
                        if !matches!(self.types[inst.ty.0 as usize], TypeDef::Float) {
                            return false;
                        }
                        !(depth > 0
                            && !self.can_be_non_finite(*a, depth - 1)
                            && (self.min_positive_bound(*b, depth - 1).is_some()
                                || self
                                    .float_bounds(*b, depth - 1)
                                    .is_some_and(|(_, hi)| hi < 0.0)))
                    }
                    Op::Call(f, args) => {
                        let name = self.funcs[*f as usize].name.as_str();
                        if name == "dx.op.unary.f32" {
                            match args.first().and_then(|&op| self.int_value(op)) {
                                // 21 = Exp: exp2(<= 120.0) is always finite (even for -Inf).
                                Some(21) => {
                                    !(depth > 0
                                        && args.get(1).is_some_and(|&a| {
                                            self.is_nonpos_not_nan(a, depth - 1)
                                                || self
                                                    .float_bounds(a, depth - 1)
                                                    .is_some_and(|(_, hi)| hi <= 120.0)
                                        }))
                                }
                                // 23 = Log: log2(>= eps > 0) of a finite value is strictly finite.
                                Some(23) => {
                                    !(depth > 0
                                        && args.get(1).is_some_and(|&a| {
                                            !self.can_be_non_finite(a, depth - 1)
                                                && self.min_positive_bound(a, depth - 1).is_some()
                                        }))
                                }
                                // 25 = Rsqrt: rsqrt(>= eps > 0) is always finite.
                                Some(25) => {
                                    !(depth > 0
                                        && args
                                            .get(1)
                                            .and_then(|&a| self.min_positive_bound(a, depth - 1))
                                            .is_some())
                                }
                                // 6 = FAbs
                                Some(6) if depth > 0 => {
                                    args.get(1).is_some_and(|&a| self.can_be_non_finite(a, depth - 1))
                                }
                                _ => false,
                            }
                        } else {
                            false
                        }
                    }
                    Op::Bin(Bin::Sub, a, b)
                        if depth > 0
                            && matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                            && self.f32_const(*a) == Some(0.0) =>
                    {
                        self.can_be_non_finite(*b, depth - 1)
                    }
                    Op::Select(_, t, f) if depth > 0 => {
                        self.can_be_non_finite(*t, depth - 1)
                            || self.can_be_non_finite(*f, depth - 1)
                    }
                    Op::Phi(arms) if depth > 0 => {
                        arms.iter().any(|&(a, _)| self.can_be_non_finite(a, depth - 1))
                    }
                    Op::Cast(Cast::Bitcast, x) if depth > 0 => {
                        self.can_be_non_finite(*x, depth - 1)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Marks in `cone` every instruction `seeds` are computed from, through
    /// joins, and through the program's stores once a load is among them
    /// (as [`Self::strict_fp_insts`] follows its seeds).
    fn backward_cone(&self, seeds: &[V], cone: &mut [bool]) {
        let mut work: Vec<u32> = Vec::new();
        let mark = |v: V, cone: &mut [bool], work: &mut Vec<u32>| {
            if let V::Inst(idx) = v
                && !cone[idx as usize]
            {
                cone[idx as usize] = true;
                work.push(idx);
            }
        };
        for &v in seeds {
            mark(v, cone, &mut work);
        }
        let mut seeded_stores = false;
        while let Some(i) = work.pop() {
            if matches!(self.insts[i as usize].op, Op::Load(..)) && !seeded_stores {
                seeded_stores = true;
                for blk in &self.blocks {
                    for &s in &blk.body {
                        if let Op::Store(_, val) = self.insts[s as usize].op {
                            mark(val, cone, &mut work);
                        }
                    }
                }
            }
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(v, cone, &mut work);
            });
        }
    }

    /// For a float that is a number and not an infinity whatever the program
    /// reads: a power of two its magnitude does not pass.
    fn bounded(&self, v: V, depth: u32) -> Option<f32> {
        if let Some(k) = self.float_k(v) {
            return k.is_finite().then(|| k.abs().max(1e-30).log2().ceil());
        }
        let V::Inst(i) = v else { return None };
        let depth = depth.checked_sub(1)?;
        let of = |v: V| self.bounded(v, depth);
        // (A power that overflows, or might with rounding, is no bound.)
        let held = |b: f32| (b < 126.0).then_some(b);
        match &self.insts[i as usize].op {
            Op::Cast(Cast::UiToFp | Cast::SiToFp, _) => Some(32.0),
            Op::Cast(Cast::Bitcast, x) => match *x {
                V::Inst(j) => match self.insts[j as usize].op {
                    Op::Cast(Cast::Bitcast, y) if self.type_of(y) == self.type_of(v) => of(y),
                    _ => None,
                },
                _ => None,
            },
            Op::Bin(Bin::Mul, a, b) => held(of(*a)? + of(*b)?),
            Op::Bin(Bin::Add | Bin::Sub, a, b) => held(of(*a)?.max(of(*b)?) + 1.0),
            Op::Bin(Bin::SDiv, a, b)
                if matches!(self.types[self.insts[i as usize].ty.0 as usize], TypeDef::Float) =>
            {
                let eps = self.min_positive_bound(*b, depth)?;
                held(of(*a)? - eps.max(1e-30).log2().floor())
            }
            Op::Select(_, a, b) => Some(of(*a)?.max(of(*b)?)),
            Op::Phi(incoming) if !incoming.is_empty() && incoming.len() <= 4 => {
                let mut max = f32::NEG_INFINITY;
                for &(x, _) in incoming {
                    max = max.max(of(x)?);
                }
                Some(max)
            }
            Op::Call(_, args) => {
                let (_, code) = self.int_k(*args.first()?)?;
                let ng = true;
                match (code, &args[1..]) {
                    // Saturated, a fraction, a cosine or sine (of a number).
                    (7, [_]) => Some(0.0),
                    (6, [x]) => of(*x),
                    (22 | 12 | 13, [x]) => of(*x).map(|_| 0.0),
                    (21, [x]) if self.is_nonpos_not_nan(*x, depth) => Some(0.0),
                    (21, [x]) if ng => of(*x).filter(|&b| b <= 6.0).map(|_| 64.0),
                    (23, [x]) if ng => {
                        let eps = self.min_positive_bound(*x, depth)?;
                        let hi = of(*x)?;
                        let lo_mag = (-eps.max(1e-30).log2()).abs();
                        held(lo_mag.max(hi).max(1.0).log2().ceil())
                    }
                    (24, [x]) if self.is_nonneg_not_nan(*x, depth) => Some((of(*x)? * 0.5).ceil()),
                    (25, [x]) => {
                        let eps = self.min_positive_bound(*x, depth)?;
                        held((-0.5 * eps.max(1e-30).log2()).ceil())
                    }
                    (26..=29, [x]) => held(of(*x)? + 1.0),
                    (35 | 36, [a, b]) => match (of(*a), of(*b)) {
                        (Some(x), Some(y)) => Some(x.max(y)),
                        _ => {
                            if ng {
                                for &(cand, other_v) in &[(*a, *b), (*b, *a)] {
                                    if let Some(k) = self.float_k(other_v).filter(|k| k.is_finite()) {
                                        let ok = (code == 36 && self.is_nonneg_not_nan(cand, depth))
                                            || (code == 35 && self.is_nonpos_not_nan(cand, depth));
                                        if ok {
                                            return Some(k.abs().max(1e-30).log2().ceil());
                                        }
                                    }
                                }
                            }
                            let other = if code == 35 { 36 } else { 35 };
                            let (inner, k) = if self.float_k(*b).is_some() { (*a, *b) } else { (*b, *a) };
                            let k = self.float_k(k).and_then(|_| of(k))?;
                            let V::Inst(j) = inner else { return None };
                            let Op::Call(_, inner) = &self.insts[j as usize].op else { return None };
                            let (_, code) = self.int_k(*inner.first()?)?;
                            let low = inner[1..].iter().find(|x| self.float_k(**x).is_some())?;
                            (code == other).then_some(())?;
                            Some(k.max(of(*low)?))
                        }
                    },
                    (46, [a, b, c]) => held((of(*a)? + of(*b)?).max(of(*c)?) + 1.0),
                    (54, [a0, a1, b0, b1]) if ng => {
                        let m = (of(*a0)? + of(*b0)?).max(of(*a1)? + of(*b1)?);
                        held(m + 1.0)
                    }
                    (55, [a0, a1, a2, b0, b1, b2]) if ng => {
                        let m = (of(*a0)? + of(*b0)?)
                            .max(of(*a1)? + of(*b1)?)
                            .max(of(*a2)? + of(*b2)?);
                        held(m + 2.0)
                    }
                    (56, [a0, a1, a2, a3, b0, b1, b2, b3]) if ng => {
                        let m = (of(*a0)? + of(*b0)?)
                            .max(of(*a1)? + of(*b1)?)
                            .max(of(*a2)? + of(*b2)?)
                            .max(of(*a3)? + of(*b3)?);
                        held(m + 2.0)
                    }
                    (118 | 123 | 124 | 125, [x]) if ng => of(*x),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn unary_arg(&self, v: V, name: &str, opcode: i64) -> Option<V> {
        let &[code, x] = self.call_args(v, name)? else {
            return None;
        };
        (self.int_value(code) == Some(opcode)).then_some(x)
    }

    fn call_args(&self, v: V, name: &str) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        (self.funcs[*f as usize].name == name).then_some(&args[..])
    }

    fn collect_finite_square_terms(&self, v: V, terms: &mut Vec<V>, depth: u32) -> bool {
        if depth == 0 {
            return false;
        }
        if let Some(k) = self.f32_const(v) {
            return k == 0.0;
        }
        let V::Inst(idx) = v else { return false };
        match &self.insts[idx as usize].op {
            Op::Bin(Bin::Mul, a, b)
                if *a == *b
                    && matches!(self.types[self.insts[idx as usize].ty.0 as usize], TypeDef::Float)
                    && !self.can_be_non_finite(*a, 4) =>
            {
                if !terms.contains(a) {
                    terms.push(*a);
                }
                true
            }
            Op::Bin(Bin::Add, a, b)
                if matches!(self.types[self.insts[idx as usize].ty.0 as usize], TypeDef::Float) =>
            {
                self.collect_finite_square_terms(*a, terms, depth - 1)
                    && self.collect_finite_square_terms(*b, terms, depth - 1)
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.tertiary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(46) =>
            {
                let [_, a, b, c] = args.as_slice() else { return false };
                if a == b && !self.can_be_non_finite(*a, 4) {
                    if !terms.contains(a) {
                        terms.push(*a);
                    }
                    self.collect_finite_square_terms(*c, terms, depth - 1)
                } else {
                    false
                }
            }
            Op::Call(f, args)
                if matches!(
                    self.funcs[*f as usize].name.as_str(),
                    "dx.op.dot2.f32" | "dx.op.dot3.f32" | "dx.op.dot4.f32"
                ) =>
            {
                let n = (args.len().saturating_sub(1)) / 2;
                if n >= 2 && args.len() == 1 + 2 * n {
                    let mut ok = true;
                    for k in 0..n {
                        let a = args[1 + k];
                        let b = args[1 + n + k];
                        if a != b || self.can_be_non_finite(a, 4) {
                            ok = false;
                            break;
                        }
                        if !terms.contains(&a) {
                            terms.push(a);
                        }
                    }
                    ok
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn zero_when_terms_zero(&self, v: V, dot: V, terms: &[V], depth: u32) -> bool {
        if v == dot || terms.contains(&v) {
            return true;
        }
        if depth == 0 {
            return false;
        }
        let V::Inst(idx) = v else { return false };
        match &self.insts[idx as usize].op {
            Op::Bin(Bin::Sub, a, b)
                if matches!(self.types[self.insts[idx as usize].ty.0 as usize], TypeDef::Float)
                    && self.f32_const(*a) == Some(0.0) =>
            {
                self.zero_when_terms_zero(*b, dot, terms, depth - 1)
            }
            Op::Bin(Bin::Mul, a, b)
                if matches!(self.types[self.insts[idx as usize].ty.0 as usize], TypeDef::Float) =>
            {
                (self.f32_const(*a).is_some_and(f32::is_finite)
                    && self.zero_when_terms_zero(*b, dot, terms, depth - 1))
                    || (self.f32_const(*b).is_some_and(f32::is_finite)
                        && self.zero_when_terms_zero(*a, dot, terms, depth - 1))
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.unary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(6) =>
            {
                args.get(1)
                    .is_some_and(|&x| self.zero_when_terms_zero(x, dot, terms, depth - 1))
            }
            _ => false,
        }
    }

    /// The legacy rule ("0 times anything is 0") off every product but those a strict output is computed from
    /// (`Module::set_strict_outputs`): off where neither factor [`Self::can_be_non_finite`], and where one can, the other alone is
    /// compared with 0. A class test further on is no reason to keep it, nor is the sign of a zero. And `rsqrt(x)` of a sum of squares,
    /// times something that is 0 where they all are: `x` is at least the smallest normal number, so that `rsqrt(0) * 0` is 0 without
    /// the rule. Whether anything changed.
    pub(crate) fn simplify_legacy_muls(&mut self) -> bool {
        let reached = self.reached();
        let mut protected = vec![false; self.insts.len()];
        let mut seeds: Vec<V> = Vec::new();
        if !self.strict_outputs.is_empty() {
            for (b, blk) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &i in &blk.body {
                    if let Op::Call(f, args) = &self.insts[i as usize].op {
                        let name = self.funcs[*f as usize].name.as_str();
                        if (name.starts_with("dx.op.storeOutput.")
                            || name.starts_with("dx.op.storeVertexOutput."))
                            && let Some(&sig_v) = args.get(1)
                            && let Some(sig_id) = self.int_value(sig_v)
                            && u32::try_from(sig_id)
                                .ok()
                                .is_some_and(|id| self.strict_outputs.contains(&id))
                            && let Some(&val) = args.get(4)
                        {
                            seeds.push(val);
                        }
                    }
                }
            }
        }
        self.backward_cone(&seeds, &mut protected);

        let mut rsqrt_changed = false;
        let mut users_of: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        let mut cond_used: Vec<bool> = vec![false; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        users_of[u as usize].push(id);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                cond_used[u as usize] = true;
            }
        }
        let mut clamp_sites: Vec<(usize, u32, V)> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &r_id in &blk.body {
                if protected[r_id as usize] || cond_used[r_id as usize] {
                    continue;
                }
                let Some(dot) = self.unary_arg(V::Inst(r_id), "dx.op.unary.f32", 25) else {
                    continue;
                };
                if self.min_positive_bound(dot, 4).is_some() {
                    continue;
                }
                let mut terms: Vec<V> = Vec::new();
                if !self.collect_finite_square_terms(dot, &mut terms, 6) || terms.is_empty() {
                    continue;
                }
                let r_users = &users_of[r_id as usize];
                if r_users.is_empty() {
                    continue;
                }
                let mut has_mul = false;
                let all_safe = r_users.iter().all(|&uid| {
                    if protected[uid as usize] {
                        return false;
                    }
                    match self.insts[uid as usize].op {
                        Op::Bin(Bin::Mul, ma, mb) => {
                            let other = if ma == V::Inst(r_id) {
                                mb
                            } else if mb == V::Inst(r_id) {
                                ma
                            } else {
                                return false;
                            };
                            has_mul = true;
                            self.zero_when_terms_zero(other, dot, &terms, 3)
                        }
                        Op::Cmp(pred::OEQ, ca, cb) => {
                            (ca == V::Inst(r_id) && self.f32_const(cb) == Some(0.0))
                                || (cb == V::Inst(r_id) && self.f32_const(ca) == Some(0.0))
                        }
                        _ => false,
                    }
                });
                if has_mul && all_safe {
                    clamp_sites.push((b, r_id, dot));
                }
            }
        }
        if !clamp_sites.is_empty() {
            let f32t = self.float();
            let i32t = self.int(32);
            let sig = self.func_ty(f32t, vec![i32t, f32t, f32t]);
            let V::Func(f_bin) =
                self.function("dx.op.binary.f32", sig, Some(Attr::ReadNone), false)
            else {
                unreachable!()
            };
            let op_fmax = self.i32(35);
            let flt_min = self.f32(f32::MIN_POSITIVE.to_bits());
            let mut by_block: HashMap<usize, Vec<(u32, u32)>> = HashMap::new();
            for (b, r_id, dot) in clamp_sites {
                let clamp_id = self.insts.len() as u32;
                self.insts.push(Inst {
                    ty: f32t,
                    op: Op::Call(f_bin, vec![op_fmax, dot, flt_min]),
                });
                protected.push(false);
                if let Op::Call(_, ref mut args) = self.insts[r_id as usize].op {
                    args[1] = V::Inst(clamp_id);
                }
                by_block.entry(b).or_default().push((r_id, clamp_id));
                rsqrt_changed = true;
            }
            for (b, pairs) in by_block {
                let mut new_body = Vec::with_capacity(self.blocks[b].body.len() + pairs.len());
                for &id in &self.blocks[b].body {
                    for &(r_id, clamp_id) in &pairs {
                        if r_id == id {
                            new_body.push(clamp_id);
                        }
                    }
                    new_body.push(id);
                }
                self.blocks[b].body = new_body;
            }
        }

        let match_oeq_zero = |m: &Module, v: V| -> Option<V> {
            let &Op::Cmp(pred::OEQ, x, y) = m.op_of(v)? else {
                return None;
            };
            if m.f32_const(y).map(f32::to_bits) == Some(0) {
                Some(x)
            } else if m.f32_const(x).map(f32::to_bits) == Some(0) {
                Some(y)
            } else {
                None
            }
        };

        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = false;
        let mut any_repl = false;
        for b in 0..self.blocks.len() {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[pos];
                if protected[i as usize] {
                    continue;
                }
                let Op::Select(cond, zero, prod) = self.insts[i as usize].op else {
                    continue;
                };
                if self.f32_const(zero).map(f32::to_bits) != Some(0) {
                    continue;
                }
                let Some(&Op::Bin(Bin::Mul, a, b_op)) = self.op_of(prod) else {
                    continue;
                };
                let bdepth = 8;
                let a_fin = self.bounded(a, bdepth).is_some() || !self.can_be_non_finite(a, 4);
                let b_fin = self.bounded(b_op, bdepth).is_some() || !self.can_be_non_finite(b_op, 4);

                if let Some(&Op::Bin(Bin::Or, c1, c2)) = self.op_of(cond)
                    && let (Some(x1), Some(x2)) = (match_oeq_zero(self, c1), match_oeq_zero(self, c2))
                    && ((x1 == a && x2 == b_op) || (x1 == b_op && x2 == a))
                {
                    let (c_a, c_b) = if x1 == a { (c1, c2) } else { (c2, c1) };
                    if a == b_op || (a_fin && b_fin) {
                        repl[i as usize] = Some(prod);
                        any_repl = true;
                        changed = true;
                    } else if a_fin {
                        if self.is_provably_nonzero_float(a, 4) {
                            repl[i as usize] = Some(prod);
                            any_repl = true;
                        } else {
                            self.insts[i as usize].op = Op::Select(c_a, zero, prod);
                        }
                        changed = true;
                    } else if b_fin {
                        if self.is_provably_nonzero_float(b_op, 4) {
                            repl[i as usize] = Some(prod);
                            any_repl = true;
                        } else {
                            self.insts[i as usize].op = Op::Select(c_b, zero, prod);
                        }
                        changed = true;
                    }
                    continue;
                }

                if let Some(x) = match_oeq_zero(self, cond)
                    && (x == a || x == b_op)
                {
                    let other_fin = if x == a { b_fin } else { a_fin };
                    if a == b_op
                        || other_fin
                        || self.is_provably_nonzero_float(x, 4)
                    {
                        repl[i as usize] = Some(prod);
                        any_repl = true;
                        changed = true;
                    }
                }
            }
        }
        if any_repl {
            for blk in &mut self.blocks {
                blk.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
        changed || rsqrt_changed
    }
}
