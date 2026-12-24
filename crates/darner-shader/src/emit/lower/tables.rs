//! What a program reads of its tables through the root signature itself ([`super::super::Tables`]): the uses of each place of a table,
//! and the registers its plan ([`super::super::abi`]) gives them.
//!
//! The rules for what may be bound so are those of CoinTosser's `larp-shader` (`emit/lower.rs`, GPL-3.0-or-later).
use super::*;
use crate::emit::Tables;
use crate::emit::abi::{self, Candidate, Kind, Place};
use crate::emit::shader::{Class, SLOT_TABLES, TABLED_SRV, Tabled, USER_RAW_SHIFTS};

/// The entry's slot of a sampler that is none of a table's: one the program names in the title's sampler heap by its number.
pub(crate) const SAMPLER_HEAP: u8 = u8::MAX;
/// The end of the bytes a view bound by its address may be read to.
const BY_ADDRESS: u32 = 0x1_0000;

/// The registers of a program's [`Tables`].
#[derive(Default)]
pub(super) struct Registers {
    /// Raw buffer views bound by their address: the register, the end of the bytes read.
    raw: BTreeMap<Place, (u8, u32)>,
    /// Views in tables: the register, the properties of its handle.
    views: BTreeMap<Place, (u8, (u32, u32))>,
    /// The first register of the views that share a table.
    shared_from: Option<u8>,
    unordered: BTreeMap<Place, (u8, (u32, u32))>,
    unordered_shift_base: u8,
    /// Samplers of the title's heap: the register, whether it compares.
    samplers: BTreeMap<u32, (u8, bool)>,
    /// Runs of those: the first register, the first sampler, how many.
    sampler_runs: Vec<(u8, u32, u8)>,
}

/// How a program uses the view at one place of a table.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Constants,
    /// Through a handle of these properties.
    Read(u32, u32),
    Unordered(u32, u32),
}

/// All uses of one place.
struct Uses {
    /// The one kind they are, if they are one.
    kind: Option<Use>,
    /// Each counted as [`abi::use_weight`] says.
    weight: u64,
    /// The end of the bytes read, while every use reads a raw buffer at a place the code fixes.
    end: Option<u32>,
}

