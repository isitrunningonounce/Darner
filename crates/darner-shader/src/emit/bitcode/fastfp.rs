//! `DARNER_FAST_FP` (`emit::fast_fp`): which f32 binary operations the writer gives LLVM's
//! `fast` flags. Everything but: what the position, depth, render-target and viewport index,
//! clip and cull outputs are computed from (a pass that tests depth for equality needs the
//! same bits every time), what a NaN or infinity test reads, quotients, and sums and
//! products of a value that may be an infinity (`log2(0) * 0.25` into `exp2` is 0 by
//! design). Credits: `NOTICE.md`.
//!
//! With the switch off nothing here runs: the module is written as before.

use super::{Bin, Module, Op, TypeDef, V, for_each_operand, pred};

/// DXIL semantic kinds whose outputs' cones stay strict: position (3), render-target and
/// viewport array index (4, 5), clip and cull distance (6, 7), depth,
/// depth less-equal and greater-equal (17 to 19).
pub(crate) fn strict_kind(kind: u32) -> bool {
    matches!(kind, 3..=7 | 17..=19)
}

/// Puts the instruction `v` is made by in `strict` and in `work`, once.
fn mark(v: V, strict: &mut [bool], work: &mut Vec<u32>) {
    if let V::Inst(idx) = v
        && !strict[idx as usize]
    {
        strict[idx as usize] = true;
        work.push(idx);
    }
}

impl Module {
    /// `DARNER_FAST_FP`: `fast` on the f32 binary operations outside
    /// [`Self::strict_fp_insts`] when the module is written.
    pub fn set_fast_fp(&mut self, on: bool) {
        self.fast_fp = on;
    }

    /// The output signature ids whose backward cone stays strict ([`strict_kind`]).
    pub fn set_strict_outputs(&mut self, ids: Vec<u32>) {
        self.strict_outputs = ids;
    }

