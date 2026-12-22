//! Everything specific to the title: its container formats, build
//! identities, and the hooks we place in its code (located by per-build
//! offsets or byte-pattern signatures).

pub mod hooks;
pub mod mips;
pub mod prompts;
pub mod settings;
pub mod sgd5;
pub mod subrender;

/// A single checked byte patch applied to the mapped title image before execution.
#[derive(Debug, Clone, Copy)]
pub struct CodePatch {
    pub name: &'static str,
    pub rva: usize,
    pub expect: &'static [u8],
    pub write: &'static [u8],
}

const HALF_GRID: &[u8] = &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
const FULL_GRID: &[u8] = &[0; 12];

/// A specific build of the title executable we know how to run.
#[derive(Debug, Clone, Copy)]
pub struct KnownBuild {
    /// Our own label, e.g. "1.0.0 retail".
    pub label: &'static str,
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// Checked offsets for the button prompt hook.
    pub key_prompts: prompts::HookOffsets,
    /// Title patches for DLSS Ray Reconstruction (`DARNER_RR=1`): disable
    /// separate reflection filters, bypass reflection history, trace opaque
    /// reflections at full resolution, and disable opaque screen-space
    /// tracing. The local lights' shadow denoiser stays: Ray Reconstruction
    /// takes no shadow input, so a raw mask reaches it only as noise in the
    /// lit picture.
    pub rr_patches: &'static [CodePatch],
}

/// Builds we support.
pub const KNOWN_BUILDS: &[KnownBuild] = &[KnownBuild {
    label: "Xbox Series master",
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    key_prompts: prompts::HookOffsets {
        movie_address_builder: prompts::PointerOffset(0x62f_3388),
        string_assign: prompts::CodeOffset(0xeb_ba60),
        class_lookup: prompts::CodeOffset(0x58f_2b90),
        // push rsi; push rdi; push rbx; sub rsp, 0x60
        class_lookup_entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x60],
    },
    rr_patches: &[
        // `seta` -> `mov byte, 0` in the settings loader: the reflections
        // take the plain resolve in place of the spatial filter path.
        CodePatch {
            name: "reflections: spatial filter off",
            rva: 0x15e_b674,
            expect: &[0x0f, 0x97, 0x05, 0xdd, 0x28, 0x56, 0x05],
            write: &[0xc6, 0x05, 0xdd, 0x28, 0x56, 0x05, 0x00],
        },
        // The profile's blur count -> 0: no bilateral blur, no history update.
        CodePatch {
            name: "reflections: blur count 0",
            rva: 0x1ee_d726,
            expect: &[0x8b, 0x8d, 0x38, 0x01, 0x00, 0x00],
            write: &[0x31, 0xc9, 0x0f, 0x1f, 0x40, 0x00],
        },
        // The `je` past the camera-cut branch of the reflections' frame setup:
        // their history is invalid every frame.
        CodePatch {
            name: "reflections: camera cut each frame",
            rva: 0x22_af09,
            expect: &[0x0f, 0x84, 0x03, 0x01, 0x00, 0x00],
            write: &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
        },
        CodePatch { name: "full-resolution reflection trace", rva: 0x6b4_d780, expect: HALF_GRID, write: FULL_GRID },
        CodePatch { name: "full-resolution reflection trace", rva: 0x6b4_d880, expect: HALF_GRID, write: FULL_GRID },
        CodePatch { name: "full-resolution reflection trace", rva: 0x6b4_d980, expect: HALF_GRID, write: FULL_GRID },
        CodePatch {
            name: "opaque reflections without screen-space tracing",
            rva: 0x359_2879,
            expect: &[0x0f, 0x93, 0xc0],
            write: &[0xb0, 0x00, 0x90],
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
    fn rr_patches_have_matching_lengths() {
        for build in KNOWN_BUILDS {
            for patch in build.rr_patches {
                assert!(!patch.write.is_empty(), "{}", patch.name);
                assert_eq!(patch.expect.len(), patch.write.len(), "{}", patch.name);
            }
        }
    }

    /// The patch list, by name: a change of it is meant.
    #[test]
    fn rr_patches_are_the_reflections_only() {
        let names: Vec<_> = KNOWN_BUILDS[0].rr_patches.iter().map(|patch| patch.name).collect();
        assert_eq!(
            names,
            [
                "reflections: spatial filter off",
                "reflections: blur count 0",
                "reflections: camera cut each frame",
                "full-resolution reflection trace",
                "full-resolution reflection trace",
                "full-resolution reflection trace",
                "opaque reflections without screen-space tracing",
            ]
        );
    }

    /// Lamp shadows under Ray Reconstruction were raw ray noise while the two
    /// calls of the local lights' shadow denoise stage were patched out.
    #[test]
    fn rr_patches_leave_the_shadow_denoiser_calls() {
        const CALL_LEN: usize = 5;
        for call in [0x142_8187_usize, 0x142_81d4] {
            for patch in KNOWN_BUILDS[0].rr_patches {
                let clear = patch.rva + patch.write.len() <= call || call + CALL_LEN <= patch.rva;
                assert!(clear, "{} at {:#x} covers the call at {call:#x}", patch.name, patch.rva);
            }
        }
    }

    #[test]
    fn full_grid_replaces_three_aligned_u32_fields_per_preset() {
        let patches: Vec<_> = KNOWN_BUILDS[0]
            .rr_patches
            .iter()
            .filter(|patch| patch.name == "full-resolution reflection trace")
            .collect();
        assert_eq!(patches.len(), 3);
        for patch in patches {
            assert!(patch.rva.is_multiple_of(4));
            assert_eq!(patch.expect, [1_u32.to_le_bytes(); 3].concat());
            assert_eq!(patch.write, [0_u32.to_le_bytes(); 3].concat());
        }
    }
}
