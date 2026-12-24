//! The programs we wrote ourselves (`shaders/replace` of Darner), compiled when this was built. One binds what the translation of the game's
//! program binds, and the structures for rays its `.views` file names. For a program that does not translate, what it binds is made
//! from the game's own layout and an `.interface` file. (Darner's `shader_replace.rs` has the same rules, its README the files.)
use std::collections::BTreeSet;

use darner_shader::emit::sites::{RTAS_VIEWS, SLOT_RTAS};
use darner_shader::emit::{EVERY_ENTRY, HostShader, ROOT_CBV_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, StaticSampler, USER_GROUP_BASE, UserData};
use darner_shader::{Container, FourCC, HwStage, NativeProgram, ResourceType, RootType};

use crate::bindings::Structure;


include!(concat!(env!("OUT_DIR"), "/ours.rs"));

pub(crate) struct Ours {
    pub(crate) hash: u64,
    pub(crate) stage: &'static str,
    code: &'static [u8],
    views: Option<&'static str>,
    interface: Option<&'static str>,
}

fn name(stage: HwStage) -> &'static str {
    match stage {
        HwStage::Vs => "vertex",
        HwStage::Ps => "pixel",
        HwStage::Ms => "mesh",
        HwStage::Cs => "compute",
        _ => "",
    }
}

/// Ours for program `hash`, if there is one.
pub(crate) fn of(hash: u64, stage: HwStage) -> Option<&'static Ours> {
    OURS.iter().find(|o| o.hash == hash && o.stage == name(stage))
}

/// Whether one of ours stands for program `hash`.
pub(crate) fn has(hash: u64) -> bool {
    OURS.iter().any(|o| o.hash == hash)
}

/// The lines of a file without what is said in them.
fn lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().map(|l| l.split('#').next().unwrap_or_default().split_whitespace().collect::<Vec<_>>()).filter(|w| !w.is_empty())
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse().map_err(|_| format!("`{word}` is no number"))
}

/// The buffers a compiled program declares in the space of root views (`PSV0`): kind (2 constants, 4 read, 7 written) and register.
fn declared(code: &[u8]) -> Result<Vec<(u32, u8)>, String> {
    let c = Container::parse(code).map_err(|e| e.to_string())?;
    let psv = c.part(FourCC::PSV0).ok_or("our code does not say what it binds")?.data;
    let word = |at: usize| psv.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four"))).ok_or("our code's list of what it binds is cut short");
    let at = 4 + word(0)? as usize;
    let (count, size) = (word(at)?, if word(at)? == 0 { 0 } else { word(at + 4)? as usize });
    let mut out = Vec::new();
    for n in 0..count as usize {
        let [kind, space, low, high] = [0, 4, 8, 12].map(|b| word(at + 8 + n * size + b));
        if space? == ROOT_CBV_SPACE {
            let (low, high) = (low?, high?);
            let kind = kind?;
            for r in low..=high.min(low + 255) {
                out.push((kind, u8::try_from(r).map_err(|_| format!("our code binds register {r}"))?));
            }
        }
    }
    Ok(out)
}

impl Ours {
    fn structures(&self) -> Result<Vec<Structure>, String> {
        let mut out = Vec::new();
        for line in lines(self.views.unwrap_or_default()) {
            let (words, places) = match &line[..] {
                ["heap"] => continue,
                [k, slot, dword] => ([k, slot, dword], false),
                [k, slot, dword, "positions"] => ([k, slot, dword], true),
                _ => return Err(format!("a line of structures: {line:?}")),
            };
            let (k, slot, dword) = (number::<u8>(words[0])?, number(words[1])?, number::<u32>(words[2])?);
            if k >= RTAS_VIEWS || dword % 8 != 0 {
                return Err(format!("a structure at {line:?}"));
            }
            out.push(Structure { k, slot, entry: dword / 8, places });
        }
        Ok(out)
    }

