//! Makes `render.pack` from the player's own game files: every program of the game as a PC program (docs/MAKING_THE_PACK.md).
//!
//! The game's programs go through Darner's converter (`darner-shader`); for those it has a better one for, our own is taken ([`ours`]). A
//! program that cannot be made is told with its reason and left out, and the others go on.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use darner_shader::emit::handed::{self, Value};
use darner_shader::emit::{self, HostShader};
use darner_shader::{Container, FourCC, HwStage, NativeProgram};

pub mod bindings;
mod ours;

const TAG: &[u8; 8] = b"HUSTLER2";
const HEAD: u64 = 16;
const ENTRY: u64 = 56;
/// The renderer's slot of nothing behind the game's own views (`render/views.rs`, `NULL`); the arena's view is the next one.
const NULL_VIEW: u32 = 606_782;
/// The last slot of its heap.
const LAST_VIEW: u32 = 999_999;
/// Some of the game's programs nest deep.
const STACK: usize = 64 << 20;
/// Programs the list at the front of the pack has room for. (The game has some 28,000.)
const ROOM: u64 = 1 << 16;

/// The kind of card the programs are for: a pack for one kind is not right for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub nvidia: bool,
    pub amd: bool,
    /// AMD's cards of the RX 6000 kind ([`is_rdna2`]), whose driver wants other care than the later ones' (`emit::set_radeon`).
    pub rdna2: bool,
    /// One of those whose programs let every lane go on past a kill, as the later cards' do (`DARNER_KILLS_GO_ON=1`).
    pub going_on: bool,
    /// A later one of AMD's whose programs go through the pack's clean-up, as those of the RX 6000 kind do (`DARNER_AMD_CLEAN_UP=1`).
    pub cleaned: bool,
    /// The most lanes of a wave.
    pub lanes: u32,
    /// It traces rays out of ordinary programs (DXR 1.1). Else no program for it does: every ray hits nothing.
    pub rays: bool,
}

/// The end of the word for a card without rays.
const NO_RAYS: &str = "-without-rays";
/// What stands behind the lanes of AMD's, by [`Card::rdna2`]. (Programs made before there were two kinds had nothing there: they are made again.)
const RDNA2: &str = "-rdna2";
const LATER: &str = "-later";
/// Behind [`RDNA2`], by [`Card::going_on`].
const GOING_ON: &str = "-going-on";
/// Behind [`LATER`], by [`Card::cleaned`].
const CLEANED: &str = "-cleaned";

/// Whether AMD's card with this number is of the RX 6000 kind, those inside a processor among them. (0x73f0 lies between them and is a later one.)
pub fn is_rdna2(device: u32) -> bool {
    device != 0x73f0 && matches!(device, 0x73a0..=0x73ff | 0x7420..=0x743f | 0x163f | 0x1435 | 0x1681 | 0x164e | 0x13c0 | 0x1506)
}

impl Card {
    /// Whether its programs go through the clean-up alone (`emit::set_tidy`). Seen on an RX 6600; on the later ones it is on trial.
    fn tidied(self) -> bool {
        self.rdna2 || self.cleaned
    }
}

impl std::fmt::Display for Card {
    /// One word, for the name of a file: `nvidia-32`, `amd-64-rdna2`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let maker = if self.nvidia { "nvidia" } else if self.amd { "amd" } else { "other" };
        let kind = if !self.amd { "" } else if self.rdna2 { RDNA2 } else { LATER };
        let on = if self.going_on { GOING_ON } else if self.cleaned { CLEANED } else { "" };
        write!(f, "{maker}-{}{kind}{on}{}", self.lanes, if self.rays { "" } else { NO_RAYS })
    }
}

impl std::str::FromStr for Card {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        let (word, rays) = word.strip_suffix(NO_RAYS).map_or((word, true), |word| (word, false));
        let (word, cleaned) = word.strip_suffix(CLEANED).map_or((word, false), |word| (word, true));
        let (word, going_on) = word.strip_suffix(GOING_ON).map_or((word, false), |word| (word, true));
        let (word, rdna2) = word.strip_suffix(RDNA2).map_or((word, false), |word| (word, true));
        let (word, later) = word.strip_suffix(LATER).map_or((word, false), |word| (word, true));
        let (maker, lanes) = word.split_once('-').ok_or(())?;
        if (maker == "amd") != (rdna2 || later) || rdna2 && later || going_on && !rdna2 || cleaned && !later {
            return Err(());
        }
        let lanes = lanes.parse().map_err(|_| ())?;
        matches!(maker, "nvidia" | "amd" | "other").then_some(Self { nvidia: maker == "nvidia", amd: maker == "amd", rdna2, going_on, cleaned, lanes, rays }).ok_or(())
    }
}

/// The renderer's number of a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Stage {
    Quad = 0,
    Vertex = 1,
    Pixel = 2,
    Compute = 3,
    Mesh = 4,
}

/// A program for the pack.
pub struct Made {
    pub hash: u64,
    pub stage: Stage,
    pub bindings: Vec<u8>,
    pub code: Vec<u8>,
    /// It is one we wrote.
    pub ours: bool,
    /// Its form: [`USUAL`], [`JOINED`], [`PLAIN`], [`PACKED`] or [`ONE_WAY`].
    pub form: u8,
}

pub const USUAL: u8 = 0;
/// Half of a pair that hands on only what is read: a pixel program under its hash, or a mesh program under a key ([`numbered`]). What it binds
/// stands with the usual form.
pub const JOINED: u8 = 2;
/// A program of [`REFUSED`] without the pack's own clean-up (`emit::without_lean`), for a driver that refuses its usual form. Its code alone: what
/// it binds stands with that.
pub const PLAIN: u8 = 3;
/// Half of a pair whose two adjacent 4-column `f32` linear attributes hold unpacked `f16` halves and are packed into one `i32` constant attribute
/// (`darner_shader::emit::handed::with_packed_halves`). Its code alone: what it binds stands with the usual form.
pub const PACKED: u8 = 4;
/// A program of [`WAYS`] whose loops have one way out (`emit::with_one_way_out`), for AMD's cards of the RX 6000 kind on Windows. Its code alone: what
/// it binds stands with the usual form, which the renderer takes under Wine and where the player wants it (`DARNER_ONE_WAY_OUT=0`).
pub const ONE_WAY: u8 = 5;

/// The programs that have more lanes on an RX 6600 at once with one way out of their loops, by AMD's offline compiler for Windows. (Thirteen more come
/// out otherwise and gain no lanes; they stay.)
const WAYS: [u64; 4] = [
    0x5772_4872_8544_d74b, // the light put together: 93 vector registers, then 72
    0x743d_2704_6a43_14fb, // the last gathering of the indirect light, one of its kinds: 80, then 64
    0x8cb2_7ccf_2d50_c606, // the screen probes' light evened out: 167, then 126
    0xe9f0_44cc_2135_ac16, // the light put together, with fog: 93, then 72
];

/// Whether a pack for `card` has program `hash` in the form [`ONE_WAY`] too.
fn has_one_way(card: Card, hash: u64) -> bool {
    card.rdna2 && WAYS.contains(&hash)
}

/// Isolated 1-to-1 `(mesh, pixel)` pairs checked for half-pair packing on each player's PC from their own game files.
const PACKED_PAIRS: [(u64, u64); 2] = [
    (0xdf4b_2c77_98c1_4c90, 0xd9fc_b8a4_425f_c59b),
    (0xa6a6_702e_5c2a_8ba9, 0x43fc_2af1_f709_20f1),
];

fn is_packed_pair(hash: u64, stage: Stage) -> bool {
    PACKED_PAIRS.iter().any(|&(m, p)| (stage == Stage::Mesh && hash == m) || (stage == Stage::Pixel && hash == p))
}

/// The 32 forms of the pass that gathers the light of lamps. Some older drivers of NVIDIA's refuse all of them on RTX 30 and 40 cards, at every start
/// (0x8007000E after a fifth of a second; Windows' word for it is memory, of which there is enough). The same drivers take them from Darner's classic
/// way, whose converter does not run that clean-up.
const REFUSED: [u64; 32] = [
    0x0679_6b9a_23b4_a7b1, 0x0d6e_8ac9_3cce_a91b, 0x13f1_8b27_1bfd_aca6, 0x1ac5_f634_86c4_698b,
    0x20ab_5ea4_4cad_8dca, 0x2d1a_812e_23c2_b70f, 0x2dc1_a067_9103_6e46, 0x4a88_a973_2b2f_30c4,
    0x4c97_c2ac_777e_bc3c, 0x4c9c_d93d_98b9_347f, 0x4fed_4bf6_248d_bea2, 0x5429_17a7_b1af_4dcd,
    0x5b91_9f37_8a79_b1a1, 0x5e19_7ce9_5da2_d6ad, 0x6697_dff1_5287_e544, 0x7398_df71_d31f_c190,
    0x782e_8e19_cfa2_1ce1, 0x7a07_1f90_6f98_311b, 0x8d08_99ce_5fcf_72a7, 0x9523_3550_c259_a69e,
    0x962a_7cfc_5520_cf4f, 0x9c15_f00b_c280_65f6, 0xa998_3f75_e1e9_74a1, 0xab8b_d5a9_904b_af76,
    0xb461_7349_31c9_23ed, 0xb90a_d53e_a8b0_86b0, 0xc5c4_a7e3_1b5a_a399, 0xd193_4235_b4c1_a802,
    0xdafa_edf3_b3cf_3c09, 0xe510_f34f_4e2a_badb, 0xe71c_92f2_a86c_8760, 0xfb25_1bdc_3c45_0bd3,
];

