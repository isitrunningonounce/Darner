//! What the console's compiler spells out and the host has in one: a whole division, and the larger of two numbers in place of a check
//! whether their sum wrapped. The ready pack of Hustler has both so.

use super::{Attr, Bin, Cast, Effect, Module, Op, V, pred};

/// A number as `sign * x + k` (mod 2^32); no `x` for a constant.
type Linear = (Option<V>, bool, u32);

impl Module {
    /// `a / d` of whole numbers without sign, as the console works it out: `m` near `2^32 / d` by a float's reciprocal, made nearer by
    /// `e = m + high(m * (-d * m))`, `high(a * e)`, and one or two steps up while the rest is not below `d`. `high(a * e)` becomes the
    /// division itself, and the steps go: the rest of an exact quotient is below `d`. Only where such a step is there.
    ///
    /// With `d = 0` the console's sequence gives `a + 1` or so, the host's division all ones; the ready pack divides without a check too.
    pub(crate) fn lean_divide(&mut self) {
        self.lean_name_dwords();
        let mut found = Vec::new();
        for i in self.body_of_all() {
            if let Some((a, d)) = self.lean_quotient(i) {
                found.push((i, a, d));
            }
        }
        // (The checks of the rest, before anything is changed.)
        let steps: Vec<u32> = self.body_of_all().into_iter().filter(|&i| self.lean_rest_check(i, &found).is_some()).collect();
        found.retain(|f| steps.iter().any(|&s| self.lean_rest_check(s, &[*f]).is_some()));
        for &(i, a, d) in &found {
            self.insts[i as usize].op = Op::Bin(Bin::UDiv, a, d);
        }
        // Each round the first step of a quotient goes, and the second is the first then.
        while !found.is_empty() {
            let mut repl = vec![None; self.insts.len()];
            let mut any = false;
            for i in self.body_of_all() {
                if let Some(above) = self.lean_rest_check(i, &found) {
                    // `above`: the check asks whether the rest is at least `d`.
                    repl[i as usize] = Some(self.bool(!above));
                    any = true;
                }
            }
            if !any {
                break;
            }
            self.lean_replace(&repl);
            let mut repl = vec![None; self.insts.len()];
            for i in self.body_of_all() {
                if let Op::Select(c, t, f) = self.insts[i as usize].op
                    && let Some((1, on)) = self.lean_int_k(c)
                {
                    repl[i as usize] = Some(if on != 0 { t } else { f });
                }
            }
            self.lean_replace(&repl);
        }
        let any = self.lean_divide_by_constants() | !found.is_empty();
        if any {
            self.lean_drop_dead();
            self.lean_rests();
            self.lean_drop_dead();
        }
    }

    /// `high(a * M) >> s` that is `a / d` for every `a` there can be: the division. (As the console's compiler divides by a constant; the
    /// host's makes its own of it.) With `M = (2^n + over) / d` and `n = 32 + s` it is, as long as `a * over` stays below `2^n`.
    fn lean_divide_by_constants(&mut self) -> bool {
        let mut any = false;
        for i in self.body_of_all() {
            let Op::Bin(Bin::LShr, high, s) = self.insts[i as usize].op else { continue };
            let Some((32, s @ 1..=31)) = self.lean_int_k(s) else { continue };
            let Some((x, y)) = self.lean_high(high) else { continue };
            for (a, m) in [(x, y), (y, x)] {
                let (Some((_, m)), None) = (self.lean_int_k(m), self.lean_int_k(a)) else { continue };
                if m < 2 || m.is_power_of_two() {
                    continue;
                }
                let whole = 1u128 << (32 + s);
                let (d, most) = (whole.div_ceil(u128::from(m)), u128::from(self.upper_bound(a, 8)));
                let over = u128::from(m) * d - whole;
                if d <= u128::from(u32::MAX) && over * most < whole {
                    let d = self.i32(d as u32);
                    self.insts[i as usize].op = Op::Bin(Bin::UDiv, a, d);
                    any = true;
                    break;
                }
            }
        }
        any
    }