    /// `host`, the translation, with our code in the place of its own; and the structures the code traces.
    pub(crate) fn put_into(&self, mut host: HostShader) -> Result<(HostShader, Vec<Structure>), String> {
        let structures = self.structures()?;
        for s in &structures {
            if !host.root_srvs.contains(&(SLOT_RTAS + s.k)) {
                host.root_srvs.push(SLOT_RTAS + s.k);
            }
        }
        host.dxil = self.code.to_vec();
        // It binds what it declares: the lists its translation wants for walks through the game's memory are not among that.
        let declared = declared(self.code)?;
        for (kind, list) in [(2, &mut host.root_cbvs), (4, &mut host.root_srvs), (7, &mut host.root_uavs)] {
            let mut own: Vec<u8> = declared.iter().filter(|d| d.0 == kind).map(|d| d.1).collect();
            own.sort_unstable();
            // (What a structure's row stands for is added with it.)
            if let Some(more) = own.iter().find(|&&r| !list.contains(&r) && (kind != 7 || r < SLOT_RTAS)) {
                return Err(format!("our code binds register {more} of kind {kind}, which nothing here fills"));
            }
            *list = own;
        }
        // Our code takes every entry of its tables for the number of a view, and shows none another way.
        host.half_views.clear();
        host.half_accesses = 0;
        host.lds_meetings = [0; 2];
        let tables: BTreeSet<u8> = host.user_data.iter().filter(|u| u.root == RootType::Table).map(|u| u.slot).collect();
        host.slot_views = tables.into_iter().map(|slot| (slot, EVERY_ENTRY)).collect();
        Ok((host, structures))
    }

    /// What our code binds, for a program that does not translate.
    pub(crate) fn interface(&self, native: &NativeProgram) -> Result<HostShader, String> {
        let text = self.interface.ok_or("nothing says what our own code binds")?;
        if darner_shader::spill::is_spilled(native) {
            return Err("its words lie in memory".to_owned());
        }
        let mut host = HostShader {
            stage: native.stage,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: Vec::new(),
            tables: Default::default(),
        };
        for p in &native.layout {
            match p.root {
                RootType::Constants | RootType::Table => {
                    for dword in 0..p.sgprs.max(1) {
                        let index = u32::from(p.user_data) + dword;
                        if !host.user_data.iter().any(|u| u.index == index) {
                            host.user_data.push(UserData { index, slot: p.slot, root: p.root, dword });
                        }
                    }
                }
                RootType::Descriptor => {
                    let list = match native.used.iter().find(|u| u.slot == p.slot && u.root == p.root).map(|u| u.kind) {
                        Some(ResourceType::Cbv) => &mut host.root_cbvs,
                        Some(ResourceType::Srv) => &mut host.root_srvs,
                        Some(ResourceType::Uav) => &mut host.root_uavs,
                        kind => return Err(format!("root view {} read as {kind:?}", p.slot)),
                    };
                    if !list.contains(&p.slot) {
                        list.push(p.slot);
                    }
                }
                RootType::ImmediateSampler | RootType::ResourceHeap | RootType::SamplerHeap => {}
                RootType::Other(n) => return Err(format!("a root parameter of kind {n}")),
            }
        }
        let tables = native.used.iter().any(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler);
        let mut strides = false;
        for line in lines(text) {
            match &line[..] {
                ["strides"] => strides = true,
                ["user", index, "group-base"] => {
                    let index = number(index)?;
                    if host.user_data.iter().any(|u| u.index == index) {
                        return Err(format!("word {index} twice"));
                    }
                    host.user_data.push(UserData { index, slot: 0, root: RootType::Other(USER_GROUP_BASE), dword: 0 });
                }
                ["sampler", _, a, b, c, d, compare @ ..] => {
                    let word = |w: &str| u32::from_str_radix(w.trim_start_matches("0x"), 16).map_err(|_| format!("`{w}` is no word of a sampler"));
                    let words = [word(a)?, word(b)?, word(c)?, word(d)?];
                    let mut s = StaticSampler::from_words(words);
                    if compare == ["compare"] {
                        s.filter |= 0x80;
                    }
                    host.samplers.push(words);
                    host.static_samplers.push(s);
                }
                _ => return Err(format!("a line of what it binds: {line:?}")),
            }
        }
        for (there, slot) in [(tables, SLOT_TABLES), (strides, SLOT_STRIDES), (tables || strides, SLOT_SHIFTS)] {
            if there {
                host.root_srvs.push(slot);
            }
        }
        host.user_data.sort_by_key(|u| u.index);
        Ok(host)
    }
}

/// Whether every one of ours can be read: its structures and what it binds.
#[cfg(test)]
pub(crate) fn all() -> bool {
    !OURS.is_empty() && OURS.iter().all(|o| o.structures().is_ok() && declared(o.code).is_ok())
}