    /// The value of an f32 constant; `None` for anything else.
    fn f32_const(&self, v: V) -> Option<f32> {
        match v {
            V::Const(i) => match self.consts[i as usize].1 {
                super::Const::Float(bits) if matches!(self.types[self.consts[i as usize].0.0 as usize], TypeDef::Float) => {
                    Some(f32::from_bits(bits))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn is_float(&self, i: u32) -> bool {
        matches!(self.types[self.insts[i as usize].ty.0 as usize], TypeDef::Float)
    }

    /// Whether `v` may be an infinity or NaN by what makes it: a float quotient, `exp2`,
    /// `log2` or `rsqrt` (`dx.op.unary.f32` 21, 23, 25), or a constant that is no finite
    /// number; through `fabs`, negation (`0 - x`), selects, phis and bit casts, `depth` steps
    /// deep. (`log2(0) * 0.25` into `exp2` is 0 by design.)
    pub(crate) fn may_be_non_finite(&self, v: V, depth: u32) -> bool {
        match v {
            V::Const(_) => self.f32_const(v).is_some_and(|x| !x.is_finite()),
            V::Inst(idx) => {
                let inst = &self.insts[idx as usize];
                match &inst.op {
                    Op::Bin(Bin::SDiv, _, _) => self.is_float(idx),
                    Op::Call(f, args) => {
                        if self.funcs[*f as usize].name != "dx.op.unary.f32" {
                            return false;
                        }
                        match args.first().and_then(|&op| self.int_value(op)) {
                            Some(21 | 23 | 25) => true,
                            Some(6) if depth > 0 => args.get(1).is_some_and(|&a| self.may_be_non_finite(a, depth - 1)),
                            _ => false,
                        }
                    }
                    Op::Bin(Bin::Sub, a, b) if depth > 0 && self.is_float(idx) && self.f32_const(*a) == Some(0.0) => {
                        self.may_be_non_finite(*b, depth - 1)
                    }
                    Op::Select(_, t, f) if depth > 0 => {
                        self.may_be_non_finite(*t, depth - 1) || self.may_be_non_finite(*f, depth - 1)
                    }
                    Op::Phi(arms) if depth > 0 => arms.iter().any(|&(a, _)| self.may_be_non_finite(a, depth - 1)),
                    Op::Cast(super::Cast::Bitcast, x) if depth > 0 => self.may_be_non_finite(*x, depth - 1),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The instructions whose f32 binary operations stay strict (no `fast`), by index:
    /// - the backward cone of every output store to [`Self::set_strict_outputs`]'s ids,
    ///   through groupshared memory (one load in the cone takes every store's value in);
    /// - the backward cone of `isSpecialFloat` and of `fcmp ord`/`uno`, so no NaN or
    ///   infinity test is folded away;
    /// - float quotients, and float sums, differences and products of an operand that
    ///   [`Self::may_be_non_finite`] (three steps).
    pub(super) fn strict_fp_insts(&self) -> Vec<bool> {
        self.strict_cones(Vec::new(), false)
    }

    /// [`Self::strict_fp_insts`], with the backward cones of `more` too. With `end_at_clamp` a
    /// cone ends at a clamp to 0..1 (`saturate`), the clamp itself in it: its result is always
    /// finite (0 for a NaN), so no infinity or NaN from before it reaches a test after it. (Its
    /// value may still differ: a 0 times an infinity read from memory, which nothing here sees,
    /// is a NaN without the rule, so 0 after the clamp. Programs without a class test take that
    /// for every product.)
    fn strict_cones(&self, more: Vec<V>, end_at_clamp: bool) -> Vec<bool> {
        let mut strict = vec![false; self.insts.len()];
        let mut work: Vec<u32> = Vec::new();
        // Strict by themselves, what they are computed from not: set last, for a cone that
        // comes to one goes on through it.
        let mut own: Vec<u32> = Vec::new();
        let mut has_stores = false;
        for blk in &self.blocks {
            for &i in &blk.body {
                let inst = &self.insts[i as usize];
                match &inst.op {
                    Op::Store(..) => has_stores = true,
                    Op::Bin(Bin::SDiv, _, _) if self.is_float(i) => own.push(i),
                    Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, a, b)
                        if self.is_float(i) && (self.may_be_non_finite(*a, 2) || self.may_be_non_finite(*b, 2)) =>
                    {
                        own.push(i);
                    }
                    Op::Cmp(p, a, b) if matches!(*p, pred::ORD | pred::UNO) => {
                        mark(*a, &mut strict, &mut work);
                        mark(*b, &mut strict, &mut work);
                    }
                    Op::Call(f, args) => {
                        let name = self.funcs[*f as usize].name.as_str();
                        if !self.strict_outputs.is_empty()
                            && (name.starts_with("dx.op.storeOutput.") || name.starts_with("dx.op.storeVertexOutput."))
                            && let Some(&sig) = args.get(1)
                            && let Some(id) = self.int_value(sig)
                            && u32::try_from(id).is_ok_and(|id| self.strict_outputs.contains(&id))
                            && let Some(&val) = args.get(4)
                        {
                            mark(val, &mut strict, &mut work);
                        } else if name.starts_with("dx.op.isSpecialFloat.")
                            && let Some(&val) = args.get(1)
                        {
                            mark(val, &mut strict, &mut work);
                        }
                    }
                    _ => {}
                }
            }
        }
        for v in more {
            mark(v, &mut strict, &mut work);
        }
        self.close_cone(&mut strict, work, has_stores, end_at_clamp);
        for i in own {
            strict[i as usize] = true;
        }
        strict
    }

    /// Adds what the instructions of `work`, marked in `strict` already, are computed from,
    /// through groupshared memory where the program stores to any (`has_stores`); nothing a
    /// clamp to 0..1 is computed from with `end_at_clamp`.
    fn close_cone(&self, strict: &mut [bool], mut work: Vec<u32>, has_stores: bool, end_at_clamp: bool) {
        let mut seeded_lds = false;
        while let Some(i) = work.pop() {
            if end_at_clamp && self.is_clamp(i) {
                continue;
            }
            if matches!(self.insts[i as usize].op, Op::Load(..)) && has_stores && !seeded_lds {
                seeded_lds = true;
                for blk in &self.blocks {
                    for &s in &blk.body {
                        if let Op::Store(_, val) = self.insts[s as usize].op {
                            mark(val, strict, &mut work);
                        }
                    }
                }
            }
            for_each_operand(&self.insts[i as usize].op, |v| mark(v, strict, &mut work));
        }
    }

    /// Whether instruction `i` is `dx.op.unary.f32` 7, the clamp to 0..1.
    fn is_clamp(&self, i: u32) -> bool {
        matches!(&self.insts[i as usize].op, Op::Call(f, args)
            if self.funcs[*f as usize].name == "dx.op.unary.f32" && args.first().and_then(|&op| self.int_value(op)) == Some(7))
    }

    /// `select` is a legacy product with its rule: `0` where a factor is 0, else the product
    /// ([`Self::relax_products`]).
    pub(crate) fn note_product(&mut self, select: V) {
        if let V::Inst(i) = select {
            self.products.push(i);
        }
    }

    /// `v` is what a float class test of the program reads.
    pub(crate) fn note_class_input(&mut self, v: V) {
        self.class_inputs.push(v);
    }

    /// `DARNER_CLASS_CONE` (`emit::class_cone`), before any clean-up pass: takes the rule off
    /// each noted legacy product that no class test, NaN test or strict output is computed from,
    /// as `legacy_mul` does itself in a program without a class test: the plain product where
    /// neither factor may be infinite ([`Self::may_be_non_finite`]). Where one alone may be, the
    /// product can differ only if the other is 0: that one is compared, or nothing when it is a
    /// constant that is not 0. (Vodka 0.8.1's `relax_class_products` and one-sided products.)
    pub(crate) fn relax_products(&mut self) {
        let noted = std::mem::take(&mut self.products);
        let inputs = std::mem::take(&mut self.class_inputs);
        if noted.is_empty() {
            return;
        }
        // (a clamp ends a cone: one test of `1 / saturate(x)` in a loop otherwise kept the rule of
        // most of the loop)
        let strict = self.strict_cones(inputs, true);
        let mut repl = vec![None; self.insts.len()];
        let mut any = false;
        for i in noted {
            if strict[i as usize] {
                continue;
            }
            let Op::Select(cond, zero, V::Inst(p)) = self.insts[i as usize].op else { continue };
            let Op::Bin(Bin::Mul, a, b) = self.insts[p as usize].op else { continue };
            if self.f32_const(zero).map(f32::to_bits) != Some(0) {
                continue;
            }
            let finite = match (self.may_be_non_finite(a, 3), self.may_be_non_finite(b, 3)) {
                (false, false) => None,
                (false, true) => Some(a),
                (true, false) => Some(b),
                (true, true) => continue,
            };
            match finite {
                Some(f) if self.f32_const(f).is_none_or(|k| k == 0.0) => {
                    // The compare of that factor is one of the two there.
                    let V::Inst(z) = cond else { continue };
                    let Op::Bin(Bin::Or, x, y) = self.insts[z as usize].op else { continue };
                    let of = |v: V| match v {
                        V::Inst(k) => matches!(self.insts[k as usize].op, Op::Cmp(pred::OEQ, l, _) if l == f),
                        _ => false,
                    };
                    let one = if of(x) { x } else if of(y) { y } else { continue };
                    self.insts[i as usize].op = Op::Select(one, zero, V::Inst(p));
                }
                _ => {
                    repl[i as usize] = Some(V::Inst(p));
                    any = true;
                }
            }
        }
        if any {
            for b in &mut self.blocks {
                b.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
    }

    /// Whether instruction `i` (a binary operation) is written with `fast`: an f32 add,
    /// subtraction, product or quotient, not in `strict`, and no negation (`0 - x`, a
    /// sign-bit flip that must stay exact).
    pub(super) fn fast_bin(&self, i: u32, strict: &[bool]) -> bool {
        let Op::Bin(op, a, _) = self.insts[i as usize].op else { return false };
        matches!(op, Bin::Add | Bin::Sub | Bin::Mul | Bin::SDiv)
            && self.is_float(i)
            && !strict[i as usize]
            && !(op == Bin::Sub && self.f32_const(a) == Some(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Module, V, pred};
    use super::Bin;

    /// A module with a float input `x` (a load) in block 0.
    fn module() -> (Module, usize, V) {
        let mut m = Module::default();
        let b = m.new_block();
        let f32t = m.float();
        let g = m.global("x", f32t, 3);
        let x = m.load(b, g);
        (m, b, x)
    }

    fn index(v: V) -> usize {
        match v {
            V::Inst(i) => i as usize,
            _ => panic!("not an instruction"),
        }
    }

    #[test]
    fn plain_arithmetic_is_fast_and_negation_is_not() {
        let (mut m, b, x) = module();
        let two = m.f32(2f32.to_bits());
        let zero = m.f32(0);
        let mul = m.bin(b, Bin::Mul, x, two);
        let add = m.bin(b, Bin::Add, mul, x);
        let neg = m.bin(b, Bin::Sub, zero, add);
        let strict = m.strict_fp_insts();
        assert!(m.fast_bin(index(mul) as u32, &strict));
        assert!(m.fast_bin(index(add) as u32, &strict));
        assert!(!m.fast_bin(index(neg) as u32, &strict));
    }

    #[test]
    fn quotients_and_arithmetic_on_possible_infinities_stay_strict() {
        let (mut m, b, x) = module();
        let one = m.f32(1f32.to_bits());
        let div = m.bin(b, Bin::SDiv, one, x);
        let after = m.bin(b, Bin::Mul, div, x);
        let f32t = m.float();
        let i32t = m.int(32);
        let fty = m.func_ty(f32t, vec![i32t, f32t]);
        let log = m.function("dx.op.unary.f32", fty, Some(Attr::ReadNone), false);
        let op = m.i32(23);
        let l = m.call(b, log, vec![op, x]);
        let quarter = m.f32(0.25f32.to_bits());
        let scaled = m.bin(b, Bin::Mul, l, quarter);
        let other = m.bin(b, Bin::Mul, x, quarter);
        let strict = m.strict_fp_insts();
        for v in [div, after, scaled] {
            assert!(strict[index(v)]);
        }
        assert!(!strict[index(other)]);
    }

    #[test]
    fn a_nan_test_keeps_its_cone() {
        let (mut m, b, x) = module();
        let two = m.f32(2f32.to_bits());
        let y = m.bin(b, Bin::Mul, x, two);
        let z = m.bin(b, Bin::Add, y, two);
        let _ = m.cmp(b, pred::UNO, z, z);
        let w = m.bin(b, Bin::Add, x, two);
        let strict = m.strict_fp_insts();
        assert!(strict[index(y)] && strict[index(z)]);
        assert!(!strict[index(w)]);
    }

    #[test]
    fn only_the_strict_outputs_cone_stays_strict() {
        let (mut m, b, x) = module();
        let two = m.f32(2f32.to_bits());
        let pos = m.bin(b, Bin::Mul, x, two);
        let colour = m.bin(b, Bin::Add, x, two);
        let void = m.void();
        let (i32t, i8t, f32t) = (m.int(32), m.int(8), m.float());
        let fty = m.func_ty(void, vec![i32t, i32t, i32t, i8t, f32t]);
        let store = m.function("dx.op.storeOutput.f32", fty, Some(Attr::NoUnwind), false);
        let (op, row, col) = (m.i32(5), m.i32(0), m.i8(0));
        for (sig, v) in [(0, pos), (1, colour)] {
            let sig = m.i32(sig);
            m.call(b, store, vec![op, sig, row, col, v]);
        }
        m.set_strict_outputs(vec![0]);
        let strict = m.strict_fp_insts();
        assert!(strict[index(pos)]);
        assert!(!strict[index(colour)]);
    }

    /// A legacy product with its rule, as `legacy_mul` writes it.
    fn legacy(m: &mut Module, b: usize, x: V, y: V) -> V {
        let zero = m.f32(0);
        let p = m.bin(b, Bin::Mul, x, y);
        let (xz, yz) = (m.cmp(b, pred::OEQ, x, zero), m.cmp(b, pred::OEQ, y, zero));
        let z = m.bin(b, Bin::Or, xz, yz);
        let r = m.select(b, z, zero, p);
        m.note_product(r);
        r
    }

    #[test]
    fn a_class_test_keeps_the_rule_behind_a_quotient() {
        let (mut m, b, x) = module();
        let (f32t, i32t) = (m.float(), m.int(32));
        let g = m.global("y", f32t, 3);
        let y = m.load(b, g);
        let one = m.f32(1f32.to_bits());
        let product = legacy(&mut m, b, x, y);
        let turned = m.bin(b, Bin::SDiv, one, product);
        let bits = m.cast(b, super::super::Cast::Bitcast, turned, i32t);
        m.note_class_input(bits);
        m.relax_products();
        assert!(m.blocks[b].body.contains(&(index(product) as u32)));
    }

    #[test]
    fn a_class_test_after_a_clamp_keeps_nothing_before_it() {
        use super::Op;
        let (mut m, b, x) = module();
        let (f32t, i32t) = (m.float(), m.int(32));
        let fty = m.func_ty(f32t, vec![i32t, f32t]);
        let unary = m.function("dx.op.unary.f32", fty, Some(Attr::ReadNone), false);
        let g = m.global("y", f32t, 3);
        let y = m.load(b, g);
        let one = m.f32(1f32.to_bits());
        let (clamp, abs) = (m.i32(7), m.i32(6));
        let before = legacy(&mut m, b, x, y);
        let clamped = m.call(b, unary, vec![clamp, before]);
        let turned = m.bin(b, Bin::SDiv, one, clamped);
        // One between the clamp and the test, and one another function (not a clamp) leads to.
        let after = legacy(&mut m, b, clamped, y);
        let through = legacy(&mut m, b, y, x);
        let size = m.call(b, unary, vec![abs, through]);
        for v in [turned, after, size] {
            let bits = m.cast(b, super::super::Cast::Bitcast, v, i32t);
            m.note_class_input(bits);
        }
        m.relax_products();
        assert!(matches!(m.insts[index(clamped)].op, Op::Call(_, ref a) if a[1] != before), "no rule before the clamp");
        assert!(matches!(m.insts[index(size)].op, Op::Call(_, ref a) if a[1] == through), "the rule before the test");
        assert!(m.blocks[b].body.contains(&(index(after) as u32)), "the rule between clamp and test");
        // Only that walk ends there: the quotient after it is strict as ever.
        assert!(m.strict_fp_insts()[index(turned)]);
    }

    #[test]
    fn a_class_test_keeps_the_rule_of_what_it_reads_alone() {
        use super::Op;
        let (mut m, b, x) = module();
        let (f32t, i32t) = (m.float(), m.int(32));
        let g = m.global("y", f32t, 3);
        let y = m.load(b, g);
        let one = m.f32(1f32.to_bits());
        let tested = legacy(&mut m, b, x, y);
        let free = legacy(&mut m, b, y, x);
        let sum = m.bin(b, Bin::Add, tested, one);
        let bits = m.cast(b, super::super::Cast::Bitcast, sum, i32t);
        m.note_class_input(bits);
        // One factor that may be infinite, by a variable and by a constant that is not 0.
        let q = m.bin(b, Bin::SDiv, one, x);
        let half = legacy(&mut m, b, q, y);
        let three = m.f32(3f32.to_bits());
        let scaled = legacy(&mut m, b, q, three);
        let both = legacy(&mut m, b, q, q);
        let uses: Vec<V> = [free, half, scaled, both].iter().map(|&v| m.bin(b, Bin::Add, v, one)).collect();
        m.relax_products();
        let read = |v: V| match m.insts[index(v)].op {
            Op::Bin(Bin::Add, V::Inst(i), _) => &m.insts[i as usize].op,
            _ => panic!("not the sum"),
        };
        let compares = |op: &Op| match op {
            Op::Bin(Bin::Mul, ..) => 0,
            Op::Select(V::Inst(z), ..) => match m.insts[*z as usize].op {
                Op::Cmp(..) => 1,
                _ => 2,
            },
            _ => panic!("no product"),
        };
        assert_eq!(compares(read(sum)), 2, "read by the class test");
        assert_eq!(uses.iter().map(|&u| compares(read(u))).collect::<Vec<_>>(), [0, 1, 0, 2]);
    }

    #[test]
    fn the_strict_kinds() {
        let kinds: Vec<u32> = (0..32).filter(|&k| super::strict_kind(k)).collect();
        assert_eq!(kinds, [3, 4, 5, 6, 7, 17, 18, 19]);
    }
}