    /// `a - a / d * d` as the rest of the division, where nothing else reads the quotient.
    fn lean_rests(&mut self) {
        for i in self.body_of_all() {
            let Some((a, V::Inst(product), d)) = self.lean_rest(V::Inst(i)) else { continue };
            let Op::Bin(Bin::Mul, x, y) = self.insts[product as usize].op else { continue };
            let divides = |v: V| matches!(self.lean_op_of(v), Some(&Op::Bin(Bin::UDiv, n, by)) if n == a && by == d);
            let Some(V::Inst(q)) = [x, y].into_iter().find(|&v| divides(v)) else { continue };
            if self.lean_only_reader(q) && self.lean_only_reader(product) {
                self.insts[i as usize].op = Op::Bin(Bin::URem, a, d);
            }
        }
    }

    /// Whether `i` compares the rest `a - q * d` of one of the quotients `(q, a, d)` with its `d`, and whether it asks for "at least".
    fn lean_rest_check(&self, i: u32, quotients: &[(u32, V, V)]) -> Option<bool> {
        let Op::Cmp(p, x, y) = self.insts[i as usize].op else { return None };
        // (`d` on the left)
        let (d, rest, above) = match p {
            pred::IULE => (x, y, true),
            pred::IUGE => (y, x, true),
            pred::IUGT => (x, y, false),
            pred::IULT => (y, x, false),
            _ => return None,
        };
        let (a, product, _) = self.lean_rest(rest)?;
        let &Op::Bin(Bin::Mul, x, y) = self.lean_op_of(product)? else { return None };
        quotients
            .iter()
            .any(|&(q, of, by)| of == a && by == d && [x, y].contains(&V::Inst(q)))
            .then_some(above)
    }

    /// `v` as `a - q * d`: `(a, q * d, d)`, with `q * -d` added as good. `d` is the positive factor either way; where the product is of
    /// two values, the one a division or a high half made is `q`.
    fn lean_rest(&self, v: V) -> Option<(V, V, V)> {
        let factors = |v: V| match self.lean_op_of(v) {
            Some(&Op::Bin(Bin::Mul, x, y)) if self.lean_is_quotient(x) => Some(y),
            Some(&Op::Bin(Bin::Mul, x, y)) if self.lean_is_quotient(y) => Some(x),
            _ => None,
        };
        match *self.lean_op_of(v)? {
            Op::Bin(Bin::Sub, a, p) => Some((a, p, factors(p)?)),
            // (`-d` a constant: the value `d` is looked up, not made)
            Op::Bin(Bin::Add, x, y) => [(x, y), (y, x)].into_iter().find_map(|(a, p)| {
                let (_, k) = self.lean_int_k(factors(p)?)?;
                Some((a, p, self.lean_known_i32((k as u32).wrapping_neg())?))
            }),
            _ => None,
        }
    }

    fn lean_is_quotient(&self, v: V) -> bool {
        matches!(self.lean_op_of(v), Some(Op::Bin(Bin::UDiv, ..))) || self.lean_high(v).is_some()
    }

    /// Makes the 32-bit constant of each dword a product of 64 bits has as a constant ([`Self::lean_high`] names its factors so).
    fn lean_name_dwords(&mut self) {
        for i in self.body_of_all() {
            let Op::Bin(Bin::Mul, x, y) = self.insts[i as usize].op else { continue };
            for v in [x, y] {
                if let Some((64, k)) = self.lean_int_k(v)
                    && let Ok(k) = u32::try_from(k)
                {
                    self.i32(k);
                }
            }
        }
    }

    /// The constant `k` of 32 bits, if the module has it already.
    fn lean_known_i32(&self, k: u32) -> Option<V> {
        (0..self.consts.len() as u32).map(V::Const).find(|&c| self.lean_int_k(c) == Some((32, u64::from(k))))
    }

    /// Instruction `i` as `high(a * e)` with `e` the console's nearer `2^32 / d`: `(a, d)`.
    fn lean_quotient(&self, i: u32) -> Option<(V, V)> {
        let (x, y) = self.lean_high(V::Inst(i))?;
        [(x, y), (y, x)].into_iter().find_map(|(a, e)| Some((a, self.lean_reciprocal(e)?)))
    }