/// One that could not be made. `stage` is not known of what is no program at all.
#[derive(Clone, Debug)]
pub struct Missing {
    pub hash: u64,
    pub stage: Option<Stage>,
    pub why: String,
}

#[derive(Default, Debug)]
pub struct Went {
    /// How many of each stage, by its number, and how many of all are ours.
    pub made: [usize; 5],
    pub ours: usize,
    /// Joined forms, of mesh and of pixel programs.
    pub joined: usize,
    /// Plain forms.
    pub plain: usize,
    /// Half-pair packed forms.
    pub packed: usize,
    /// Of all, those a start before this one had made.
    pub kept: usize,
    /// Of all, those the pack of the version before had, which come out the same.
    pub taken: usize,
    pub missing: Vec<Missing>,
}

/// Every different container in the files of the game in folder `game`, with its [`hash`], in one order whichever thread was first.
pub fn of_game(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, |_| true)
}

/// Those of [`of_game`] whose programs have a raw form ([`has_raw`]).
pub fn of_game_raw(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, has_raw)
}

fn of_game_where(game: &Path, threads: usize, wanted: impl Fn(u64) -> bool + Sync) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    let all = Mutex::new(Vec::new());
    darner_archive::each(&darner_archive::files(game)?, threads, |s| {
        if !wanted(s.hash) {
            return;
        }
        let one = (s.hash, s.container.to_vec());
        all.lock().unwrap_or_else(|e| e.into_inner()).push(one);
    })?;
    let mut all = all.into_inner().unwrap_or_else(|e| e.into_inner());
    all.sort_unstable_by_key(|c| c.0);
    Ok(all)
}

/// What a program is called: as the renderer does (`render/created.rs`).
pub fn hash(container: &[u8]) -> u64 {
    u64::from_be_bytes(*blake3::hash(container).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// Says for which card programs are made from now on, in the whole process, and how the renderer lays out its heap.
pub fn set_card(card: Card) {
    emit::set_view_heap_limit(LAST_VIEW);
    emit::set_view_title_limit(NULL_VIEW);
    emit::set_no_root_lists();
    emit::set_no_rr();
    emit::set_host_nvidia(card.nvidia);
    emit::set_host_amd(card.amd);
    emit::set_radeon(card.amd.then_some(match (card.rdna2, card.going_on) {
        (true, false) => emit::Radeon::Rdna2,
        (true, true) => emit::Radeon::Rdna2GoingOn,
        (false, _) => emit::Radeon::Later,
    }));
    // (Intel's Arc A series has none, and refused two programs in five for asking.)
    emit::set_host_sparing_barycentrics(!card.nvidia && !card.amd);
    emit::set_host_max_wave(card.lanes);
    // (Compared with a ready pack's on this kind of card alone.)
    emit::set_lean(card.nvidia);
    emit::set_tidy(card.tidied());
    // (Without them such a card refuses a program that has one, whatever else that does.)
    emit::set_host_ray_queries(card.rays);
}

fn native(container: &[u8]) -> Result<NativeProgram, String> {
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let part = c.part(FourCC::DXIL).ok_or("no program in it")?;
    let all = darner_shader::native_programs(part.data).map_err(|e| e.to_string())?;
    all.into_iter().find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms)).ok_or_else(|| "no program of a stage the renderer has".to_owned())
}

/// Runs a step of the converter; a panic in it is that program's fault alone.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|e| {
        let said = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied());
        Err(format!("the converter gave up: {}", said.unwrap_or("no reason")))
    })
}

/// Runs `f` with what a program names at fixed places of its tables in the root signature, or with all of it behind the tables' lists: the
/// renderer serves both. In either, lanes that take turns in a loop ask their own half of the console's wave alone (`emit::with_own_turns`).
fn bound<R>(rooted: bool, f: impl FnOnce() -> R) -> R {
    emit::with_own_turns(|| emit::with_rooted(rooted, || emit::with_tables(rooted, f)))
}

/// Programs whose reads of group memory stay inside it in the lanes without work too (`emit::with_idle_lds_reads`), beside those the converter
/// has such a rule for itself. All in which such a lane's address is what its register last held (a float's bits, or a row of the picture): what a
/// card does at such a read is its own affair. Among them is the shadow mask builder with the hair looked up in the picture, for whole tiles
/// (0x2889) and for those with hair alone (0x888a). The engine takes these two in place of the usual ones, which have the rule, with some of the
/// shadow settings raised; a card stopped for good in the second.
const IDLE_READS: [u64; 26] = [
    0x070a_5e1b_3f1b_d670, 0x0ffd_3b91_1e35_e7d0, 0x105a_79da_d3c5_dfbf, 0x1127_6d0c_8bbe_180a, 0x1e39_de85_388c_6540, 0x24a8_3bd1_f400_880f,
    0x2889_c213_28c6_9e58, 0x2da4_beb3_8650_9b77, 0x38a6_5783_327c_30b6, 0x3931_481a_3e2f_f49f, 0x3b4f_6eb5_edb7_9848, 0x3c9d_23fa_83d6_3d43,
    0x3eed_5349_5087_63fb, 0x4031_c6c0_5fa7_ec48, 0x407d_9e8a_4dae_72e5, 0x5787_51e8_c166_1b17, 0x5c62_24a6_bc3a_4066, 0x6b1e_c09d_ad51_d662,
    0x7031_554d_409c_394f, 0x888a_f37a_584a_cf98, 0x926c_46ba_b3b8_6bd6, 0x95ef_e597_345a_9e17, 0x98fe_f92f_7a6d_825e, 0x9b0e_0aa2_2013_6c9b,
    0xb208_a056_b297_b48d, 0xc41e_e784_53b1_eed8,
];

/// The same for fifty-one more: sums and mips over a group, the reflections' resolves, the screen probes, the particles' makers. Found by Mandy
/// (commit 9ed213056 by OreoFR, GPL-3.0-or-later), which followed the address of every read lanes outside EXEC come to, in all programs.
const IDLE_SINCE: [u64; 51] = [
    0x0494_59e0_c78e_0d50, 0x04e3_6794_ef6f_df63, 0x0687_86c4_b7e0_4851, 0x06cf_47db_d768_27cd, 0x0a5d_4f90_47b3_dce4, 0x1069_ceb5_74bc_92ca,
    0x17e7_3620_4a05_a105, 0x18d9_57e6_2926_ed3e, 0x1963_cfb4_71a3_cf19, 0x2bed_88a0_3a2f_5558, 0x34d8_8edf_583f_3778, 0x369c_be90_6ea7_2764,
    0x3999_8898_c908_89b2, 0x407e_ca66_9212_d400, 0x441c_0b39_40dd_fa2d, 0x4e9b_58cc_637d_9272, 0x5053_352a_c437_0ca1, 0x57f1_b81d_e55c_2842,
    0x5e3d_d99e_0f06_7aee, 0x6547_aeee_f562_cc81, 0x7805_46be_ec57_8f2c, 0x7842_e2ce_8ccd_9280, 0x9662_5151_12a3_f961, 0x9fe7_1156_6bec_0d0a,
    0xa09f_0c1f_ae2b_5ca3, 0xa40a_e275_9463_1121, 0xa4cb_3ce5_27ad_8569, 0xae0d_eeaf_e219_c15c, 0xaeac_9d88_0daf_f3ba, 0xc042_a10e_d342_8758,
    0xc907_4ed5_3445_fd20, 0xcd5a_af9c_a7c2_d8ee, 0xcdaa_46da_629c_a631, 0xcf76_6305_7382_2d04, 0xd24a_d002_f525_0958, 0xd2ac_c0ba_d489_16d2,
    0xd44a_a899_b31c_6491, 0xd894_b34b_8007_0ea1, 0xd89f_f746_914b_8cf7, 0xdd4e_462e_22e1_7379, 0xe328_f21c_870d_6a84, 0xe451_7260_2f62_80b6,
    0xe52a_6557_e730_c889, 0xe5d3_e62b_d4df_c1fb, 0xe724_89e9_4f2e_167a, 0xedb8_e662_37fc_38e6, 0xf38f_8343_9083_b9ef, 0xfcbb_2e25_040a_325b,
    0xfcd8_b294_ee41_c57f, 0xfd83_93c7_f4e0_e3da, 0xffa3_a764_5374_474b,
];

/// The program with a group's wait in a loop its lanes leave one after the other (`emit::with_own_turns`): the projected decals' tiles.
const TURNS: u64 = 0x1f1f_bd86_759b_3da2;

