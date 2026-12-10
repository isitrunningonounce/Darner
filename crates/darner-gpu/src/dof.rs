//! The title's depth of field, as its programs name it ([`PROGRAMS`]).
//! Nothing here changes what is drawn: the list is what a switch for the
//! effect (issue #446, `DARNER_DOF`) would act on, and there is none yet.
//!
//! What the containers the title creates its pipelines with say
//! (`pipeline::created`: the `PS_<name>_<hash>_Wrapped` each holds, and its
//! `PSV0` bindings; build 1.0.2.1). No pass was watched running: the roles
//! are read from the names, and what a register holds from who binds it.
//! One effect in two forms, the same registers in both (`t75`, `t78`, `t84`,
//! `b8` / `b9`; by the names depth, the scene's colour, the lens):
//! - compute: the lens ([`Role::Focus`], [`Role::Lens`]), 8x8 tiles classed
//!   ([`Role::Classify`]) into raw buffers (`u9` to `u11`; [`Role::Args`]
//!   resets the first two), then the prefilter, the blur and the composite
//!   into `u7`, each also binding `u11`; and the title's own stand-ins for
//!   the prefilter and the composite ([`Role::SkipPrefilter`],
//!   [`Role::SkipComposite`]), the second binding a subset of what the
//!   composite binds (`b8`, `b9`, `s3`, `t80`, `u7`, `u11`);
//! - pixel: the same passes as draws ([`Role::Downsample`] first).
//!
//! The temporal resolve has variants for a frame with the effect
//! ([`Role::AwareResolve`]): they are not passes of it and are never to be
//! dropped.
//!
//! What is not known, and why there is no switch:
//! - which form a frame runs (the title creates every permutation and binds
//!   what it needs), and which of the passes a frame without blur runs;
//! - what the composite's target holds when its dispatch is dropped. It is
//!   an output the next pass reads: without the composite it keeps an
//!   earlier frame's content or none. `DARNER_SKIP_PIPELINES` drops exactly
//!   so, which makes it the check and not the switch;
//! - whether the composite stand-in run in the composite's place (its
//!   bindings fit) gives the unblurred picture: `t80` is read by both and its
//!   content at the composite is not established.
//!
//! The check, in game, at a place with visible blur: a diagnostics build
//! with `DARNER_RECORD=8bdf6815,0e0a8a26,fc1d3a0b,456f02b5` says which
//! composites run and keeps what each reads and writes (`t80` among it);
//! `DARNER_SKIP_PIPELINES=8bdf68156179f2a0` (or the pixel composites) then
//! shows what the dropped pass leaves behind.

/// What a program of the effect does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The autofocus: the scene's depth reduced to a focus distance.
    Focus,
    /// The lens parameters the other passes read.
    Lens,
    /// Depth, or colour with the circle of confusion, at the blur's size.
    Downsample,
    /// Tiles classed for the passes after it.
    Classify,
    /// The reset of the buffers the classing fills.
    Args,
    Prefilter,
    /// By its name, what runs where the prefilter is skipped.
    SkipPrefilter,
    Blur,
    /// The blur put over the scene's colour.
    Composite,
    /// By its name, what runs where the composite is skipped.
    SkipComposite,
    /// The temporal resolve of a frame with the effect: not a pass of it.
    AwareResolve,
}

/// A program of the effect: the first 16 digits of its container's hash
/// (as the layer prints it), its stage as the layer names it, and a label
/// of our own for what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub hash: &'static str,
    pub stage: &'static str,
    pub label: &'static str,
    pub role: Role,
}

const fn cs(hash: &'static str, label: &'static str, role: Role) -> Program {
    Program { hash, stage: "compute", label, role }
}

const fn ps(hash: &'static str, label: &'static str, role: Role) -> Program {
    Program { hash, stage: "pixel", label, role }
}

