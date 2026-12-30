//! Everything specific to the title: its container formats, build
//! identities, and the hooks we place in its code (located by per-build
//! offsets or byte-pattern signatures).

pub mod hooks;
pub mod mips;
pub mod prompts;
pub mod settings;
pub mod sgd5;
pub mod subrender;

/// A single machine-code patch within a known build image.
#[derive(Debug, Clone, Copy)]
pub struct CodePatch {
    pub name: &'static str,
    pub rva: usize,
    pub expect: &'static [u8],
    pub write: &'static [u8],
}

/// A specific build of the title executable we know how to run.
#[derive(Debug, Clone, Copy)]
pub struct KnownBuild {
    /// Our own label, e.g. "1.0.0 retail".
    pub label: &'static str,
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// Checked offsets for the button prompt hook.
    pub key_prompts: prompts::HookOffsets,
    /// What switches the reflections' own filters, which DLSS Ray Reconstruction replaces (0: off).
    pub denoiser_filters: &'static [KeptValue],
    /// Temporal reflection and GI history, disabled only by DARNER_TITLE_DENOISERS=0.
    pub denoiser_histories: &'static [CodePatch],
    /// What else DLSS Ray Reconstruction wants of the reflections: none of screen space, nothing of earlier frames. Each is one instruction inside eight
    /// bytes on their own size, so it can be written while the title runs.
    pub raw_reflections: &'static [CodePatch],
    /// And a ray for each pixel: numbers of its presets, for the whole run.
    pub full_reflections: &'static [CodePatch],
    /// What the title leaves rays of glass out by: numbers its frames read.
    pub glass_rays: &'static [ReadValue],
}

/// A number of the title's, with every place that reads it: those read one of ours in its place, and the title goes on writing its own.
#[derive(Debug, Clone, Copy)]
pub struct ReadValue {
    pub name: &'static str,
    pub rva: usize,
    /// What is read there while no ray is to be left out.
    pub raw: f32,
    pub places: &'static [Place],
}

/// A value of the title's that we decide, with all its places that write it, and those that read it for that. Its frames only read it.
#[derive(Debug, Clone, Copy)]
pub struct KeptValue {
    pub name: &'static str,
    /// Where it lies, and how many bytes it has (1 or 4).
    pub rva: usize,
    pub bytes: usize,
    pub places: &'static [Place],
}

/// An instruction that names its memory by the way from its own end: four bytes from `address` on.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub rva: usize,
    pub expect: &'static [u8],
    pub address: usize,
}

/// Three numbers of a reflections preset: one ray for four pixels, and one for each.
const HALF_GRID: &[u8] = &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
const FULL_GRID: &[u8] = &[0; 12];

/// Builds for which we have checked denoiser offsets.
pub const KNOWN_BUILDS: &[KnownBuild] = &[KnownBuild {
    label: "Series X b99f876b",
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    key_prompts: prompts::HookOffsets {
        movie_address_builder: prompts::PointerOffset(0x62f_3388),
        string_assign: prompts::CodeOffset(0xeb_ba60),
        class_lookup: prompts::CodeOffset(0x58f_2b90),
        // push rsi; push rdi; push rbx; sub rsp, 0x60
        class_lookup_entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x60],
    },
    denoiser_filters: &[
        KeptValue {
            name: "reflections: spatial filter",
            rva: 0x6b4_df58,
            bytes: 1,
            places: &[
                // cmp byte [it], 0 (its value stands where the settings do not name one); seta byte [it]
                Place { rva: 0x15e_b647, expect: &[0x80, 0x3d, 0x0a, 0x29, 0x56, 0x05, 0x00], address: 2 },
                Place { rva: 0x15e_b674, expect: &[0x0f, 0x97, 0x05, 0xdd, 0x28, 0x56, 0x05], address: 3 },
            ],
        },
        KeptValue {
            name: "reflections: blur count",
            rva: 0x6b4_e030,
            bytes: 4,
            // mov [it], ecx
            places: &[Place { rva: 0x1ee_d73e, expect: &[0x89, 0x0d, 0xec, 0x08, 0xc6, 0x04], address: 2 }],
        },
    ],
    denoiser_histories: &[
        CodePatch {
            name: "reflections: history length 1",
            rva: 0x358_e470,
            expect: &[0x8b, 0x0d, 0xd6, 0xfa, 0x5b, 0x03],
            write: &[0xb9, 0x01, 0x00, 0x00, 0x00, 0x90],
        },
        CodePatch {
            name: "reflections: history length 1 (second)",
            rva: 0x358_e486,
            expect: &[0x8b, 0x35, 0xc4, 0xfa, 0x5b, 0x03],
            write: &[0xbe, 0x01, 0x00, 0x00, 0x00, 0x90],
        },
        CodePatch {
            name: "reflections: camera cut each frame",
            rva: 0x22_af09,
            expect: &[0x0f, 0x84, 0x03, 0x01, 0x00, 0x00],
            write: &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
        },
        CodePatch {
            name: "GI: camera cut each frame",
            rva: 0x22_a3e9,
            expect: &[0x0f, 0x44, 0xd1],
            write: &[0x0f, 0x1f, 0x00],
        },
    ],
    raw_reflections: &[
        CodePatch {
            name: "reflections: nothing of earlier frames",
            rva: 0x22_af09,
            expect: &[0x0f, 0x84, 0x03, 0x01, 0x00, 0x00],
            write: &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
        },
        CodePatch {
            name: "reflections: none of screen space",
            rva: 0x359_2879,
            expect: &[0x0f, 0x93, 0xc0],
            // xor rax, rax: one instruction, as what it replaces is (the engine sets its flags anew right behind).
            write: &[0x48, 0x31, 0xc0],
        },
    ],
    full_reflections: &[
        CodePatch { name: "reflections: a ray for each pixel", rva: 0x6b4_d780, expect: HALF_GRID, write: FULL_GRID },
        CodePatch { name: "reflections: a ray for each pixel (second)", rva: 0x6b4_d880, expect: HALF_GRID, write: FULL_GRID },
        CodePatch { name: "reflections: a ray for each pixel (third)", rva: 0x6b4_d980, expect: HALF_GRID, write: FULL_GRID },
    ],
    // The title keeps between one and four of four rays of glass, by the angle it is seen at: `saturate((angle - none) / (all - none))`, the angle from 0
    // (straight on) to 1 (along it). And no more than a share of the points, which it lowers when the card is slow. Both are read once a frame.
    glass_rays: &[
        ReadValue {
            name: "rays of glass: the angle with the fewest",
            rva: 0x876_e170,
            raw: -2.0,
            // vmovss xmm2, [it]
            places: &[Place { rva: 0x358_ebfa, expect: &[0xc5, 0xfa, 0x10, 0x15, 0x6e, 0xf5, 0x1d, 0x05], address: 4 }],
        },
        ReadValue {
            name: "rays of glass: the angle with all",
            rva: 0x876_e174,
            raw: -1.0,
            // vmovss xmm3, [it]
            places: &[Place { rva: 0x358_ec06, expect: &[0xc5, 0xfa, 0x10, 0x1d, 0x66, 0xf5, 0x1d, 0x05], address: 4 }],
        },
        ReadValue {
            name: "rays of glass: their share",
            rva: 0x6b4_dffc,
            raw: 1024.0,
            // vmovss xmm0, [it]
            places: &[Place { rva: 0x358_ee32, expect: &[0xc5, 0xfa, 0x10, 0x05, 0xc2, 0xf1, 0x5b, 0x03], address: 4 }],
        },
        ReadValue {
            name: "rays of glass: their share on a slow card",
            rva: 0xab4_a584,
            raw: 1024.0,
            // vminss xmm0, xmm0, [it]
            places: &[Place { rva: 0x358_ee59, expect: &[0xc5, 0xfa, 0x5d, 0x05, 0x23, 0xb7, 0x5b, 0x07], address: 4 }],
        },
    ],
}];