/// Programs that count in a table's buffer of 32-bit integers which they also read by its format (`emit::with_typed_counts`): the renderer's view
/// of such a buffer is a typed one, and what a card does at a raw count through that is its own affair. Among them are all the shadow mask
/// builders, which count the rays they ask for: most once for a tile; those of [`IDLE_READS`] that look the hair up in the picture once for every
/// light, and a card stopped for good in one of them with that rule too.
const COUNTS: [u64; 29] = [
    0x002e_93a6_cc2a_a355, 0x07c9_3bfb_77fe_cebb, 0x0a5e_cfee_6b79_e13b, 0x0e64_f14f_ae06_0d04, 0x12b0_005a_30bc_18a9, 0x208e_39fa_fbdf_639d,
    0x2889_c213_28c6_9e58, 0x29cb_081b_31c4_db70, 0x321c_c098_721d_9ca3, 0x3a3c_2b3f_2364_d207, 0x4760_8b6c_1315_2cd1, 0x4e81_6e1e_f600_ddcf,
    0x559d_9f01_84e1_5fe3, 0x5a51_983c_7d66_607b, 0x5cf0_0dc3_9042_edaf, 0x5ff1_c28e_b259_04c0, 0x68c2_568a_d0d4_f2eb, 0x715d_a27a_0501_263f,
    0x888a_f37a_584a_cf98, 0x96cc_b14e_f981_fd85, 0x9db6_8c45_6da0_163f, 0xb53d_d5ba_ea7a_c7da, 0xba8d_7e91_86d1_3c60, 0xbc76_c37f_9fa3_672b,
    0xd1cd_aec0_1e13_4e40, 0xdbdb_f362_9872_7135, 0xe4a6_014f_583d_79c2, 0xe6ac_855a_4cdd_b16d, 0xeb9a_057a_81d1_8c42,
];

/// Programs in which the two halves of a console wave go by one answer where they load for themselves what a branch asks and wait for each other
/// behind it (`emit::with_agreed_branches`): the shadow mask builders, which go through the list of lights. The title's processor writes one of two
/// such lists while the card may still read the other, and a half that found another number there than its other half left that waiting for good.
const AGREED: [u64; 5] =
    [0x0a5e_cfee_6b79_e13b, 0x12b0_005a_30bc_18a9, 0x2889_c213_28c6_9e58, 0x888a_f37a_584a_cf98, 0xbc76_c37f_9fa3_672b];

/// The program that puts freed places of the visibility heap together, both builds of it. It goes as many rounds as the number of its lists has
/// bits, with a wait of the whole group in each, and takes that number from the frame's constants without a look: of 0 the lowest set bit is -1,
/// and it goes 4,294,967,295 rounds. No card gets through with that. (`emit::with_first_bits_of_nothing`: none then, and there is nothing to do.)
const ROUNDS: [u64; 2] = [0x8bb2_72e7_63f7_6148, 0x91ca_f91c_fd11_d512];

/// The programs that write and read the lists of lighting tiles, whose word has room for wider pictures now (the converter's own rules:
/// `by_hash/code.rs`, "Lighting tiles"). All or none: a list of the one kind means nothing to a program of the other.
const TILES: [u64; 34] = [
    0x1250_dc06_56b3_c091, 0x1782_9ac7_1aab_4e8d, 0x191e_caed_66ee_a3b1, 0x1d44_a723_bdeb_bf27, 0x20b7_8ee1_2ecd_b57d, 0x2219_25bf_9ed4_e06e,
    0x22f3_f0f7_4693_bff9, 0x240c_b516_c1af_0bc3, 0x31d7_0320_7b51_549a, 0x466e_c41d_3f9d_24c0, 0x4e9b_58cc_637d_9272, 0x534b_3645_dd34_4ab2,
    0x56f3_bf2d_9388_e5a7, 0x65de_113e_23fa_4fdd, 0x693d_1d78_7d4a_22eb, 0x7ec1_22fc_9eed_f367, 0x804b_342c_b4b9_d1e9, 0x8137_8347_8ebb_80e6,
    0x922e_1d0e_e1e1_9a85, 0xa1b2_0bc4_7e3c_9597, 0xa41f_0b55_3a07_e79d, 0xab54_55fc_6abb_804f, 0xabd7_a221_0689_8c66, 0xafee_a48b_bb99_13ad,
    0xb4b0_4272_3270_7598, 0xb8f3_f797_9d6b_bc50, 0xbe6c_e5d8_49d5_1127, 0xce79_e9eb_a7ae_0348, 0xd7db_5773_1ada_919b, 0xe8c9_6235_8d86_2e3f,
    0xf133_e35e_fed2_a48a, 0xfa0b_d10a_35bf_ef3c, 0xfb51_5ca9_5d69_4c18, 0xffd9_788b_a9fe_c033,
];

/// The program that writes the light grid, by the view's true size now (the converter's own rules: `by_hash/code.rs`, "Light grid").
const GRID: u64 = 0x5ad3_a82b_1c3c_c63a;

/// The program that lights by the lamps: one lane of its group writes the place of a lamp's shadow in the group's memory and all read it, with
/// nothing between that says they see it (`emit::with_fenced_lds`).
const FENCED: u64 = 0x5cf0_0dc3_9042_edaf;

/// The pixel programs that discard at the loops' limit alone, as they were found in an NVIDIA card's pack. That discard kept the word from them
/// that the depth may be tested first; it does no more (`emit`, `lean_writes_outputs_alone`). One that is not named here is as it was, and right.
static STOPS: [u64; 674] = include!("stops.rs");

/// The compute programs with a loop that is left by its own end at the limit now, not out of the middle of the program (`emit/leave.rs`), as
/// `darner shader-prints` found them for four kinds of card.
static LOOPS: [u64; 1310] = include!("loops.rs");

/// The programs that choose the far trees and plants, whose halves wait for each other before a group is taken off the count (the
/// converter's own rules: `by_hash/code.rs`, "The far trees and plants").
const PLANTS: [u64; 6] =
    [0x1c4b_3c05_47e3_e6fa, 0x651c_3e09_4924_61e5, 0x038b_dace_6570_bb21, 0x508b_d37c_5156_bbe2, 0xa808_75c4_2562_d595, 0x6798_8243_e32a_d516];

/// The program that lights what a ray hits, whose glass is clear or solid by the level its texture is read at (`emit::with_samplers_for_rays`).
const GLASS: u64 = 0x2302_56e2_0bfd_61ab;

/// The paint of cars with a pattern on them. They read the pattern's mask and cut it off at a limit, and with many texels along a slant a thin line is
/// so pale that all of it is cut away. So they read as the title describes its samplers (`emit::with_samplers_as_described`). In the order of their numbers.
const PATTERNS: [u64; 55] = [
    0x012a_82c0_89af_d62f, 0x065e_73bd_90e8_4f53, 0x0733_0ba2_0a63_42dd, 0x0985_df64_32c9_f8ad, 0x0a95_d1bb_9f84_aaeb, 0x0ba6_ba15_1868_9d88,
    0x0cd6_a505_c841_5dd0, 0x0d28_ae16_0c9e_5a6b, 0x1156_104e_df8d_c9a2, 0x12b5_b5f4_f31e_dfe6, 0x144c_ac75_92e5_aeb9, 0x166f_b96b_4a45_84e0,
    0x1907_32d6_0fdd_ba88, 0x2439_dd6b_9a61_b29e, 0x353b_3016_091a_e982, 0x3e19_6174_b56e_c82c, 0x3e50_f26a_f67d_c3af, 0x4327_32f9_8f99_efad,
    0x49e9_7226_0733_15f2, 0x4b3d_2c8f_7a15_e7a1, 0x4b57_2ca3_9bda_8b09, 0x4dd6_371f_017b_eced, 0x5107_e499_c276_4268, 0x55d0_d745_346d_a34c,
    0x57d9_ad2e_fb77_ffc4, 0x5929_3999_0765_7ce3, 0x5f39_b72d_cf69_8fe2, 0x6412_fbae_d77d_d639, 0x64b5_7f58_dd7e_a084, 0x64e7_c5ab_8f17_e470,
    0x670d_9901_5494_8940, 0x687c_4d95_8d91_8550, 0x6d53_242b_6f1a_62c6, 0x77dc_d54f_0a46_e795, 0x77e1_6481_458e_c8e1, 0x7cde_9dbd_36a4_8d0c,
    0x80f5_d53c_4a14_4871, 0x8d14_ce4f_82fa_e8c5, 0x8d4c_1719_c605_b3cb, 0x9454_2f36_dc21_e7db, 0xb3e1_8290_c534_283d, 0xc421_da89_dcdc_9cf2,
    0xc7f3_33cc_10f0_910a, 0xc8ef_e29f_7e4b_0685, 0xcaa3_e803_418e_80e9, 0xcb22_17ce_e600_0a61, 0xd2f0_cfc1_90f1_731f, 0xde94_fbab_b023_c1c0,
    0xe59d_d740_fd84_53ed, 0xf015_e3de_1efb_27b2, 0xf07c_8cb1_b545_f986, 0xf640_42c1_170d_2109, 0xf87c_c0fc_a6d1_4ba9, 0xfc0a_6458_8899_7237,
    0xfef1_fe8b_e5ec_c566,
];

/// The program that evens out the shadows' tiles, whose loop has the bound of its array now (the converter's own rule: `emit/tile_balance.rs`).
const BALANCE: u64 = 0x7b2c_3c1d_b229_8f44;

/// The first look back of the reflections in glass, where a group with little glass is read whole (the converter's own rules: `by_hash/code.rs`).
const PANES: u64 = 0x3499_2f2b_65a7_89a5;

/// Three that come out otherwise since a subnormal constant proves nothing about a sum (`emit/bitcode/opt/lean.rs`): found by comparing whole packs.
const SUBNORMAL: [u64; 3] = [0x7421_5959_5de9_348f, 0xb732_4d93_c0a2_2cfd, 0xe9cd_8f41_b9ec_3aa5];

/// What brings the light of the screen's probes to the pixels: one with no probe that faces its way is not black any more (`by_hash/code.rs`).
const PROBES: u64 = 0x4078_fdca_3135_1a73;

/// The road material, whose layers' normals are read with gradients made above their branches now (`emit/bitcode/opt/more/road.rs`).
const ROAD: u64 = 0xd4f7_cbbb_f181_e452;

