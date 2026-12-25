//! What a program reads, written as the renderer reads it (`hustler-pc`, `render/bindings.rs`: tag `VSH5`).
use darner_shader::emit::sites::{RTAS_VIEWS, SLOT_RTAS, USER_RTAS};
use darner_shader::emit::{EVERY_ENTRY, HostShader, ROOTED_CBV, SLOT_FAULTS, USER_GROUP_BASE, USER_QUAD_MASK, USER_RAW_SHIFTS, USER_VIEW_ADDRESS, WHOLE_LIST};
use darner_shader::{HwStage, NativeProgram, ResourceType, RootType};

/// Words of a view's record in a table.
const RECORD: u32 = 8;
const FROM_US: u32 = 6;
/// The renderer's word of nought.
const ZERO: u32 = FROM_US + 0x10a;
/// The renderer's word of how early the raw views begin that a program's own registers show.
const RAW_SHIFTS: u32 = FROM_US + 0x10b;

/// A structure for rays a program traces: `t<248 + k>`, at an entry of a table. `places`: it looks up the triangles it hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Structure {
    pub k: u8,
    pub slot: u8,
    pub entry: u32,
    pub places: bool,
}

struct Words(Vec<u8>);

impl Words {
    fn word(&mut self, w: u32) {
        self.0.extend(w.to_le_bytes());
    }

    fn rows<const N: usize>(&mut self, rows: &[[u32; N]]) {
        self.word(rows.len() as u32);
        rows.iter().flatten().for_each(|&w| self.word(w));
    }

    fn bytes(&mut self, b: &[u8]) {
        self.word(b.len() as u32);
        self.0.extend(b);
    }
}

/// Whether what [`written`] made of a program has constants of a table in the root signature (`b128` and on). None where it cannot be read.
pub fn roots_constants(written: &[u8]) -> Option<bool> {
    let mut rest = written.strip_prefix(b"VSH5")?;
    let mut take = |bytes: usize| {
        let (one, behind) = rest.split_at_checked(bytes)?;
        rest = behind;
        Some(one)
    };
    take(4)?;
    // (An empty list, the user data, the samplers and the static ones, by the bytes of a row.)
    for row in [1, 16, 16, 40] {
        let count = u32::from_le_bytes(*take(4)?.first_chunk()?) as usize;
        take(count.checked_mul(row)?)?;
    }
    let count = u32::from_le_bytes(*take(4)?.first_chunk()?) as usize;
    Some(take(count)?.iter().any(|&b| b >= ROOTED_CBV))
}

/// The entries of the views in table `slot` the game's program says it uses, without those of constants.
fn entries(native: &NativeProgram, slot: u8) -> impl Iterator<Item = u32> + '_ {
    let views = native.used.iter().filter(move |u| u.root == RootType::Table && u.slot == slot && matches!(u.kind, ResourceType::Srv | ResourceType::Uav));
    views.map(|u| u.table_offset_dwords / RECORD)
}

