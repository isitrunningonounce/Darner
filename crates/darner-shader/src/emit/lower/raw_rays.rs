//! The raw forms of four programs of the title's reflections, for a denoiser that takes each frame's rays as they are
//! ([`with_raw_rays`]):
//!
//! - The three passes that begin rays ([`PASSES`]) take their two random numbers from a table, by the pixel's place in a tile of
//!   128 and the frame; so neighbours' numbers go together and come back after a few frames. The raw form takes them from a hash
//!   of the pixel, the try and the frame, and reads no table.
//! - The pass that leaves rays out for a budget ([`CULL`]) keeps all of them.
//!
//! Outside [`with_raw_rays`] nothing here is reached. In it a program that is not laid out as named here is refused, never half changed.
//! Everything read is the title's own: the forms want nothing of the host.
//!
//! Ported from larp-more-better v0.8.1 and VODKA, whose raw reflections are by Beer (GPL-3.0-or-later).

use super::*;

const OPAQUE: u64 = 0xfd83_93c7_f4e0_e3da;
const CULL: u64 = 0x03e3_e267_83a5_799b;

/// Where a pass that begins rays has what the raw form needs, by the offset of the instruction in the title's code.
struct Pass {
    hash: u64,
    /// What reads the title's frame counter, and the register it reads it in.
    frame: (usize, u8),
    /// A scalar load of the constants that hold [`RENDERED`].
    constants: usize,
    /// The load of the two numbers from the table.
    table: usize,
    /// Their conversions, the first number's first.
    numbers: [usize; 2],
}

const PASSES: [Pass; 3] = [
    Pass { hash: OPAQUE, frame: (0x19dc, 56), constants: 0x1960, table: 0x1aac, numbers: [0x1abc, 0x1ab8] },
    Pass { hash: 0x0494_59e0_c78e_0d50, frame: (0x654, 4), constants: 0x5c8, table: 0x6dc, numbers: [0x6e8, 0x6ec] },
    Pass { hash: 0x1127_6d0c_8bbe_180a, frame: (0x7b0, 26), constants: 0x74c, table: 0x80c, numbers: [0x818, 0x81c] },
];

/// The byte of the title's constants with the number of frames it has drawn.
const RENDERED: i32 = 0x308;
/// In the opaque pass: a load that reads the pixel in `v[10:11]`, and what counts the tries in `s15`.
const PIXEL: usize = 0x328;
const TRY: usize = 0x1a90;
/// In [`CULL`]: the compare that leaves rays out, and what reads the layer in `s6` (0 opaque, 1 glass, 2 water).
const KEPT: usize = 0xa4c;
const LAYER: usize = 0x38;

thread_local! {
    static RAW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the raw forms of the programs [`has_raw_rays`] names.
pub fn with_raw_rays<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            RAW.set(self.0);
        }
    }
    let _back = Back(RAW.replace(true));
    f()
}

/// Whether program `hash` has a raw form here.
pub fn has_raw_rays(hash: u64) -> bool {
    hash == CULL || PASSES.iter().any(|p| p.hash == hash)
}

/// What is to be changed in the program that is translated, and what of it was met.
#[derive(Default)]
pub(super) struct Raw {
    /// 0: nothing.
    hash: u64,
    met: u8,
}

impl Raw {
    pub(super) fn of_now() -> Raw {
        let hash = crate::emit::by_hash::current_hash();
        Raw { hash: if RAW.get() && has_raw_rays(hash) { hash } else { 0 }, met: 0 }
    }

    /// An error where one of the places was not met.
    pub(super) fn whole(&self) -> Result<(), Stop> {
        let all = match self.hash {
            0 => 0,
            CULL => 1,
            _ => 3,
        };
        if self.met == all { Ok(()) } else { Err(unsupported(0, "a raw ray's place that is not there")) }
    }
}