/// Whether the converter makes program `hash` otherwise than for the pack of the version before.
fn anew(hash: u64) -> bool {
    IDLE_SINCE.contains(&hash) || COUNTS.contains(&hash) || TILES.contains(&hash) || AGREED.contains(&hash) || ROUNDS.contains(&hash) || PLANTS.contains(&hash) || [GRID, FENCED, GLASS, BALANCE, PANES, PROBES, ROAD].contains(&hash) || LOOPS.binary_search(&hash).is_ok() || STOPS.binary_search(&hash).is_ok() || PATTERNS.binary_search(&hash).is_ok() || SUBNORMAL.contains(&hash) || emit::has_light_in_order(hash) || emit::has_thirds(hash) || emit::has_wide_lens(hash) || emit::has_told_strands(hash)
}

/// Runs `f` with the rules for program `hash` alone.
fn by_program<R>(hash: u64, f: impl FnOnce() -> R) -> R {
    emit::with_idle_lds_reads(IDLE_READS.contains(&hash) || IDLE_SINCE.contains(&hash), || {
        emit::with_typed_counts(COUNTS.contains(&hash), || {
            emit::with_agreed_branches(AGREED.contains(&hash), || {
                emit::with_fenced_lds(hash == FENCED, || {
                    emit::with_samplers_for_rays(hash == GLASS, || {
                        emit::with_samplers_as_described(PATTERNS.binary_search(&hash).is_ok(), || emit::with_first_bits_of_nothing(ROUNDS.contains(&hash), f))
                    })
                })
            })
        })
    })
}

/// Whether program `hash` has a raw form: for Ray Reconstruction, which wants every ray of a frame as it is, the reflections' rays get numbers of
/// their own for each pixel and frame, and none is left out (`emit::with_raw_rays`; from VODKA, by Beer, GPL-3.0-or-later). The programs of the
/// light have one whose random numbers go through their places in order.
pub fn has_raw(hash: u64) -> bool {
    emit::has_raw_rays(hash)
}

/// The program of `container` as the renderer wants it, a pixel program also with the quad mask. A mesh program that hands on more than a
/// PC's may hands on the position alone; [`joined`] makes its others. `behind_mesh`: a pixel program that may stand behind a mesh program
/// ([`behind_meshes`]). ([`set_card`] first.)
pub fn program(hash: u64, container: &[u8], behind_mesh: bool) -> Vec<Result<Made, Missing>> {
    form(hash, container, false, behind_mesh)
}

/// The raw form of a program that has one ([`has_raw`]).
pub fn raw_program(hash: u64, container: &[u8]) -> Vec<Result<Made, Missing>> {
    if !has_raw(hash) {
        return vec![Err(Missing { hash, stage: None, why: "it has no raw form".to_owned() })];
    }
    form(hash, container, true, false)
}

/// Our own code for a program, in the form that takes its things from root tables where the translation beside it has all that form was written for, else
/// in the one that finds them in the heap: a program less in the pack is worse than a slower one.
fn put_own(
    own: &ours::Ours,
    tabled: impl FnOnce() -> Result<HostShader, String>,
    heap: impl FnOnce() -> Result<HostShader, String>,
) -> Result<(HostShader, Vec<bindings::Structure>), String> {
    if own.has_registers()
        && let Ok(host) = tabled().and_then(|host| own.put_into_registers(host))
    {
        return Ok((host, Vec::new()));
    }
    own.put_into(heap()?)
}

fn form(hash: u64, container: &[u8], raw: bool, behind_mesh: bool) -> Vec<Result<Made, Missing>> {
    let native = match guarded(|| native(container)) {
        Ok(native) => native,
        Err(why) => return vec![Err(Missing { hash, stage: None, why })],
    };
    let translated = |quad: bool, rooted: bool| {
        let made = || if quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
        let bound = || by_program(hash, || emit::with_unknown_rows(behind_mesh, || bound(rooted, made)));
        guarded(|| if raw { emit::with_raw_rays(bound) } else { emit::with_light_in_order(bound) }.map_err(|e| e.to_string()))
    };
    let whole = |stage| -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let finish = |host: HostShader, structures: &[bindings::Structure], ours| {
                Ok(Made { hash, stage, bindings: bindings::written(&host, &native, structures)?, code: host.dxil, ours, form: USUAL })
            };
            // (With the quad mask it is the translation's: ours leave no pixels out.)
            let own = ours::of(hash, native.stage).filter(|_| stage != Stage::Quad);
            if raw && own.is_some() {
                return Err("ours has no raw form".into());
            }
            match own {
                Some(own) => {
                    let (host, structures) = put_own(
                        own,
                        || translated(false, true),
                        || translated(false, false).or_else(|why| own.interface(&native).map_err(|e| format!("{why}; {e}"))),
                    )?;
                    finish(host, &structures, true)
                }
                None if stage == Stage::Mesh && too_much(container)? => finish(handed::with(Vec::new(), || translated(false, true))?, &[], false),
                None => finish(translated(stage == Stage::Quad, true)?, &[], false),
            }
        };
        made().map_err(|why| Missing { hash, stage: Some(stage), why })
    };
    match native.stage {
        HwStage::Vs => vec![whole(Stage::Vertex)],
        HwStage::Ms => vec![whole(Stage::Mesh)],
        HwStage::Cs => vec![whole(Stage::Compute)],
        _ => vec![whole(Stage::Pixel), whole(Stage::Quad)],
    }
}

/// The plain form of program `hash`, whose usual form is `usual`: only where the renderer can bind the same for it.
fn plain(hash: u64, container: &[u8], usual: &Made) -> Result<Made, Missing> {
    let made = || {
        let native = guarded(|| native(container))?;
        let translate = || by_program(hash, || emit::translate(container));
        let host = guarded(|| emit::without_lean(|| bound(true, translate)).map_err(|e| e.to_string()))?;
        if bindings::written(&host, &native, &[])? != usual.bindings {
            return Err("its plain form binds something else".to_owned());
        }
        Ok(Made { hash, stage: usual.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: PLAIN })
    };
    made().map_err(|why| Missing { hash, stage: Some(usual.stage), why })
}

fn packed(hash: u64, stage: Stage, container: &[u8], usual: &Made, behind_mesh: bool) -> Result<Made, String> {
    let native = guarded(|| native(container))?;
    let translate = || by_program(hash, || emit::translate(container));
    let bound = || emit::with_light_in_order(|| emit::with_unknown_rows(behind_mesh, || bound(true, translate)));
    let (host, applied) = handed::with_packed_halves_checked(|| guarded(|| bound().map_err(|e| e.to_string())));
    let host = host?;
    if !applied {
        return Err(format!("packed {hash:016x} ({stage:?}): half-pair rule did not apply"));
    }
    if bindings::written(&host, &native, &[])? != usual.bindings {
        return Err(format!("packed {hash:016x} ({stage:?}): its packed form binds something else"));
    }
    Ok(Made { hash, stage, bindings: Vec::new(), code: host.dxil, ours: false, form: PACKED })
}

/// The form of program `hash` whose loops have one way out.
fn one_way(hash: u64, container: &[u8], usual: &Made) -> Result<Made, String> {
    let native = guarded(|| native(container))?;
    let translate = || by_program(hash, || emit::with_one_way_out(|| emit::translate(container)));
    let host = guarded(|| emit::with_light_in_order(|| bound(true, translate)).map_err(|e| e.to_string()))?;
    if bindings::written(&host, &native, &[])? != usual.bindings {
        return Err(format!("{hash:016x}: its form with one way out of its loops binds something else"));
    }
    if host.dxil == usual.code {
        return Err(format!("{hash:016x}: its loops are as they were"));
    }
    Ok(Made { hash, stage: usual.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: ONE_WAY })
}

fn too_much(container: &[u8]) -> Result<bool, String> {
    guarded(|| handed::too_much(container).map_err(|e| e.to_string()))
}

/// The key of the `n`th joined form of mesh program `hash` that a pack made here has, as `render/joined.rs` looks for it.
pub fn numbered(hash: u64, n: u32) -> u64 {
    hash ^ u64::from_le_bytes(*blake3::hash(&n.to_le_bytes()).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// A program that may stand in a pair.
struct Whole<'c> {
    container: &'c [u8],
    /// What its usual form binds, by its stage; the renderer binds that for its other form too.
    binds: Vec<(Stage, Vec<u8>)>,
    /// The values it hands on (a mesh program) or takes (a pixel program), as the console's program declares them.
    declares: Vec<Value>,
    /// Those a pixel program reads.
    reads: Vec<Value>,
}

/// One half of a pair to make: a mesh or a pixel program with only what is read.
struct Half<'a> {
    hash: u64,
    stage: Stage,
    of: &'a Whole<'a>,
    reads: &'a [Value],
}

impl Half<'_> {
    fn made(&self) -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let container = self.of.container;
            let usual = self.of.binds.iter().find(|b| b.0 == self.stage).ok_or("its usual form is missing")?;
            let native = guarded(|| native(container))?;
            let translate = || if self.stage == Stage::Quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
            let bound = || emit::with_unknown_rows(self.stage != Stage::Mesh, || bound(true, translate));
            let host = handed::with(self.reads.to_vec(), || guarded(|| bound().map_err(|e| e.to_string())))?;
            if bindings::written(&host, &native, &[])? != usual.1 {
                return Err("it binds something else than the usual form".to_owned());
            }
            Ok(Made { hash: self.hash, stage: self.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: JOINED })
        };
        made().map_err(|why| Missing { hash: self.hash, stage: Some(self.stage), why: format!("half of a pair: {why}") })
    }
}