    /// `d` where `e` is `m + high(m * (-d * m))` and `m` the whole part of about `2^32 / d`.
    fn lean_reciprocal(&self, e: V) -> Option<V> {
        let &Op::Bin(Bin::Add, x, y) = self.lean_op_of(e)? else { return None };
        [(x, y), (y, x)].into_iter().find_map(|(m, more)| {
            let d = self.lean_estimate(m)?;
            let (p, q) = self.lean_high(more)?;
            let error = if p == m { q } else if q == m { p } else { return None };
            let &Op::Bin(Bin::Mul, p, q) = self.lean_op_of(error)? else { return None };
            let minus = if p == m { q } else if q == m { p } else { return None };
            let ((x, up, k), (of, down, l)) = (self.lean_linear(d, 4), self.lean_linear(minus, 4));
            (x == of && up != down && k == l.wrapping_neg()).then_some(d)
        })
    }

    /// `d` where `m` is `K / d` made whole, `K` a little below 2^32 or 2^32 itself, by a float's reciprocal.
    fn lean_estimate(&self, m: V) -> Option<V> {
        let &Op::Cast(Cast::FpToUi, scaled) = self.lean_op_of(m)? else { return None };
        let mut scaled = self.lean_bare(scaled);
        // (With the multiply's rule for 0, if it is still there: no reciprocal of a whole number is 0.)
        if let Some(&Op::Select(c, zero, product)) = self.lean_op_of(scaled)
            && self.lean_f32_value(zero) == Some(0.0)
            && matches!(self.lean_op_of(c), Some(Op::Cmp(pred::OEQ, ..)))
        {
            scaled = self.lean_bare(product);
        }
        let near = |v: V| self.lean_f32_value(v).is_some_and(|k| (4_294_900_000.0..=4_294_967_296.0).contains(&k));
        let divisor = |v: V, by: &dyn Fn(V) -> bool| match self.lean_op_of(self.lean_bare(v)) {
            // (`SDiv` of floats is their division.)
            Some(&Op::Bin(Bin::SDiv, one, d)) if by(one) => match self.lean_op_of(self.lean_bare(d)) {
                Some(&Op::Cast(Cast::UiToFp, d)) => Some(d),
                _ => None,
            },
            _ => None,
        };
        let one = |v: V| self.lean_f32_value(v) == Some(1.0);
        match self.lean_op_of(scaled) {
            Some(&Op::Bin(Bin::Mul, x, y)) if near(x) => divisor(y, &one),
            Some(&Op::Bin(Bin::Mul, x, y)) if near(y) => divisor(x, &one),
            _ => divisor(scaled, &near),
        }
    }

    /// `v` without casts between bits and floats.
    fn lean_bare(&self, mut v: V) -> V {
        while let Some(&Op::Cast(Cast::Bitcast, x)) = self.lean_op_of(v) {
            v = x;
        }
        v
    }

    /// `v` as the high half of a product of two dwords.
    fn lean_high(&self, v: V) -> Option<(V, V)> {
        let &Op::Cast(Cast::Trunc, half) = self.lean_op_of(v)? else { return None };
        let &Op::Bin(Bin::LShr, product, by) = self.lean_op_of(half)? else { return None };
        let &Op::Bin(Bin::Mul, x, y) = self.lean_op_of(product)? else { return None };
        if self.lean_int_k(by) != Some((64, 32)) {
            return None;
        }
        let dword = |v: V| match self.lean_op_of(v) {
            Some(&Op::Cast(Cast::ZExt, x)) if self.lean_int_bits(self.type_of(x)) == Some(32) => Some(x),
            Some(_) => None,
            None => match self.lean_int_k(v)? {
                (64, k) => self.lean_known_i32(u32::try_from(k).ok()?),
                _ => None,
            },
        };
        Some((dword(x)?, dword(y)?))
    }