impl Lower<'_> {
    fn raw_inst(&self, at: usize) -> Option<&Inst> {
        self.x.p.blocks.iter().flat_map(|b| &b.insts).find(|i| i.machine.offset == at)
    }

    /// What the instruction at `at` reads in `reg`.
    fn raw_read(&mut self, at: usize, reg: Reg) -> Result<V, Why> {
        let value = self.raw_inst(at).and_then(|i| i.read(reg)).ok_or("a raw ray's operand")?;
        self.i32_of(value)
    }

    /// The dword at `byte` of the constants the scalar load at `at` reads.
    fn raw_constant(&mut self, at: usize, byte: i32) -> Result<V, Why> {
        let blocks = &self.x.p.blocks;
        let site = blocks.iter().enumerate().find_map(|(b, block)| Some((b, block.insts.iter().position(|i| i.machine.offset == at)?)));
        let (b, i) = site.ok_or("a raw ray's constants")?;
        let mut load = blocks[b].insts[i].clone();
        let Fields::Smem { offset, .. } = &mut load.fields else { return Err("a raw ray's constants") };
        *offset = byte;
        let before = self.taken.replace(Vec::new());
        let done = self.smem(&load, (b, i));
        let taken = std::mem::replace(&mut self.taken, before).unwrap_or_default();
        done?;
        // (However many it loads there: the first is the one.)
        taken.first().copied().ok_or("a raw ray's constants")
    }

    /// Two numbers that are another ray's for every other ray of water: the table's word and place, and the thread. (The passes of water
    /// name no pixel where they take the numbers.)
    fn raw_ray_of_water(&mut self, inst: &Inst, table: usize) -> Result<(V, V), Why> {
        let vector = |reads: &[(Reg, Value)]| reads.iter().find(|r| matches!(r.0, Reg::V(_))).copied();
        let load = self.raw_inst(table).filter(|i| i.name() == "buffer_load_format_x").ok_or("the table of water's rays")?;
        let word = vector(&inst.reads).filter(|r| load.writes.contains(r)).ok_or("the word of water's rays")?.1;
        let index = vector(&load.reads).ok_or("the place of water's rays")?.1;
        let (word, index) = (self.i32_of(word)?, self.i32_of(index)?);
        let Val::I32(group) = self.compute_id("groupId.i32", 94, 0) else { return Err("the group of water's rays") };
        let (e, i32t) = (self.s.entry, self.s.t.i32);
        let thread = self.s.op(e, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
        let c = self.cur;
        let m = &mut self.s.m;
        let (golden, eight) = (m.i32(0x9e37_79b9), m.i32(8));
        let x = m.bin(c, Bin::Mul, word, golden);
        let x = m.bin(c, Bin::Add, x, index);
        let y = m.bin(c, Bin::Shl, group, eight);
        Ok((x, m.bin(c, Bin::Add, y, thread)))
    }

    /// One of a ray's two numbers. The title makes `(b + 0.5) / 256` of the byte `b`; it gets `256 u - 0.5`, so that it has `u`, from
    /// 0 up to 1, with all its bits.
    pub(super) fn raw_number(&mut self, inst: &Inst, r: V) -> Result<V, Why> {
        let Some(pass) = PASSES.iter().find(|p| p.hash == self.raw.hash) else { return Ok(r) };
        let Some(which) = pass.numbers.iter().position(|&at| at == inst.machine.offset) else { return Ok(r) };
        if inst.name() != ["v_cvt_f32_ubyte0", "v_cvt_f32_ubyte1"][which] {
            return Err("a raw ray's number");
        }
        let (x, y) = if pass.hash == OPAQUE {
            let [x, y] = [10, 11].map(|v| self.raw_read(PIXEL, Reg::V(v)));
            let (x, y, tries) = (x?, y?, self.raw_read(TRY, Reg::S(15))?);
            let c = self.cur;
            let sixteen = self.s.m.i32(16);
            let tries = self.s.m.bin(c, Bin::Shl, tries, sixteen);
            (self.s.m.bin(c, Bin::Xor, x, tries), y)
        } else {
            self.raw_ray_of_water(inst, pass.table)?
        };
        let frame = self.raw_read(pass.frame.0, Reg::S(pass.frame.1))?;
        let rendered = self.raw_constant(pass.constants, RENDERED)?;
        self.raw.met |= 1 << which;
        let c = self.cur;
        let f32t = self.s.t.f32;
        let m = &mut self.s.m;
        let sixteen = m.i32(16);
        let frame = m.bin(c, Bin::Shl, frame, sixteen);
        let z = m.bin(c, Bin::Xor, rendered, frame);
        // PCG3D (Jarzynski and Olano, "Hash Functions for GPU Rendering", 2020).
        let (mul, add) = (m.i32(1_664_525), m.i32(1_013_904_223));
        let mut v = [x, y, z].map(|a| {
            let a = m.bin(c, Bin::Mul, a, mul);
            m.bin(c, Bin::Add, a, add)
        });
        for round in 0..2 {
            for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
                let p = m.bin(c, Bin::Mul, v[j], v[k]);
                v[i] = m.bin(c, Bin::Add, v[i], p);
            }
            if round == 0 {
                v = v.map(|a| {
                    let s = m.bin(c, Bin::LShr, a, sixteen);
                    m.bin(c, Bin::Xor, a, s)
                });
            }
        }
        let eight = m.i32(8);
        let bits = m.bin(c, Bin::LShr, v[which], eight);
        let u = m.cast(c, Cast::UiToFp, bits, f32t);
        let scale = m.f32((256.0f32 / 16_777_216.0).to_bits());
        let half = m.f32((-0.5f32).to_bits());
        let u = m.bin(c, Bin::Mul, u, scale);
        Ok(m.bin(c, Bin::Add, u, half))
    }

    /// Whether a ray stays: every one of the three layers.
    pub(super) fn raw_kept(&mut self, inst: &Inst, r: V) -> Result<V, Why> {
        if self.raw.hash != CULL || inst.machine.offset != KEPT || inst.name() != "v_cmpx_ne_u32" {
            return Ok(r);
        }
        let layer = self.raw_read(LAYER, Reg::S(6))?;
        self.raw.met |= 1;
        let c = self.cur;
        let (three, yes) = (self.s.m.i32(3), self.s.m.bool(true));
        let known = self.s.m.cmp(c, pred::IULT, layer, three);
        Ok(self.s.m.select(c, known, yes, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_changed_unless_it_is_asked_for() {
        for hash in PASSES.iter().map(|p| p.hash).chain([CULL]) {
            let _hash = crate::emit::by_hash::enter_hash(hash);
            assert_eq!(Raw::of_now().hash, 0);
            with_raw_rays(|| assert_eq!(Raw::of_now().hash, hash));
            assert_eq!(Raw::of_now().hash, 0);
        }
        let _hash = crate::emit::by_hash::enter_hash(1);
        with_raw_rays(|| assert_eq!(Raw::of_now().hash, 0));
    }

    #[test]
    fn a_place_that_was_not_met_refuses_the_program() {
        for (hash, all) in [(0, 0), (CULL, 1), (OPAQUE, 3), (PASSES[1].hash, 3), (PASSES[2].hash, 3)] {
            assert!(Raw { hash, met: all }.whole().is_ok());
            assert!(hash == 0 || Raw { hash, met: all >> 1 }.whole().is_err());
        }
    }
}