/// The pairs that need it, of `large` (mesh programs that hand on too much) and `pixels`: each mesh program once for every set of values read
/// behind it, and each pixel program once.
///
/// Which programs the game puts together stands in its pipelines, and at a first start nobody has seen those. But the game compiles the two
/// of a pair together: the pixel program declares the very values the mesh program hands on. That finds all 85 pairs a list of 99,168 of its
/// pipelines has, and some that never come.
fn pairs<'a>(large: &'a BTreeMap<u64, Whole<'a>>, pixels: &'a HashMap<u64, Whole<'a>>, missing: &mut Vec<Missing>) -> Vec<Half<'a>> {
    let mut by_values: BTreeMap<&[Value], Vec<u64>> = BTreeMap::new();
    pixels.iter().for_each(|(&hash, p)| by_values.entry(&p.declares).or_default().push(hash));
    let (mut out, mut behind) = (Vec::new(), BTreeSet::new());
    for (&hash, of) in large {
        let mut forms = BTreeMap::new();
        for pixel in by_values.get(&of.declares[..]).into_iter().flatten() {
            match guarded(|| handed::columns(of.container, &pixels[pixel].reads).map_err(|e| e.to_string())) {
                Ok(columns) => {
                    forms.entry(columns).or_insert(&pixels[pixel].reads[..]);
                    behind.insert(*pixel);
                }
                Err(why) => missing.push(Missing { hash, stage: Some(Stage::Mesh), why }),
            }
        }
        out.extend(forms.into_values().map(|reads| Half { hash, stage: Stage::Mesh, of, reads }));
    }
    for hash in behind {
        let of = &pixels[&hash];
        out.extend([Stage::Pixel, Stage::Quad].map(|stage| Half { hash, stage, of, reads: &of.reads }));
    }
    out
}

/// The pixel programs of `containers` that may stand behind a mesh program: those that take the very values one hands on, as in [`pairs`].
/// That finds every one of the 35,580 pairs in a list of the game's pipelines, and leaves out the interface's programs, which stand in many. One
/// that cannot be read counts as such.
fn behind_meshes(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let (handed_on, takes) = (Mutex::new(BTreeSet::new()), Mutex::new(Vec::new()));
    let look = |n: usize| {
        let (hash, container) = containers[n];
        let values = |outputs| guarded(|| handed::declared(container, outputs).map_err(|e| e.to_string())).ok();
        match guarded(|| native(container)).map(|native| native.stage) {
            Ok(HwStage::Ms) => handed_on.lock().unwrap_or_else(|e| e.into_inner()).extend(values(true)),
            Ok(HwStage::Ps) => takes.lock().unwrap_or_else(|e| e.into_inner()).push((hash, values(false))),
            _ => {}
        }
    };
    each(containers.len(), threads, &look, &|_| ())?;
    let handed_on = handed_on.into_inner().unwrap_or_else(|e| e.into_inner());
    let takes = takes.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(takes.into_iter().filter(|(_, values)| values.as_ref().is_none_or(|v| handed_on.contains(v))).map(|(hash, _)| hash).collect())
}

/// Where a program lies in the pack.
#[derive(Clone, Copy)]
struct Entry {
    code: u32,
    at: u64,
    bindings: u32,
    /// The first bytes of a digest of both: whether what a stopped start left is what it wrote.
    mark: [u8; 24],
}

impl Entry {
    fn bytes(&self, (hash, stage, form): (u64, Stage, u8)) -> [u8; ENTRY as usize] {
        let mut out = [0; ENTRY as usize];
        out[..8].copy_from_slice(&hash.to_le_bytes());
        (out[8], out[9]) = (stage as u8, form);
        out[12..16].copy_from_slice(&self.code.to_le_bytes());
        out[16..24].copy_from_slice(&self.at.to_le_bytes());
        out[24..48].copy_from_slice(&self.mark);
        out[48..52].copy_from_slice(&self.bindings.to_le_bytes());
        out
    }

    fn read(row: &[u8; ENTRY as usize]) -> Option<((u64, Stage, u8), Self)> {
        let word = |at: usize| u32::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let long = |at: usize| u64::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let stage = [Stage::Quad, Stage::Vertex, Stage::Pixel, Stage::Compute, Stage::Mesh].into_iter().find(|&s| s as u8 == row[8])?;
        Some(((long(0), stage, row[9]), Self { code: word(12), at: long(16), bindings: word(48), mark: *row[24..].first_chunk().expect("inside a row") }))
    }
}

fn mark(bindings: &[u8], code: &[u8]) -> [u8; 24] {
    let mut digest = blake3::Hasher::new();
    digest.update(bindings).update(code);
    *digest.finalize().as_bytes().first_chunk().expect("thirty-two are more")
}

/// The pack as it grows: the programs behind a list that is written last, and beside it the rows of that list as they come (`journal`), so that
/// another start goes on behind the last program that is whole.
struct Pack {
    path: PathBuf,
    file: File,
    journal: File,
    at: u64,
    list: BTreeMap<(u64, Stage, u8), Entry>,
}

impl Pack {
    fn open(work: &Path, card: Card) -> std::io::Result<Self> {
        let open = |path: &Path| File::options().read(true).write(true).create(true).truncate(false).open(path);
        let path = work.join(format!("programs-{card}"));
        let (mut file, mut journal) = (open(&path)?, open(&work.join(format!("list-{card}")))?);
        let mut rows = Vec::new();
        journal.read_to_end(&mut rows)?;
        let len = file.metadata()?.len();
        let (mut at, mut whole, mut list) = (HEAD + ENTRY * ROOM, 0, BTreeMap::new());
        file.seek(SeekFrom::Start(at.min(len)))?;
        let mut bytes = Vec::new();
        for row in rows.as_chunks::<{ ENTRY as usize }>().0 {
            let Some((key, entry)) = Entry::read(row) else { break };
            let size = u64::from(entry.bindings) + u64::from(entry.code);
            if entry.at != at || at + size > len {
                break;
            }
            bytes.resize(size as usize, 0);
            file.read_exact(&mut bytes)?;
            let (bindings, code) = bytes.split_at(entry.bindings as usize);
            if mark(bindings, code) != entry.mark {
                break;
            }
            (at, whole) = (at + size, whole + ENTRY);
            // (Pairs are made again: they are numbered in one go. So are the few plain forms.)
            if key.2 == USUAL {
                list.insert(key, entry);
            }
        }
        file.set_len(at)?;
        journal.set_len(whole)?;
        file.seek(SeekFrom::Start(at))?;
        journal.seek(SeekFrom::Start(whole))?;
        Ok(Self { path, file, journal, at, list })
    }

    /// What was made of program `hash` before, if all of it was.
    fn kept(&mut self, hash: u64) -> std::io::Result<Option<Vec<Made>>> {
        let Some(there) = whole_of(|stage| self.list.get(&(hash, stage, USUAL)).copied()) else { return Ok(None) };
        let mut out = Vec::new();
        for (stage, entry) in there {
            let mut bindings = vec![0; entry.bindings as usize];
            let mut code = vec![0; entry.code as usize];
            self.file.seek(SeekFrom::Start(entry.at))?;
            self.file.read_exact(&mut bindings)?;
            self.file.read_exact(&mut code)?;
            let ours = stage != Stage::Quad && ours::has(hash);
            out.push(Made { hash, stage, bindings, code, ours, form: USUAL });
        }
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(Some(out))
    }

    fn put(&mut self, hash: u64, m: &Made) -> std::io::Result<()> {
        if self.list.len() as u64 == ROOM {
            return Err(std::io::Error::other("more programs than its list has room for"));
        }
        let entry = Entry { code: m.code.len() as u32, at: self.at, bindings: m.bindings.len() as u32, mark: mark(&m.bindings, &m.code) };
        let key = (hash, m.stage, m.form);
        self.file.write_all(&m.bindings)?;
        self.file.write_all(&m.code)?;
        self.journal.write_all(&entry.bytes(key))?;
        self.list.insert(key, entry);
        self.at += (m.bindings.len() + m.code.len()) as u64;
        Ok(())
    }

    /// Writes the list and gives the file the name `out`.
    fn finish(mut self, out: &Path) -> std::io::Result<()> {
        let mut head = TAG.to_vec();
        head.extend((self.list.len() as u32).to_le_bytes());
        head.extend([0; 4]);
        self.list.iter().for_each(|(&key, entry)| head.extend(entry.bytes(key)));
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&head)?;
        self.file.sync_all()?;
        drop(self.file);
        std::fs::rename(&self.path, out)
    }
}

/// The programs of `there` that make up a whole one: its only stage, or a pixel program's two forms.
fn whole_of(of: impl Fn(Stage) -> Option<Entry>) -> Option<Vec<(Stage, Entry)>> {
    let of = |stage| of(stage).map(|e| (stage, e));
    let alone = [Stage::Vertex, Stage::Compute, Stage::Mesh].into_iter().find_map(of);
    match (alone, of(Stage::Pixel), of(Stage::Quad)) {
        (Some(one), ..) => Some(vec![one]),
        (None, Some(pixel), Some(quad)) => Some(vec![pixel, quad]),
        _ => None,
    }
}

/// The pack of the version before, made for the same game and card: what comes out of the converter as it stands there is taken from it.
struct Before {
    file: Mutex<File>,
    list: HashMap<(u64, Stage), Entry>,
}