impl Lower<'_> {
    /// `src` as an entry of a table the code fixes, loaded by a load that reads one entry for the whole wave.
    fn fixed_entry(&self, src: &Source) -> Option<Place> {
        let Source::Loaded { load, .. } = src else { return None };
        let (slot, dword) = self.table_place(src)?;
        (dword % 8 == 0 && !self.x.res.waterfall.loads.contains(load)).then_some((slot, dword / 8))
    }

    /// The number in the title's sampler heap of the sampler `src`, where the code fixes it.
    fn heap_sampler(&self, src: &Source) -> Option<u32> {
        let Source::Loaded { load, first } = src else { return None };
        let a = self.scalar.get(load)?;
        let root = self.x.native.layout.get(a.param)?.root;
        let byte = a.offset.wrapping_add(4 * u32::from(*first));
        // (2,048 samplers of 16 bytes: the most a heap has.)
        (root == RootType::SamplerHeap
            && a.dynamic.is_none()
            && !self.x.res.waterfall.loads.contains(load)
            && byte.is_multiple_of(16)
            && byte < 2048 * 16)
            .then_some(byte / 16)
    }

    /// A descriptor joined of one and the same entry on every way: one of them.
    fn one_entry<'s>(&self, src: &'s Source, sampler: bool) -> &'s Source {
        let (Source::Select { args, .. } | Source::Phi { args, .. }) = src else { return src };
        let place = |arm: &Source| {
            let Source::Loaded { load, .. } = arm else { return None };
            let param = self.scalar.get(load)?.param;
            if sampler {
                return Some((param, 0, self.heap_sampler(arm)?));
            }
            let (slot, entry) = self.fixed_entry(arm)?;
            (self.used_kind(arm)?.kind == ResourceType::Srv).then_some((param, slot, entry))
        };
        match args.first().and_then(|first| Some((first, place(first)?))) {
            Some((first, one)) if args[1..].iter().all(|arm| place(arm) == Some(one)) => first,
            _ => src,
        }
    }

    /// How `inst` uses the view `src`, if in a way a table's register serves; and the end of the bytes it reads there, where the code
    /// fixes them. As [`Self::image`], [`Self::buffer`] and [`Self::smem`] make their handles.
    fn use_of(&self, inst: &Inst, src: &Source) -> Option<(Use, Option<u32>)> {
        let name = inst.name();
        let used = self.used_kind(src)?;
        let none = |soffset: &Operand| matches!(soffset, Operand::Scalar { code: NULL, .. });
        match &inst.fields {
            Fields::Smem { offset, soffset, .. } => {
                let count = match name.strip_prefix("s_buffer_load_dword")? {
                    "" => 1u32,
                    x => x.strip_prefix('x')?.parse().ok()?,
                };
                match used.kind {
                    ResourceType::Cbv => Some((Use::Constants, None)),
                    ResourceType::Srv => {
                        let at = u32::try_from(*offset).ok().filter(|o| none(soffset) && o % 4 == 0);
                        Some((Use::Read(11, 0), at.and_then(|o| o.checked_add(4 * count))))
                    }
                    _ => None,
                }
            }
            Fields::Buffer { offset, soffset, offen, idxen, format, lds, tfe, .. } if !*lds && !*tfe => {
                let typed = name.contains("_format_");
                if used.kind == ResourceType::Cbv {
                    return (!typed && name.contains("_load_")).then_some((Use::Constants, None));
                }
                let store = name.starts_with("buffer_store_");
                let atomic = name.starts_with("buffer_atomic_");
                let load = name.starts_with("buffer_load_") || (format.is_some() && name.starts_with("tbuffer_load_format_"));
                if !(store || atomic || load) {
                    return None;
                }
                let uav = store || atomic || used.kind == ResourceType::Uav;
                let through = |shape, component| if uav { Use::Unordered(shape, component) } else { Use::Read(shape, component) };
                if typed && format.is_none() {
                    // (An unsigned handle of its own by hash.)
                    let scalar = super::super::by_hash::current_lowering().uint_buffer == Some((used.user_data, used.table_offset_dwords))
                        && self.table_place(src).is_some_and(|(_, dword)| dword == used.table_offset_dwords);
                    let plain = !name.contains("_format_d16_") && !scalar && !*offen && *offset == 0 && self.half_place(src, inst).is_none();
                    return plain.then_some((through(10, 0x409), None));
                }
                let strided = !*idxen || (format.is_none() && (used.stride == 1 || (used.stride >= 4 && used.stride.is_multiple_of(4))));
                if !strided {
                    return None;
                }
                let count = match name.strip_prefix("buffer_load_dword") {
                    Some("") => Some(1u32),
                    Some(x) => x.strip_prefix('x').and_then(|n| n.parse().ok()),
                    None => None,
                };
                let fixed = !*offen && !*idxen && (none(soffset) || matches!(soffset, Operand::Const(128))) && *offset % 4 == 0;
                Some((through(11, 0), count.filter(|_| fixed).map(|n| u32::from(*offset) + 4 * n)))
            }
            Fields::Image { dim, d16, tfe, lwe, dmask, .. } if !*tfe && !*lwe && !name.starts_with("image_atomic_") => {
                let sized = name == "image_get_resinfo";
                let sample = name.starts_with("image_sample") || name.starts_with("image_gather") || name == "image_get_lod";
                let load = matches!(name, "image_load" | "image_load_mip");
                let store = name == "image_store";
                let uav = store || used.kind == ResourceType::Uav;
                if !(sized || load || (sample && !uav) || (store && *dmask == 0xF)) {
                    return None;
                }
                let shape: u32 = match dim {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    3 if !uav && !load => 5,
                    4 => 6,
                    // (Cube arrays, by hash, have no form of the renderer's.)
                    5 => u32::from(array_kind(name, inst.machine.offset)),
                    _ => return None,
                };
                if !matches!(shape, 1 | 2 | 4..=7) {
                    return None;
                }
                let component = if load && !*d16 && self.image_load_read_as_int(inst) { 0x405 } else { 0x409 };
                Some((if uav { Use::Unordered(shape, component) } else { Use::Read(shape, component) }, None))
            }
            _ => None,
        }
    }

    /// The candidates for the root signature, and the samplers among them that are one kind each, with whether they compare.
    fn candidates(&self) -> (Vec<Candidate>, BTreeMap<u32, bool>) {
        let depths = abi::loop_depths(&self.x.p.blocks);
        let entry = |p: (u8, u32)| (p.1 % 8 == 0).then_some((p.0, p.1 / 8));
        // What is no candidate whatever else uses it: `banned` for constants too, `read` for views alone.
        let mut banned: HashSet<Place> = HashSet::new();
        let mut read: HashSet<Place> = self.halves_only.iter().copied().filter_map(entry).collect();
        // (A view whose size the code reads from its descriptor: [`Self::size_view_handle`] says why it keeps a handle of the heap's.)
        for &load in self.scalar.keys() {
            if self.read_as_numbers(load, &self.x.p.blocks[load.0].insts[load.1]) {
                let places = (0..16u8).step_by(4).filter_map(|first| self.table_place(&Source::Loaded { load, first }));
                read.extend(places.filter_map(entry));
            }
        }
        let mut uses: BTreeMap<Place, Uses> = BTreeMap::new();
        let mut samplers: BTreeMap<u32, (u64, Option<bool>)> = BTreeMap::new();
        for (b, block) in self.x.p.blocks.iter().enumerate() {
            let weight = abi::use_weight(depths.get(b).copied().unwrap_or(0));
            for (i, inst) in block.insts.iter().enumerate() {
                if let Some(&src) = self.descriptors.get(&((b, i), true))
                    && let Some(k) = self.heap_sampler(self.one_entry(src, true))
                {
                    let compares = matches!(inst.name(), "image_sample_c" | "image_sample_c_cl" | "image_sample_c_lz");
                    let s = samplers.entry(k).or_insert((0, Some(compares)));
                    s.0 = s.0.saturating_add(weight);
                    s.1 = s.1.filter(|&c| c == compares);
                }
                let Some(&src) = self.descriptors.get(&((b, i), false)) else { continue };
                let src = if matches!(inst.fields, Fields::Image { .. }) { self.one_entry(src, false) } else { src };
                let Some((place, (kind, end))) = self.fixed_entry(src).zip(self.use_of(inst, src)) else {
                    banned.extend(src.leaves().into_iter().filter_map(|leaf| self.table_place(leaf)).filter_map(entry));
                    continue;
                };
                let end = end.filter(|&end| end <= BY_ADDRESS);
                let u = uses.entry(place).or_insert(Uses { kind: Some(kind), weight: 0, end: Some(0) });
                u.kind = u.kind.filter(|&k| k == kind);
                u.weight = u.weight.saturating_add(weight);
                u.end = u.end.zip(end).map(|(a, b)| a.max(b));
            }
        }
        let bounded = super::super::by_hash::current_lowering().bounded_scalar_reads;
        let stage = self.x.native.stage;
        let mut out = Vec::new();
        for (place, u) in uses.into_iter().filter(|(place, _)| !banned.contains(place)) {
            let Some(kind) = u.kind else { continue };
            // What a use is worth beside those of the others: constants are read from a cache of their own.
            let (kind, worth) = match (kind, u.end) {
                (Use::Constants, _) => (Kind::Cbv, 4),
                _ if read.contains(&place) => continue,
                (Use::Read(11, _) | Use::Unordered(11, _), _) if bounded => continue,
                (Use::Read(11, _), Some(end)) => (Kind::ConstRaw { max_bytes: end.max(16) }, 3),
                (Use::Read(11, _), None) => (Kind::Raw, 2),
                (Use::Read(shape, props1), _) => (Kind::View { shape: shape as u8, props1 }, 1),
                (Use::Unordered(11, _), _) => (Kind::Uav { shape: 11, props1: 0 }, 2),
                (Use::Unordered(shape, props1), _) => (Kind::Uav { shape: shape as u8, props1 }, 1),
            };
            out.push(Candidate { place, kind, weight: u.weight.saturating_mul(worth * abi::stage_weight(stage, kind)) });
        }
        // The samplers: one candidate from the first to the last.
        let kept: BTreeMap<u32, bool> = samplers.iter().filter_map(|(&k, s)| Some((k, s.1?))).collect();
        if let (Some((&first, _)), Some((&last, _))) = (kept.first_key_value(), kept.last_key_value())
            && last - first < 64
        {
            let kind = Kind::Samplers { count: (last - first + 1) as u8 };
            let weight = kept.keys().fold(0u64, |sum, k| sum.saturating_add(samplers[k].0));
            out.push(Candidate { place: (SAMPLER_HEAP, first), kind, weight: weight.saturating_mul(abi::stage_weight(stage, kind)) });
        }
        (out, kept)
    }

    /// The words of the root signature the program takes whatever is planned: its user data (with room for [`USER_RAW_SHIFTS`] and
    /// [`super::super::USER_ZERO`]), the title's root views, the tables' lists, the strides of buffers it picks from the heap, the
    /// game's memory by address, and the host's structures for rays. An estimate: [`super::super::emit`] counts what came of it.
    fn words_taken(&self) -> u32 {
        let layout = &self.x.native.layout;
        let last = layout.iter().map(|e| u32::from(e.user_data) + e.sgprs).max().unwrap_or(0);
        let user = last.saturating_sub(self.user_first()) + 1 + u32::from(user_zero_wanted(self.x.native.stage));
        let built = |param: usize| {
            let mut leaves = self.descriptors.values().flat_map(|s| s.leaves());
            leaves.any(|l| matches!(l, Source::Built { address, .. } if address.param == param))
        };
        let used = |data: u8| self.x.native.used.iter().any(|u| u.root == RootType::Descriptor && u.user_data == data);
        let views = layout.iter().enumerate().filter(|&(n, e)| e.root == RootType::Descriptor && (used(e.user_data) || built(n))).count() as u32;
        let memory = if self.scalar.values().any(|a| a.param == MEMORY) { 4 } else { 0 };
        let rays = if super::super::sites::listed(super::super::by_hash::current_hash()) { 6 } else { 0 };
        let picked = |src: &Source| src.leaves().iter().any(|l| matches!(l, Source::Fetched { .. } | Source::Lanes { .. } | Source::LanePhi { .. }));
        let buffer = |inst: &Inst| matches!(inst.fields, Fields::Smem { .. } | Fields::Buffer { .. });
        let picks = self.descriptors.iter().any(|(&((b, i), sampler), src)| !sampler && buffer(&self.x.p.blocks[b].insts[i]) && picked(src));
        user.next_multiple_of(4).min(32) + 2 * views + 1 + if picks { 2 } else { 0 } + memory + rays
    }

    /// Plans what the root signature binds itself, with `less` words fewer than the stage may have.
    pub(super) fn plan_tables(&mut self, less: u32) {
        let stage = self.x.native.stage;
        // (A compute program has the signature to itself and keeps a margin.)
        let most = most_words(stage) - if stage == HwStage::Cs { 4 } else { 0 };
        let (candidates, samplers) = self.candidates();
        // A view to write to elsewhere than in compute and pixel programs is a feature the code would have to declare, and a rasterizer
        // ordered one another kind of view.
        let title = self.x.native.layout.iter().filter(|e| e.root == RootType::Descriptor).count();
        let uavs = if matches!(stage, HwStage::Cs | HwStage::Ps) && !self.s.ordered_views { abi::MOST_UAVS.saturating_sub(title) } else { 0 };
        let limits = abi::Limits {
            budget: most.saturating_sub(self.words_taken() + less),
            raw_views: abi::RAW_VIEWS,
            raw_tables: true,
            allow_bundle_raw: matches!(stage, HwStage::Ps | HwStage::Cs),
            uavs,
        };
        let plan = abi::plan(&candidates, limits);
        debug_assert!(plan.dwords() <= limits.budget);
        self.rooted = plan.cbvs;
        let mut r = Registers { unordered_shift_base: plan.raw_tables.len() as u8, ..Default::default() };
        r.raw = plan.root_srvs.iter().zip(TABLED_SRV..).map(|(&(place, end), register)| (place, (register, end))).collect();
        // The raw buffers first (their shifts go by the register), then the views with a table each, then those that share one.
        let raw = plan.raw_tables.iter().map(|&place| (place, 11u8, 0u32));
        r.shared_from = if plan.bundle_raw {
            Some(0)
        } else {
            (!plan.bundled.is_empty()).then_some((plan.raw_tables.len() + plan.views.len()) as u8)
        };
        let views = raw.chain(plan.views.iter().copied()).chain(plan.bundled.iter().copied());
        r.views = views.zip(0u8..).map(|((place, shape, props1), register)| (place, (register, (u32::from(shape), props1)))).collect();
        let unordered = plan.uavs.iter().zip(0u8..);
        r.unordered = unordered.map(|(&(place, shape, props1), n)| (place, (n, (u32::from(shape) | 0x1000, props1)))).collect();
        // (One run at most: there is one such heap.)
        if let Some(&((_, first), count)) = plan.samplers.first() {
            r.sampler_runs.push((0, first, count));
            let run = samplers.range(first..first + u32::from(count));
            r.samplers.extend(run.map(|(&k, &compares)| (k, ((k - first) as u8, compares))));
        }
        self.registers = Some(r);
    }

    /// The handle of the register that shows `src`, if it has one of the kind `props` asks for.
    pub(super) fn register_handle(&mut self, src: &Source, sampler: bool, props: (u32, u32)) -> Option<V> {
        let r = self.registers.as_ref()?;
        let src = self.one_entry(src, sampler);
        if sampler {
            let &(register, compares) = r.samplers.get(&self.heap_sampler(src)?)?;
            return (compares == (props.0 & 0x8000 != 0)).then(|| self.s.table_handle(Class::Sampler, register, props));
        }
        let place = self.fixed_entry(src)?;
        if props == (11, 0)
            && let Some(&(register, _)) = r.raw.get(&place)
        {
            return Some(self.s.root_srv_handle(register));
        }
        let (class, of) = if props.0 & 0x1000 != 0 { (Class::Uav, &r.unordered) } else { (Class::Srv, &r.views) };
        let &(register, shown) = of.get(&place)?;
        (shown == props).then(|| self.s.table_handle(class, register, props))
    }

    /// The bytes by which the raw view begins early that a register shows for `src` ([`USER_RAW_SHIFTS`]), in the current block.
    pub(super) fn register_shift(&mut self, src: &Source) -> Option<V> {
        let r = self.registers.as_ref()?;
        let place = self.fixed_entry(src)?;
        let k = if let Some(&(register, _)) = r.raw.get(&place) {
            register - TABLED_SRV
        } else if let Some(&(register, (11, _))) = r.views.get(&place) {
            15 - register
        } else if let Some(&(register, (0x100b, _))) = r.unordered.get(&place) {
            15 - r.unordered_shift_base - register
        } else {
            return None;
        };
        let all = self.host_word(RootType::Other(USER_RAW_SHIFTS), 0, 0);
        let c = self.cur;
        // (Its two bits, moved to where they count bytes.)
        let bit = 2 * u32::from(k);
        let moved = match bit {
            0 => {
                let two = self.s.m.i32(2);
                self.s.m.bin(c, Bin::Shl, all, two)
            }
            2 => all,
            _ => {
                let by = self.s.m.i32(bit - 2);
                self.s.m.bin(c, Bin::LShr, all, by)
            }
        };
        let mask = self.s.m.i32(12);
        let shift = self.s.m.bin(c, Bin::And, moved, mask);
        self.small_shifts.insert(shift);
        Some(shift)
    }

    /// What the host binds of the plan: the registers the program came to name.
    pub(super) fn tables(&self) -> Tables {
        let Some(r) = &self.registers else { return Tables::default() };
        // (Bit 7 of a shape: unsigned integers.)
        let shape = |props: (u32, u32)| (props.0 & 0x7f) as u8 | if props.1 == 0x405 { 0x80 } else { 0 };
        let rows = |of: &BTreeMap<Place, (u8, (u32, u32))>, named: &[Tabled]| {
            let named = of.iter().filter(|(_, v)| named.iter().any(|t| t.register == v.0));
            let mut rows: Vec<_> = named.map(|(&(slot, entry), &(register, props))| (register, slot, entry, shape(props))).collect();
            rows.sort_unstable();
            rows
        };
        let named = r.raw.iter().filter(|(_, v)| self.s.root_srvs.iter().any(|s| s.0 == v.0));
        let mut raw: Vec<_> = named.map(|(&(slot, entry), &(register, end))| (register, slot, entry, end)).collect();
        raw.sort_unstable();
        let views = rows(&r.views, &self.s.table_srvs);
        let runs = r.sampler_runs.iter().filter(|&&(at, _, count)| self.s.table_samplers.iter().any(|s| (at..at + count).contains(&s.register)));
        Tables {
            raw,
            shared: r.shared_from.map_or(0, |from| views.iter().filter(|v| v.0 >= from).count() as u8),
            views,
            samplers: runs.map(|&(register, first, count)| (register, SAMPLER_HEAP, first, count)).collect(),
            unordered: rows(&r.unordered, &self.s.table_uavs),
            unordered_shift_base: r.unordered_shift_base,
            packed: self.s.root_srvs.iter().any(|s| s.0 == SLOT_TABLES),
        }
    }
}

/// The most words of the root signature (64 in all) a program of `stage` may take with [`Tables`]: a pipeline has one of the first stages
/// and at most a pixel program.
pub(in crate::emit) fn most_words(stage: HwStage) -> u32 {
    match stage {
        HwStage::Cs => 64,
        HwStage::Ps => 36,
        _ => 28,
    }
}
