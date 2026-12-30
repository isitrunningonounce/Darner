//! VIPT's programs as the build script made them (`build_vipt.rs`), and what each of them reads: that stands in the program itself.

include!(concat!(env!("OUT_DIR"), "/vipt_programs.rs"));

/// The build had a compiler for them. Without one there are none, and F1 says so.
pub(super) fn there() -> bool {
    !PROGRAMS.is_empty()
}

/// A program, for pictures of one of [`super::world::SIZES`].
pub(super) fn code(name: &str, level: usize) -> Result<&'static [u8], String> {
    PROGRAMS.iter().find(|(of, _)| *of == name).map(|(_, code)| code[level]).ok_or_else(|| format!("this build has no program {name}"))
}

/// What kind of register it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Sampler,
    Constants,
    Read,
    Written,
}

/// A register that a program declares. `shape`: the kind of resource as DXIL numbers them (11 raw bytes), which binding data has too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Declared {
    pub(super) kind: Kind,
    pub(super) space: u32,
    pub(super) register: u32,
    pub(super) shape: u32,
}

fn word(code: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(code.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// One part of a DXIL container, by its four letters.
pub(super) fn part<'a>(code: &'a [u8], letters: &[u8; 4]) -> Option<&'a [u8]> {
    if code.get(..4)? != b"DXBC" {
        return None;
    }
    (0..word(code, 28)? as usize).find_map(|i| {
        let at = word(code, 32 + 4 * i)? as usize;
        let len = word(code, at + 4)? as usize;
        (code.get(at..at + 4)? == letters).then(|| code.get(at + 8..at + 8 + len)).flatten()
    })
}

/// The registers a program declares, from the part that tells the pipeline of them (`PSV0`). `None`: that part is not as it should be.
pub(super) fn declared(code: &[u8]) -> Option<Vec<Declared>> {
    let part = part(code, b"PSV0")?;
    let mut at = 4 + word(part, 0)? as usize;
    let count = word(part, at)? as usize;
    at += 4;
    if count == 0 {
        return Some(Vec::new());
    }
    let stride = word(part, at)? as usize;
    at += 4;
    let mut all = Vec::with_capacity(count);
    for i in 0..count {
        let of = |n: usize| word(part, at + stride * i + 4 * n);
        let kind = match of(0)? {
            1 => Kind::Sampler,
            2 => Kind::Constants,
            3..=5 => Kind::Read,
            6..=9 => Kind::Written,
            _ => return None,
        };
        // (Ours name one register at a time.)
        let (space, first, last) = (of(1)?, of(2)?, of(3)?);
        if first != last || stride < 24 {
            return None;
        }
        all.push(Declared { kind, space, register: first, shape: of(4)? });
    }
    all.sort_unstable();
    Some(all)
}