impl Before {
    fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = [0; HEAD as usize];
        file.read_exact(&mut head)?;
        let count = u64::from(u32::from_le_bytes(*head[8..].first_chunk().expect("inside the head")));
        if head[..8] != *TAG || count > ROOM {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut rows = vec![0; (count * ENTRY) as usize];
        file.read_exact(&mut rows)?;
        let rows = rows.as_chunks::<{ ENTRY as usize }>().0.iter().filter_map(Entry::read);
        let fits = |e: &Entry| e.at.checked_add(u64::from(e.bindings) + u64::from(e.code)).is_some_and(|end| end <= len);
        let list = rows.filter(|(key, e)| key.2 == USUAL && fits(e)).map(|((hash, stage, _), e)| ((hash, stage), e)).collect();
        Ok(Self { file: Mutex::new(file), list })
    }

    /// Program `hash` as it stands there, if it is whole and would come out the same.
    fn has(&self, hash: u64) -> Option<Vec<Made>> {
        // (Ours are only copied: always as this version has them.)
        let there = whole_of(|stage| self.list.get(&(hash, stage)).copied()).filter(|_| !ours::has(hash) && !anew(hash))?;
        there.into_iter().map(|(stage, entry)| self.one(hash, stage, entry)).collect()
    }

    fn one(&self, hash: u64, stage: Stage, entry: Entry) -> Option<Made> {
        let mut bindings = vec![0; entry.bindings as usize + entry.code as usize];
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(entry.at)).and_then(|_| file.read_exact(&mut bindings)).ok()?;
        }
        let code = bindings.split_off(entry.bindings as usize);
        (mark(&bindings, &code) == entry.mark).then_some(Made { hash, stage, bindings, code, ours: false, form: USUAL })
    }
}

/// What the threads share.
struct State<'c> {
    pack: Pack,
    went: Went,
    failed: Option<std::io::Error>,
    /// How many joined forms each mesh program has so far.
    forms: HashMap<u64, u32>,
    /// The pixel programs, and the mesh programs that hand on too much: for the pairs.
    pixels: HashMap<u64, Whole<'c>>,
    large: BTreeMap<u64, Whole<'c>>,
}

/// Asked for every program before it goes in; what it refuses is missing.
pub type Check<'a> = &'a (dyn Fn(&Made) -> Result<(), String> + Sync);

impl State<'_> {
    fn add(&mut self, made: Result<Made, Missing>, is_kept: bool) {
        let m = match made {
            Ok(_) if self.failed.is_some() => return,
            Ok(m) => m,
            Err(missing) => return self.went.missing.push(missing),
        };
        let mut key = m.hash;
        if m.form == JOINED && m.stage == Stage::Mesh {
            // (Without a gap, whichever could not be made: so the renderer looks for them.)
            let n = self.forms.entry(m.hash).or_default();
            key = numbered(m.hash, *n);
            *n += 1;
        }
        if !is_kept && let Err(e) = self.pack.put(key, &m) {
            self.failed = Some(e);
            return;
        }
        self.went.made[m.stage as usize] += usize::from(m.form == USUAL);
        self.went.joined += usize::from(m.form == JOINED);
        self.went.plain += usize::from(m.form == PLAIN);
        self.went.packed += usize::from(m.form == PACKED);
        self.went.ours += usize::from(m.ours);
        self.went.kept += usize::from(is_kept);
    }
}

fn checked(made: Result<Made, Missing>, check: Check<'_>) -> Result<Made, Missing> {
    made.and_then(|m| match check(&m) {
        Ok(()) => Ok(m),
        Err(why) => Err(Missing { hash: m.hash, stage: Some(m.stage), why }),
    })
}

/// Runs `one` for every number below `count` on `threads` threads with room for the converter, and tells this thread's `tell` how many are done.
fn each(count: usize, threads: usize, one: &(dyn Fn(usize) + Sync), tell: &dyn Fn(usize)) -> std::io::Result<()> {
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        let work = || {
            loop {
                let n = next.fetch_add(1, Relaxed);
                if n >= count {
                    break;
                }
                one(n);
                done.fetch_add(1, Relaxed);
            }
        };
        let mut all = Vec::new();
        for _ in 0..threads.clamp(1, count.max(1)) {
            match std::thread::Builder::new().name("make-pack".into()).stack_size(STACK).spawn_scoped(s, work) {
                Ok(thread) => all.push(thread),
                // (Those there are do it.)
                Err(e) if all.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        while all.iter().any(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(50));
            tell(done.load(Relaxed));
        }
        Ok(())
    })
}

/// Makes the pack at `out` from `containers`, each with its [`hash`], on `threads` threads. What it has made stays in the folder `work` (on the
/// same disk as `out`), where another start goes on from it. `tell` hears how much of how much is done, from this thread. The file is
/// there whole or not at all; an error is one of the disk, never of a program.
///
/// `before`: the pack the version before made of the same game for the same card. The programs that have not changed since ([`anew`]) come
/// from it; where it cannot be read, all are made. (Where every one of them has changed, whoever knows that gives none.)
pub fn make<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    before: Option<&Path>,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
) -> Result<Went, String> {
    let before = before.and_then(|path| Before::open(path).ok());
    // (The others' programs do not depend on it.)
    let behind = if card.nvidia {
        let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).collect();
        behind_meshes(&containers, threads).map_err(|e| format!("{}: {e}", out.display()))?
    } else {
        HashSet::new()
    };
    let taken = |hash| before.as_ref().and_then(|before| before.has(hash));
    let refused: &[u64] = if card.nvidia { &REFUSED } else { &[] };
    make_of(containers, card, &taken, refused, Some(&behind), work, out, threads, check, tell, &|hash, container| program(hash, container, behind.contains(&hash)))
}

/// [`make`] of programs that did not come with the game's own: what a pixel program of these stands behind cannot be told from them alone (a mod
/// that changes how something looks brings that program and leaves the mesh program in front of it), so each is made as for behind a mesh program.
pub fn make_others<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
) -> Result<Went, String> {
    let refused: &[u64] = if card.nvidia { &REFUSED } else { &[] };
    let pixel = |container: &[u8]| guarded(|| native(container)).is_ok_and(|native| native.stage == HwStage::Ps);
    make_of(containers, card, &|_| None, refused, None, work, out, threads, check, tell, &|hash, container| {
        program(hash, container, card.nvidia && pixel(container))
    })
}

/// [`make`] of the raw forms ([`raw_program`]), each under the program's own hash: a pack to stand beside the other.
pub fn make_raw<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
) -> Result<Went, String> {
    make_of(containers, card, &|_| None, &[], None, work, out, threads, check, tell, &raw_program)
}