/// The programs of build 1.0.2.1, in the order the title creates them.
pub const PROGRAMS: &[Program] = &[
    cs("4996d173208d83eb", "autofocus depth scan, first reduction", Role::Focus),
    cs("c3ed1564a33b2649", "autofocus depth scan, final reduction", Role::Focus),
    cs("2bfdc19dc1f25b3a", "lens parameters", Role::Lens),
    cs("317f9d22d946ff2e", "tile classes, 8x8 downsample", Role::Classify),
    cs("291822a279c07067", "tile classes, 8x8 downsample (second form)", Role::Classify),
    cs("6aa0d2e1c65940f3", "tile classes, 3x3 downsample", Role::Classify),
    cs("2b17036bf3a1d615", "tile classes, 3x3 neighbourhood", Role::Classify),
    cs("f83f0ca30c60c3ac", "tile classes, 3x3 neighbourhood with the glass mask", Role::Classify),
    cs("f8a6133bfedc5759", "tile classes, neighbourhood boundary", Role::Classify),
    cs("625d0224090f4914", "colour prefilter", Role::Prefilter),
    cs(
        "445c61b3089eb8f0",
        "tile classes, neighbourhood boundary with the glass mask",
        Role::Classify,
    ),
    cs("44fdeb707f882b7d", "boundary colour prefilter", Role::Prefilter),
    cs("eeed5064d5ad1c77", "colour prefilter, full resolution", Role::Prefilter),
    cs("2d6aa72e59ad512f", "boundary colour prefilter, full resolution", Role::Prefilter),
    cs("3e899614f7e93280", "prefilter stand-in", Role::SkipPrefilter),
    cs("71a05a51672e23a0", "simple blur", Role::Blur),
    cs("03c01507703d7449", "blur", Role::Blur),
    cs("0e0a8a266fe79a4a", "composite stand-in", Role::SkipComposite),
    cs("e080e6a7cfb63a5b", "indirect argument reset", Role::Args),
    cs("8bdf68156179f2a0", "composite", Role::Composite),
    cs("83d6b67393c1aa6d", "temporal resolve, depth-of-field aware", Role::AwareResolve),
    cs("857144d087e8dbcb", "temporal resolve with luma, depth-of-field aware", Role::AwareResolve),
    cs(
        "c89f7bd38af4f529",
        "temporal resolve, two outputs, depth-of-field aware",
        Role::AwareResolve,
    ),
    cs(
        "b2b1ea29bc3987db",
        "temporal resolve with luma, two outputs, depth-of-field aware",
        Role::AwareResolve,
    ),
    ps("2d4c9dc7640457e3", "depth downsample", Role::Downsample),
    ps("121bc9395ebef4c4", "depth copy", Role::Downsample),
    ps("f987c56098b9faff", "colour and blur size downsample", Role::Downsample),
    ps("4786c6423491f17d", "colour and blur size copy", Role::Downsample),
    ps("1dca253e4b0cc674", "tile classes, horizontal downsample", Role::Classify),
    ps("6fb761d66618176d", "tile classes, vertical downsample", Role::Classify),
    ps("d3a69677311a5eae", "tile classes, neighbourhood", Role::Classify),
    ps("517d613c209f134e", "colour prefilter", Role::Prefilter),
    ps("fa656998b7943391", "colour prefilter, full resolution", Role::Prefilter),
    ps("b8f550455b003db7", "blur", Role::Blur),
    ps("fc1d3a0b71275bae", "composite", Role::Composite),
    ps("456f02b52910aabc", "composite as an indirect blended draw", Role::Composite),
];

/// The effect's program with this hash (16 lower-case hex digits), if it
/// is one.
pub fn program(hash: &str) -> Option<&'static Program> {
    PROGRAMS.iter().find(|p| p.hash == hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_is_listed_once_by_a_hash_the_layer_prints() {
        for (i, p) in PROGRAMS.iter().enumerate() {
            let hex = p.hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            assert!(p.hash.len() == 16 && hex, "{}", p.label);
            let twice = PROGRAMS[..i]
                .iter()
                .any(|q| q.hash == p.hash || (q.stage == p.stage && q.label == p.label));
            assert!(!twice, "{}", p.label);
            assert_eq!(program(p.hash), Some(p));
        }
    }

    #[test]
    fn every_program_is_compute_or_pixel() {
        for p in PROGRAMS {
            assert!(matches!(p.stage, "compute" | "pixel"), "{}", p.label);
        }
    }

    /// The stand-ins exist for the compute form alone, one each, beside one
    /// composite: what a switch would put in whose place.
    #[test]
    fn the_compute_form_has_one_composite_and_the_titles_two_stand_ins() {
        let of = |role: Role| -> Vec<&'static str> {
            let compute = PROGRAMS.iter().filter(|p| p.role == role && p.stage == "compute");
            compute.map(|p| p.hash).collect()
        };
        assert_eq!(of(Role::Composite), ["8bdf68156179f2a0"]);
        assert_eq!(of(Role::SkipComposite), ["0e0a8a266fe79a4a"]);
        assert_eq!(of(Role::SkipPrefilter), ["3e899614f7e93280"]);
        for p in PROGRAMS {
            if matches!(p.role, Role::SkipComposite | Role::SkipPrefilter) {
                assert_eq!(p.stage, "compute", "{}", p.label);
            }
        }
    }

    /// The picture's own composite (a pixel program the layer replaces) is
    /// not one of the effect's passes, though the title names the two
    /// alike; nor is any program the layer replaces.
    #[test]
    fn other_programs_are_not_the_effects() {
        assert_eq!(program("7c649c422f6208e4"), None);
        assert_eq!(program("a1bf269d5b19f025"), None);
        assert_eq!(program("8BDF68156179F2A0"), None);
        assert_eq!(program(""), None);
    }
}