/// The binding data of `s`, made from `native`. An error where the renderer has nothing for what the program reads.
pub fn written(s: &HostShader, native: &NativeProgram, structures: &[Structure]) -> Result<Vec<u8>, String> {
    let stage = match s.stage {
        HwStage::Vs => 4,
        HwStage::Ps => 5,
        HwStage::Ms => 6,
        HwStage::Cs => 7,
        other => return Err(format!("a program of stage {other:?}")),
    };
    if s.root_uavs.contains(&SLOT_FAULTS) {
        return Err("it reads the game's memory by address, which the renderer has no list for".to_owned());
    }
    // The structures its own walks were replaced by, and those its replacement declares.
    let mut structures = structures.to_vec();
    let mut user = Vec::with_capacity(s.user_data.len());
    for u in &s.user_data {
        let (from, dword) = match u.root {
            RootType::Constants => (0, u.dword),
            RootType::Table => (2, u.dword),
            RootType::Other(n) if (USER_RTAS..USER_RTAS + u32::from(RTAS_VIEWS)).contains(&n) => {
                let k = (n - USER_RTAS) as u8;
                if !structures.iter().any(|t| t.k == k) {
                    structures.push(Structure { k, slot: u.slot, entry: u.dword / RECORD, places: false });
                }
                (ZERO, 0)
            }
            RootType::Other(USER_RAW_SHIFTS) => (RAW_SHIFTS, 0),
            RootType::Other(n @ (USER_GROUP_BASE | USER_QUAD_MASK)) => (FROM_US + n, 0),
            RootType::Other(n) if n == USER_VIEW_ADDRESS || n == USER_VIEW_ADDRESS + 1 => (FROM_US + n, u.dword),
            // How far a root view begins early: nought, the renderer binds the very address. Darner's reflections, glass and screen effects:
            // nought is the game's own way.
            RootType::Other(_) => (ZERO, 0),
            other => return Err(format!("a word from {other:?}")),
        };
        user.push([u.index, u32::from(u.slot), from, dword]);
    }
    structures.retain(|t| s.root_srvs.contains(&(SLOT_RTAS + t.k)));
    if s.rooted.iter().any(|r| r.1 == WHOLE_LIST) {
        return Err("a list behind a root view".to_owned());
    }
    let rooted: Vec<[u32; 3]> = s.rooted.iter().zip(u32::from(ROOTED_CBV)..).map(|(&(slot, entry), b)| [b, u32::from(slot), entry]).collect();
    let mut cbvs = s.root_cbvs.clone();
    cbvs.extend(rooted.iter().map(|r| r[0] as u8));
    cbvs.sort_unstable();
    cbvs.dedup();
    let mut uavs = s.root_uavs.clone();
    // (Darner names them for its own binding; the renderer has what each structure wants from its row.)
    uavs.retain(|&u| u < SLOT_RTAS);
    if structures.iter().any(|t| t.places) {
        uavs.extend(structures.iter().filter(|t| t.places).map(|t| SLOT_RTAS + t.k));
        uavs.push(254);
    }
    let mut slot_views = Vec::new();
    for &(slot, entry) in &s.slot_views {
        if entry != EVERY_ENTRY {
            slot_views.push([u32::from(slot), entry]);
        } else {
            slot_views.extend(entries(native, slot).map(|e| [u32::from(slot), e]));
        }
    }
    slot_views.sort_unstable();
    slot_views.dedup();

    let mut out = Words(b"VSH5".to_vec());
    out.word(stage);
    out.bytes(&[]);
    out.rows(&user);
    out.rows(&s.samplers);
    let samplers: Vec<[u32; 10]> = s
        .static_samplers
        .iter()
        .map(|t| {
            let [u, v, w] = t.address;
            [t.filter, u, v, w, t.mip_lod_bias.to_bits(), t.max_anisotropy, t.comparison, t.border, t.min_lod.to_bits(), t.max_lod.to_bits()]
        })
        .collect();
    out.rows(&samplers);
    out.bytes(&cbvs);
    out.bytes(&s.root_srvs);
    out.bytes(&uavs);
    // (Views chosen by a root constant: every view is in its slot at all times here, so nobody has to know them before.)
    out.rows::<5>(&[]);
    out.rows(&s.half_views.iter().map(|&(slot, word)| [u32::from(slot), word]).collect::<Vec<_>>());
    out.word(s.half_accesses);
    out.word(s.lds_meetings[0]);
    out.word(s.lds_meetings[1]);
    out.rows(&s.constant_reads.iter().map(|&(slot, word, end, more)| [u32::from(slot), word, end, more]).collect::<Vec<_>>());
    out.rows(&slot_views);
    out.rows(&rooted);
    // (Raw buffers bound by their address, and the structures.)
    let mut addressed: Vec<[u32; 4]> = s.tables.raw.iter().map(|&(t, slot, entry, end)| [u32::from(t), u32::from(slot), entry, end]).collect();
    addressed.extend(structures.iter().map(|t| [u32::from(SLOT_RTAS + t.k), u32::from(t.slot), t.entry, u32::from(t.places)]));
    out.rows(&addressed);
    let four = |rows: &[(u8, u8, u32, u8)]| -> Vec<[u32; 4]> {
        rows.iter().map(|&(register, slot, entry, kind)| [u32::from(register), u32::from(slot), entry, u32::from(kind)]).collect()
    };
    out.rows(&four(&s.tables.views));
    out.word(u32::from(s.tables.shared));
    out.rows(&four(&s.tables.samplers));
    out.rows(&four(&s.tables.unordered));
    out.word(u32::from(s.tables.packed));
    out.word(u32::from(s.tables.unordered_shift_base));
    // (A digest with the key of the tool that made the first pack, which nobody checks.)
    out.0.extend([0; 32]);
    Ok(out.0)
}