#[allow(clippy::too_many_arguments)]
fn make_of<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    taken: &(dyn Fn(u64) -> Option<Vec<Made>> + Sync),
    refused: &[u64],
    behind: Option<&HashSet<u64>>,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
    of_container: &(dyn Fn(u64, &[u8]) -> Vec<Result<Made, Missing>> + Sync),
) -> Result<Went, String> {
    set_card(card);
    let of = |e: std::io::Error| format!("{}: {e}", out.display());
    let mut seen = HashSet::new();
    let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).filter(|c| seen.insert(c.0)).collect();
    // (The pairs, which take as long as a few hundred programs.)
    let total = (containers.len() + containers.len() / 50) as u64;
    let pack = Pack::open(work, card).map_err(of)?;
    let state = Mutex::new(State { pack, went: Went::default(), failed: None, forms: HashMap::new(), pixels: HashMap::new(), large: BTreeMap::new() });
    let hold = || state.lock().unwrap_or_else(|e| e.into_inner());

    let program = |n: usize| {
        let (hash, container) = containers[n];
        let kept = {
            let mut state = hold();
            if state.failed.is_some() {
                return;
            }
            state.pack.kept(hash).unwrap_or_else(|e| {
                state.failed = Some(e);
                None
            })
        };
        let is_kept = kept.is_some();
        let taken = if is_kept { None } else { taken(hash) };
        let taken_of_it = taken.as_ref().map_or(0, Vec::len);
        let made = kept.or(taken).map_or_else(|| of_container(hash, container).into_iter().map(|m| checked(m, check)).collect(), |there| there.into_iter().map(Ok).collect::<Vec<_>>());
        // (Ours are the whole program and stand in no pair that needs this.)
        let good = || made.iter().filter_map(|m| m.as_ref().ok());
        let plain = good().next().filter(|m| !m.ours && refused.contains(&hash)).map(|m| checked(plain(hash, container, m), check));
        let packed = behind.and_then(|set| {
            let m = good().find(|m| !m.ours && is_packed_pair(hash, m.stage))?;
            match packed(hash, m.stage, container, m, set.contains(&hash)).and_then(|p| check(&p).map(|()| p)) {
                Ok(p) => Some(p),
                Err(why) => {
                    eprintln!("darner-pack: {why}");
                    None
                }
            }
        });
        let one_way = good().find(|m| !m.ours && has_one_way(card, hash)).and_then(|m| {
            one_way(hash, container, m).and_then(|p| check(&p).map(|()| p)).inspect_err(|why| eprintln!("darner-pack: {why}")).ok()
        });
        let first = good().next().filter(|m| !m.ours);
        let pixel = first.filter(|m| m.stage == Stage::Pixel);
        let large = first.is_some_and(|m| m.stage == Stage::Mesh) && too_much(container).unwrap_or(false);
        let whole = (large || pixel.is_some()).then(|| {
            let declares = guarded(|| handed::declared(container, large).map_err(|e| e.to_string()))?;
            let reads = pixel.map_or(Ok(Vec::new()), |m| handed::read(&m.code).map_err(|e| e.to_string()))?;
            Ok::<_, String>(Whole { container, binds: good().map(|m| (m.stage, m.bindings.clone())).collect(), declares, reads })
        });
        let mut state = hold();
        match whole {
            Some(Ok(whole)) if large => drop(state.large.insert(hash, whole)),
            Some(Ok(whole)) => drop(state.pixels.insert(hash, whole)),
            _ => {}
        }
        state.went.taken += taken_of_it;
        made.into_iter().for_each(|m| state.add(m, is_kept));
        plain.into_iter().for_each(|m| state.add(m, false));
        if let Some(p) = packed {
            state.add(Ok(p), false);
        }
        if let Some(p) = one_way {
            state.add(Ok(p), false);
        }
    };
    let mut all = each(containers.len(), threads, &program, &|done| tell(done as u64, total));

    if all.is_ok() {
        let (pixels, large) = {
            let mut state = hold();
            (std::mem::take(&mut state.pixels), std::mem::take(&mut state.large))
        };
        let mut missing = Vec::new();
        let halves = pairs(&large, &pixels, &mut missing);
        hold().went.missing.extend(missing);
        let half = |n: usize| {
            let half: &Half<'_> = &halves[n];
            let made = checked(half.made(), check);
            hold().add(made, false);
        };
        let from = containers.len() as u64;
        all = each(halves.len(), threads, &half, &|done| tell(from + (total - from) * done as u64 / halves.len().max(1) as u64, total));
    }

    let State { pack, mut went, failed, .. } = state.into_inner().unwrap_or_else(|e| e.into_inner());
    all.and(failed.map_or(Ok(()), Err)).and_then(|()| pack.finish(out)).map_err(of)?;
    tell(total, total);
    went.missing.sort_by_key(|m| (m.hash, m.stage));
    Ok(went)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: Card = Card { nvidia: true, amd: false, rdna2: false, going_on: false, cleaned: false, lanes: 32, rays: true };
    const AMDS: Card = Card { nvidia: false, amd: true, lanes: 64, ..CARD };

    /// Every other kind of card's pack is as it was, and what a pack has of the usual form is taken over with the rest.
    #[test]
    fn the_form_with_one_way_out_is_for_the_rx_6000_kind_alone_and_beside_the_usual_one() {
        assert!(WAYS.is_sorted_by(|a, b| a < b));
        let rdna2 = Card { rdna2: true, ..AMDS };
        for hash in WAYS {
            assert!(has_one_way(rdna2, hash) && has_one_way(Card { going_on: true, ..rdna2 }, hash) && !ours::has(hash));
            for other in [CARD, AMDS, Card { cleaned: true, ..AMDS }, Card { nvidia: false, ..CARD }, Card { nvidia: false, lanes: 16, ..CARD }] {
                assert!(!has_one_way(other, hash), "{other}");
            }
        }
        assert!(!has_one_way(rdna2, 0x982f_3ccc_2d38_0000) && [USUAL, JOINED, PLAIN, PACKED].iter().all(|&form| form != ONE_WAY));
    }

    #[test]
    fn packed_pairs_match_only_their_own_stages() {
        assert_ne!(PACKED, USUAL);
        assert_ne!(PACKED, JOINED);
        assert_ne!(PACKED, PLAIN);
        for &(m, p) in &PACKED_PAIRS {
            assert!(is_packed_pair(m, Stage::Mesh));
            assert!(is_packed_pair(p, Stage::Pixel));
            assert!(!is_packed_pair(m, Stage::Pixel));
            assert!(!is_packed_pair(p, Stage::Mesh));
            assert!(!is_packed_pair(p, Stage::Quad));
        }
        assert!(!is_packed_pair(0, Stage::Mesh));
    }

    #[test]
    fn a_kind_of_card_is_one_word() {
        let all = [CARD, AMDS, Card { rdna2: true, ..AMDS }, Card { rdna2: true, going_on: true, ..AMDS }, Card { cleaned: true, ..AMDS }, Card { nvidia: false, lanes: 16, ..CARD }];
        for card in all.into_iter().chain(all.map(|card| Card { rays: false, ..card })) {
            assert_eq!(card.to_string().parse(), Ok(card));
        }
        // (The name of the files that are there already.)
        assert_eq!((CARD.to_string(), Card { rays: false, ..CARD }.to_string()), ("nvidia-32".into(), "nvidia-32-without-rays".into()));
        assert_eq!("".parse::<Card>(), Err(()));
        for no in ["matrox-32", "amd-64", "nvidia-32-rdna2", "amd-64-later-rdna2", "amd-64-later-going-on", "nvidia-32-going-on", "amd-64-rdna2-cleaned", "nvidia-32-cleaned", "other-32-cleaned"] {
            assert_eq!(no.parse::<Card>(), Err(()), "{no}");
        }
        assert_eq!(Card { rdna2: true, rays: false, ..AMDS }.to_string(), "amd-64-rdna2-without-rays");
        assert_eq!((AMDS.to_string(), Card { cleaned: true, ..AMDS }.to_string()), ("amd-64-later".into(), "amd-64-later-cleaned".into()));
    }

    #[test]
    fn the_clean_up_alone_is_for_the_older_cards_and_for_who_asks() {
        let rdna2 = Card { rdna2: true, ..AMDS };
        for (card, tidied) in [(rdna2, true), (Card { going_on: true, ..rdna2 }, true), (Card { cleaned: true, ..AMDS }, true), (AMDS, false), (CARD, false), (Card { nvidia: false, ..CARD }, false)] {
            assert_eq!(card.tidied(), tidied, "{card}");
        }
    }

    #[test]
    fn the_cards_of_the_older_kind_are_known() {
        // (RX 6750 XT, 6600, 6650 XT, 6500; then RX 7900 XTX, 7600M XT, 9070 XT, 9060 XT.)
        assert_eq!([0x73df, 0x73ff, 0x73ef, 0x743f, 0x744c, 0x73f0, 0x7550, 0x7590].map(is_rdna2), [true, true, true, true, false, false, false, false]);
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let at = std::env::temp_dir().join(format!("darner-pack-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Self(at)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn one(hash: u64, stage: Stage, code: &[u8]) -> Made {
        Made { hash, stage, bindings: vec![7; 5], code: code.to_vec(), ours: false, form: USUAL }
    }

    #[test]
    fn what_is_no_program_is_missing_and_the_pack_is_still_made() {
        let at = Folder::new("missing");
        let out = at.0.join("render.pack");
        let told = std::cell::Cell::new((0, 0));
        let containers = [(1, b"no container"), (2, b"no container"), (1, b"no container")];
        let went = make(&containers, CARD, None, &at.0, &out, 2, &|_| Ok(()), &|done, total| told.set((done, total))).unwrap();
        assert_eq!(went.missing.iter().map(|m| m.hash).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(told.get(), (2, 2));
        let pack = std::fs::read(&out).unwrap();
        assert_eq!((&pack[..8], &pack[8..16]), (&TAG[..], &[0; 8][..]));
    }

    #[test]
    fn a_stopped_pack_goes_on_behind_the_last_whole_program() {
        let at = Folder::new("stopped");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(3, Stage::Compute, b"three"), one(4, Stage::Pixel, b"four"), one(4, Stage::Quad, b"four, masked"), one(5, Stage::Pixel, b"five"), one(6, Stage::Mesh, b"six")] {
            pack.put(m.hash, &m).unwrap();
        }
        pack.put(99, &Made { form: JOINED, ..one(6, Stage::Mesh, b"a pair") }).unwrap();
        let (path, end) = (pack.path.clone(), pack.at);
        drop(pack);
        // Half a row more, as a stop in the middle leaves it; and nothing of it is lost.
        std::fs::File::options().append(true).open(at.0.join("list-nvidia-32")).unwrap().write_all(&[1; 20]).unwrap();
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        assert_eq!((pack.at, pack.list.len()), (end, 5));
        assert_eq!(pack.kept(3).unwrap().unwrap()[0].code, b"three");
        assert_eq!(pack.kept(4).unwrap().unwrap().iter().map(|m| m.stage).collect::<Vec<_>>(), [Stage::Pixel, Stage::Quad]);
        // One form of two, and none.
        assert!(pack.kept(5).unwrap().is_none() && pack.kept(7).unwrap().is_none());
        drop(pack);
        // The last bytes did not reach the disk: what lies before them stays.
        std::fs::File::options().write(true).open(&path).unwrap().set_len(end - 8).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 5);
        // The second program is damaged: the first stays.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[(HEAD + ENTRY * ROOM) as usize + 12] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 1);
        // Another kind of card begins anew.
        assert!(Pack::open(&at.0, AMDS).unwrap().list.is_empty());
    }

    #[test]
    fn the_list_is_sorted_and_names_every_program() {
        let at = Folder::new("list");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(9, Stage::Mesh, b"nine"), one(2, Stage::Pixel, b"two"), one(2, Stage::Quad, b"two, masked")] {
            pack.put(m.hash, &m).unwrap();
        }
        let out = at.0.join("render.pack");
        pack.finish(&out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let rows = bytes[HEAD as usize..].as_chunks::<{ ENTRY as usize }>().0[..3].iter().map(|r| Entry::read(r).unwrap()).collect::<Vec<_>>();
        assert_eq!(rows.iter().map(|r| (r.0.0, r.0.1)).collect::<Vec<_>>(), [(2, Stage::Quad), (2, Stage::Pixel), (9, Stage::Mesh)]);
        let of = |e: &Entry| bytes[(e.at + u64::from(e.bindings)) as usize..][..e.code as usize].to_vec();
        assert_eq!(rows.iter().map(|r| of(&r.1)).collect::<Vec<_>>(), [&b"two, masked"[..], b"two", b"nine"]);
    }

    /// What a program binds that has two words of user data, a sampler of each kind and `b1`, and `b128` where `rooted`.
    fn binds(rooted: bool) -> Vec<u8> {
        use darner_shader::RootType;
        use darner_shader::emit::{StaticSampler, UserData};
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 1,
            layout: Vec::new(),
            used: Vec::new(),
            io: darner_shader::native::StageIo::Cs(darner_shader::native::ComputeIo { rsrc2: 0, threads: [1; 3] }),
            code: Vec::new(),
        };
        let word = |index| UserData { index, slot: 0, root: RootType::Constants, dword: index };
        let host = HostShader {
            stage: native.stage,
            dxil: Vec::new(),
            user_data: vec![word(0), word(1)],
            samplers: vec![[1, 2, 3, 4]],
            static_samplers: vec![StaticSampler { filter: 0, address: [1; 3], mip_lod_bias: 0.0, max_anisotropy: 1, comparison: 0, border: 0, min_lod: 0.0, max_lod: 1.0 }],
            root_cbvs: vec![1],
            root_srvs: vec![2],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: if rooted { vec![(1, 0)] } else { Vec::new() },
            tables: Default::default(),
        };
        bindings::written(&host, &native, &[]).unwrap()
    }

    #[test]
    fn the_programs_that_stop_at_the_loops_limit_stand_in_order() {
        assert!(STOPS.is_sorted_by(|a, b| a < b));
        assert!(anew(STOPS[0]) && anew(STOPS[STOPS.len() - 1]) && anew(FENCED) && anew(GLASS) && anew(TURNS));
        assert!(PATTERNS.is_sorted() && anew(PATTERNS[0]) && anew(PATTERNS[54]));
        assert!(LOOPS.is_sorted_by(|a, b| a < b) && anew(LOOPS[0]) && anew(LOOPS[LOOPS.len() - 1]));
    }

    #[test]
    fn what_comes_out_the_same_is_taken_from_the_pack_before() {
        let at = Folder::new("before");
        let (work, old) = (at.0.join("work"), at.0.join("old.pack"));
        std::fs::create_dir_all(&work).unwrap();
        let mut pack = Pack::open(&work, CARD).unwrap();
        let bound = |hash, stage, rooted, code: &[u8]| Made { bindings: binds(rooted), ..one(hash, stage, code) };
        let all = [
            bound(1, Stage::Compute, true, b"computes"),
            bound(2, Stage::Pixel, true, b"rooted"),
            bound(2, Stage::Quad, true, b"rooted, masked"),
            bound(3, Stage::Pixel, false, b"not rooted"),
            bound(3, Stage::Quad, false, b"not rooted, masked"),
            bound(4, Stage::Pixel, false, b"without its other form"),
            bound(5, Stage::Mesh, false, b"mesh"),
            bound(6, Stage::Vertex, false, b"damaged"),
            Made { bindings: b"another form".to_vec(), ..one(7, Stage::Mesh, b"unreadable") },
            bound(0x002e_93a6_cc2a_a355, Stage::Compute, false, b"ours, as it was"),
            bound(COUNTS[1], Stage::Compute, false, b"counting raw"),
            bound(IDLE_SINCE[0], Stage::Compute, false, b"reading anywhere"),
            bound(0x1171_43a2_78e9_a631, Stage::Compute, false, b"as the version before made it already"),
        ];
        all.iter().for_each(|m| pack.put(m.hash, m).unwrap());
        pack.finish(&old).unwrap();
        let mut bytes = std::fs::read(&old).unwrap();
        let damaged = bytes.windows(7).position(|w| w == b"damaged").unwrap();
        bytes[damaged] ^= 1;
        std::fs::write(&old, bytes).unwrap();
        let before = Before::open(&old).unwrap();
        let taken = [1, 2, 3, 4, 5, 6, 7, 0x002e_93a6_cc2a_a355, COUNTS[1], IDLE_SINCE[0], 0x1171_43a2_78e9_a631].map(|hash| before.has(hash).map_or(0, |made| made.len()));
        assert_eq!(taken, [1, 2, 2, 0, 1, 0, 1, 0, 0, 0, 1]);
        // Into the new pack, as they stood there; what is not there is made (here: of no container).
        let (next, out) = (at.0.join("next"), at.0.join("new.pack"));
        std::fs::create_dir_all(&next).unwrap();
        let containers = [1, 3, 4, 5].map(|hash| (hash, b"no container"));
        let went = make(&containers, CARD, Some(&old), &next, &out, 2, &|_| Ok(()), &|_, _| ()).unwrap();
        assert_eq!((went.taken, went.missing.iter().map(|m| m.hash).collect::<Vec<_>>()), (4, vec![4]));
        // For every kind of card: whether the pack is one to take from is for who gives it to say (`making.rs` of the app knows its number).
        for (n, card) in [AMDS, Card { rdna2: true, ..AMDS }, Card { cleaned: true, ..AMDS }].into_iter().enumerate() {
            let next = at.0.join(format!("next-{n}"));
            std::fs::create_dir_all(&next).unwrap();
            let went = make(&containers, card, Some(&old), &next, &at.0.join(format!("new-{n}.pack")), 2, &|_| Ok(()), &|_, _| ()).unwrap();
            assert_eq!(went.taken, 4, "{card}");
        }
        let new = Before::open(&out).unwrap();
        assert_eq!(new.has(3).unwrap().into_iter().map(|m| m.code).collect::<Vec<_>>(), [&b"not rooted"[..], b"not rooted, masked"]);
        // No pack at all, or something else: everything is made.
        std::fs::write(&old, b"something else").unwrap();
        assert!(Before::open(&old).is_err() && Before::open(&at.0.join("none")).is_err());
    }

    #[test]
    fn the_light_of_the_pack_before_is_made_again() {
        assert!(anew(0x39f0_e9ae_b156_a61c) && anew(0xb538_852f_58c9_9307) && anew(PROBES));
        assert!(!anew(0x1171_43a2_78e9_a631) && !anew(0x2dc3_64df_5d32_78b8) && !anew(1));
    }

    #[test]
    fn a_program_without_a_raw_form_gets_none() {
        assert!(raw_program(1, b"no container").iter().all(|m| m.as_ref().is_err_and(|m| m.why == "it has no raw form")));
        let all = [0xfd83_93c7_f4e0_e3da, 0x0494_59e0_c78e_0d50, 0x1127_6d0c_8bbe_180a, 0x03e3_e267_83a5_799b];
        assert!(all.into_iter().all(has_raw) && !has_raw(1));
        // The material masks have none: with a hard bound in place of their moving pattern, worn surfaces broke into flakes.
        assert!(!has_raw(0xf0c9_1b4d_2578_f5bf));
        let light = [
            0x1171_43a2_78e9_a631, 0x1990_de5f_0da4_0d2e, 0x20b2_9129_b7ef_19a1, 0x280c_a1bc_1c66_1b09, 0x2dc3_64df_5d32_78b8,
            0x39f0_e9ae_b156_a61c, 0x4ffb_e3ba_14ce_55f2, 0x50d8_d611_c254_e5ed, 0x6a6b_a6d6_4dfa_b671, 0x6edb_bef1_8c70_bf09,
            0x6f21_79fb_967a_d15a, 0x6f62_5801_5564_a908, 0x743d_2704_6a43_14fb, 0x940c_2635_dc13_12f4, 0xb538_852f_58c9_9307,
            0xc940_b98b_5601_d7a8, 0xd0e2_a82c_01b3_fdf1, 0xd19c_3feb_e49c_9d35, 0xdcfe_cfae_48dc_eed5, 0xfbfc_d5cf_080a_1ed0,
            0xfd6b_ee80_8eca_9976,
        ];
        assert!(light.into_iter().all(has_raw));
    }

    /// All of ours name structures that can be read, and say what they bind.
    #[test]
    fn our_own_programs_are_whole() {
        assert!(ours::all(), "one of ours cannot be read");
    }

    /// A card without rays refuses a program that traces, whatever else that does: each of ours has a form whose rays all miss.
    #[test]
    fn each_of_ours_that_traces_has_a_form_that_does_not() {
        let (tracing, fit) = ours::tracing();
        assert!(tracing == 64 && fit, "{tracing} trace");
    }

    #[test]
    fn a_tabled_mismatch_falls_back_to_the_heap_form() {
        set_card(CARD);
        let own = ours::of(0xf0c9_1b4d_2578_f5bf, HwStage::Cs).expect("material masks replacement");
        assert!(own.has_registers());
        let empty = || HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![emit::SLOT_TABLES, emit::SLOT_SHIFTS],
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
        // The tabled translation lacks the expected `unordered` entries, so `put_into_registers` fails;
        // `put_own` must fall back to the heap-indexed form instead of dropping the shader.
        let (host, structures) = put_own(own, || Ok(empty()), || Ok(empty())).expect("falls back to heap-indexed form");
        assert!(structures.is_empty() && !host.dxil.is_empty());
    }
}