/// Looks up a build by the BLAKE3 hash of its executable.
pub fn identify(blake3_hex: &str) -> Option<&'static KnownBuild> {
    KNOWN_BUILDS
        .iter()
        .find(|b| b.blake3.eq_ignore_ascii_case(blake3_hex))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denoiser_patches_match_lengths() {
        for build in KNOWN_BUILDS {
            for patch in build.denoiser_histories.iter().chain(build.raw_reflections).chain(build.full_reflections) {
                assert!(!patch.write.is_empty(), "{}", patch.name);
                assert_eq!(patch.expect.len(), patch.write.len(), "{}", patch.name);
            }
        }
    }

    /// As the title counts, with ours: four of four rays, at each angle and however many there are.
    #[test]
    fn no_ray_of_glass_is_left_out() {
        for build in KNOWN_BUILDS {
            let [none, all, share, slow] = [0, 1, 2, 3].map(|i| build.glass_rays[i].raw);
            for angle in [0.0f32, 0.25, 0.5, 1.0] {
                let (scale, bias) = (1.0 / (all - none), -none / (all - none));
                assert_eq!((3.0 * (scale * angle + bias).clamp(0.0, 1.0)) as u32, 3);
            }
            let (points, share) = (3840.0f32 * 2160.0, share.min(slow));
            // (A tile is 128 points wide.)
            let of_a_tile = share * 16384.0 * (share * points / (4.0 * points)).min(1.0) / (4.0 * 16384.0);
            assert_eq!((4.0 * of_a_tile.min(1.0)) as u32, 4);
        }
    }

    #[test]
    fn what_changes_during_play_can() {
        for build in KNOWN_BUILDS {
            for patch in build.raw_reflections {
                assert!(patch.rva % 8 + patch.expect.len() <= 8, "{}", patch.name);
            }
            // Each place names the value it is listed for.
            for (value, p) in build.denoiser_filters.iter().flat_map(|v| v.places.iter().map(move |p| (v, p))) {
                let way = i32::from_le_bytes(p.expect[p.address..p.address + 4].try_into().unwrap());
                assert_eq!((p.rva + p.expect.len()).wrapping_add_signed(way as isize), value.rva, "{} at {:#x}", value.name, p.rva);
                assert!(value.rva.is_multiple_of(value.bytes), "{}", value.name);
            }
            for (value, p) in build.glass_rays.iter().flat_map(|v| v.places.iter().map(move |p| (v, p))) {
                let way = i32::from_le_bytes(p.expect[p.address..p.address + 4].try_into().unwrap());
                assert_eq!((p.rva + p.expect.len()).wrapping_add_signed(way as isize), value.rva, "{} at {:#x}", value.name, p.rva);
                assert!(value.rva.is_multiple_of(4), "{}", value.name);
            }
        }
    }
}