    /// `v` by the sums, differences and complements with constants it is made of, `depth` deep at most.
    fn lean_linear(&self, v: V, depth: u32) -> Linear {
        if let Some((32, k)) = self.lean_int_k(v) {
            return (None, true, k as u32);
        }
        let k = |v: V| self.lean_int_k(v).map(|(_, k)| k as u32);
        let minus = |(x, up, n): Linear| (x, !up, n.wrapping_neg());
        let more = |(x, up, n): Linear, k: u32| (x, up, n.wrapping_add(k));
        if depth > 0 {
            match self.lean_op_of(v) {
                Some(&Op::Bin(Bin::Add, x, y)) => match (k(x), k(y)) {
                    (_, Some(n)) => return more(self.lean_linear(x, depth - 1), n),
                    (Some(n), _) => return more(self.lean_linear(y, depth - 1), n),
                    _ => {}
                },
                Some(&Op::Bin(Bin::Sub, x, y)) => match (k(x), k(y)) {
                    (_, Some(n)) => return more(self.lean_linear(x, depth - 1), n.wrapping_neg()),
                    (Some(n), _) => return more(minus(self.lean_linear(y, depth - 1)), n),
                    _ => {}
                },
                // (all bits turned: `-x - 1`)
                Some(&Op::Bin(Bin::Xor, x, y)) if k(y) == Some(u32::MAX) => {
                    return more(minus(self.lean_linear(x, depth - 1)), u32::MAX);
                }
                Some(&Op::Bin(Bin::Mul, x, y)) if k(y) == Some(u32::MAX) => return minus(self.lean_linear(x, depth - 1)),
                _ => {}
            }
        }
        (Some(v), true, 0)
    }

    /// `off + by < by ? off : off + by` as `UMax(off, off + by)`: a sum that wraps is below both of its parts, one that does not is below
    /// neither. For the reads of a raw view whose address keeps its own check (`lower.rs` `shifted`); last, as the passes that take the
    /// check off or share it know it by the select.
    pub(crate) fn lean_wraps_as_max(&mut self) {
        let mut any = false;
        for b in 0..self.blocks.len() {
            for at in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[at];
                let Some((off, sum)) = self.lean_wrap_check(i) else { continue };
                let i32t = self.int(32);
                // (Made at the block's end, and its call put where the select was.)
                let V::Inst(made) = self.emit_dx_op(b, "binary.i32", Attr::ReadNone, i32t, 39, &[off, sum]) else { continue };
                self.blocks[b].body.pop();
                self.insts[i as usize].op = self.insts[made as usize].op.clone();
                any = true;
            }
        }
        if any {
            self.lean_drop_dead();
        }
    }

    /// `(off, sum)` where instruction `i` takes `off` if `sum = off + by` wrapped and `sum` if not.
    fn lean_wrap_check(&self, i: u32) -> Option<(V, V)> {
        let inst = &self.insts[i as usize];
        let Op::Select(c, t, f) = inst.op else { return None };
        if self.lean_int_bits(inst.ty) != Some(32) {
            return None;
        }
        let &Op::Cmp(p, x, y) = self.lean_op_of(c)? else { return None };
        let (sum, part, wrapped) = match p {
            pred::IULT => (x, y, true),
            pred::IUGT => (y, x, true),
            pred::IUGE => (x, y, false),
            pred::IULE => (y, x, false),
            _ => return None,
        };
        let (off, other) = if wrapped { (t, f) } else { (f, t) };
        let &Op::Bin(Bin::Add, p, q) = self.lean_op_of(sum)? else { return None };
        (other == sum && (off == p || off == q) && (part == p || part == q)).then_some((off, sum))
    }

    /// Whether all the program does to the world is to write its outputs: no discard, store, atomic or barrier.
    pub(crate) fn lean_writes_outputs_alone(&self) -> bool {
        let (effects, reached) = (self.lean_effects(), self.lean_reached());
        (0..self.blocks.len()).filter(|&b| reached[b]).flat_map(|b| &self.blocks[b].body).all(|&i| match &self.insts[i as usize].op {
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => false,
            Op::Call(f, _) => {
                self.lean_class(&effects, i) != Effect::Writes || self.funcs[*f as usize].name.starts_with("dx.op.storeOutput")
            }
            _ => true,
        })
    }

    /// The instructions of every block, joins left out.
    fn body_of_all(&self) -> Vec<u32> {
        self.blocks.iter().flat_map(|b| b.body.iter().copied()).collect()
    }

    /// Puts `repl` in place of what it names, and takes those instructions out.
    fn lean_replace(&mut self, repl: &[Option<V>]) {
        for b in &mut self.blocks {
            b.body.retain(|&i| repl[i as usize].is_none());
        }
        self.rewrite_values(repl);
    }
}
