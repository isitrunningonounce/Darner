//! Pairs of a mesh and a pixel program that hand on only what is read. A host's mesh program may hand on 32 rows and 32 KB in all; some of
//! the console's hand on more. Behind a mesh program D3D12 finds a pixel program's values by their names, and wants each with as many
//! components as are handed on. So both can be made with what the pixel program reads alone ([`read`], [`with`]): a value nobody reads is
//! left out, any other goes as far as its last component that is read. With nothing read the position alone is handed on, for passes
//! without a pixel program.
use std::cell::RefCell;

use super::container::{MESH_OUTPUT_LIMIT, SigElement, mesh_output_bytes};
use super::signature;
use crate::dxbc::{Container, FourCC};
use crate::native::StageIo;
use crate::ShaderError;

/// The rows a program may hand on.
const ROWS: usize = 32;

/// A value between two programs, and how many components it has; or how many are read, counted from the first to the last of those.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Value {
    name: String,
    index: u32,
    cols: u8,
}

thread_local! {
    static READ: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
    static PACK_HALVES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PACK_APPLIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the half-pair packing rule enabled on this thread.
pub fn with_packed_halves<T>(on: bool, f: impl FnOnce() -> T) -> T {
    let before = PACK_HALVES.replace(on);
    let out = f();
    PACK_HALVES.set(before);
    out
}

/// Runs `f` with half-pair packing enabled and reports whether the rule actually applied.
pub fn with_packed_halves_checked<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let before_on = PACK_HALVES.replace(true);
    let before_applied = PACK_APPLIED.replace(false);
    let out = f();
    let applied = PACK_APPLIED.replace(before_applied);
    PACK_HALVES.set(before_on);
    (out, applied)
}

/// Whether the half-pair packing rule is enabled on this thread.
pub(super) fn pack_halves() -> bool {
    PACK_HALVES.get()
}

/// Records that the half-pair packing rule applied to a shader on this thread.
pub(super) fn mark_packed_applied() {
    PACK_APPLIED.set(true);
}

/// The values of its own (not the hardware's) that a translated pixel program (its PC container) reads.
pub fn read(code: &[u8]) -> Result<Vec<Value>, ShaderError> {
    use crate::dxbc::u32_at;
    let c = Container::parse(code)?;
    let Some(part) = c.part(FourCC::ISG1) else { return Ok(Vec::new()) };
    let first = u32_at(part.data, 4)? as usize;
    let mut out = Vec::new();
    for (e, i) in signature(part.data)?.into_iter().zip(0..).filter(|(e, _)| e.kind == 0) {
        // (Behind the columns of the row the value has: those of them that are read.)
        let read = part.data.get(first + 32 * i + 25).ok_or(ShaderError::Malformed("truncated"))? >> e.col;
        if read != 0 {
            out.push(Value { name: e.name.to_ascii_lowercase(), index: e.index, cols: 8 - read.leading_zeros() as u8 });
        }
    }
    Ok(out)
}

/// The values of its own the console's program in `container` hands on (`outputs`) or takes, sorted.
pub fn declared(container: &[u8], outputs: bool) -> Result<Vec<Value>, ShaderError> {
    let c = Container::parse(container)?;
    let part = c.part(if outputs { FourCC::OSG1 } else { FourCC::ISG1 });
    let all = part.map_or_else(|| Ok(Vec::new()), |p| signature(p.data))?;
    let mut out: Vec<_> = all.into_iter().filter(|e| e.kind == 0).map(|e| Value { name: e.name.to_ascii_lowercase(), index: e.index, cols: e.cols }).collect();
    out.sort();
    Ok(out)
}

/// Runs `f` with this thread's mesh programs handing on, and its pixel programs taking, only what stands in `read` and what the hardware
/// takes or makes.
pub fn with<T>(read: Vec<Value>, f: impl FnOnce() -> T) -> T {
    let before = READ.replace(Some(read));
    let out = f();
    READ.set(before);
    out
}

/// Whether the mesh program of `container` hands on more than a host's may, however few vertices and primitives it is given.
pub fn too_much(container: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(container)?;
    let native = super::translated_program(&c)?;
    let StageIo::Ms(ms) = &native.io else { return Ok(false) };
    let of = |part| c.part(part).map_or_else(|| Ok(Vec::new()), |p| signature(p.data));
    let (outputs, mut prims) = (of(FourCC::OSG1)?, of(FourCC::PSG1)?);
    prims.retain(|e| !matches!(e.kind, 10 | 30));
    let rows = outputs.iter().filter_map(|e| e.row).max().map_or(0, |r| r as usize + 1);
    let bytes = mesh_output_bytes(&outputs, &prims, ms.max_vertices.min(ms.threads), ms.max_primitives.min(ms.threads));
    Ok(rows > ROWS || bytes > MESH_OUTPUT_LIMIT)
}

/// What the mesh program of `container` hands on for a pixel program that reads `read`: the place of each value in its signature, and how many
/// components. Pixel programs for which it is the same can share a form.
pub fn columns(container: &[u8], read: &[Value]) -> Result<Vec<(u32, u8)>, ShaderError> {
    let c = Container::parse(container)?;
    let outputs = c.part(FourCC::OSG1).map_or_else(|| Ok(Vec::new()), |p| signature(p.data))?;
    Ok(outputs.iter().zip(0..).filter_map(|(e, i)| find(e, read).map(|r| (i, r.cols))).collect())
}

fn find<'r>(e: &SigElement, read: &'r [Value]) -> Option<&'r Value> {
    read.iter().find(|r| e.kind == 0 && r.index == e.index && r.name.eq_ignore_ascii_case(&e.name))
}

/// `elements` with only what is read of them, and where each went.
fn cut(elements: &[SigElement], read: &[Value]) -> (Vec<SigElement>, Places) {
    let (mut out, mut places) = (Vec::new(), Vec::new());
    for e in elements {
        let mut kept = e.clone();
        if e.kind == 0 {
            // (A value of which more is read than there is stays as it is: the renderer then says that the two do not fit.)
            let Some(r) = find(e, read) else {
                places.push(None);
                continue;
            };
            kept.cols = r.cols.min(e.cols);
        }
        places.push(Some(out.len()));
        out.push(kept);
    }
    (out, places)
}

/// Where the value at each place of the full signature goes; none for one that is left out.
pub(super) type Places = Vec<Option<usize>>;

/// `outputs` as this thread's mesh programs hand them on, with their places. None where nothing is to be left out.
pub(super) fn kept(outputs: &[SigElement]) -> Option<(Vec<SigElement>, Places)> {
    READ.with_borrow(|read| {
        let (mut out, places) = cut(outputs, read.as_ref()?);
        closed_up(&mut out);
        Some((out, places))
    })
}

/// `inputs` as this thread's pixel programs take them, still in their rows, by which the code finds them. None where nothing is to be left out.
pub(super) fn read_alone(inputs: &[SigElement]) -> Option<Vec<SigElement>> {
    READ.with_borrow(|read| Some(cut(inputs, read.as_ref()?).0))
}

/// Gives the rows in use the numbers from nought on, so that none is past what a host's program may have.
pub(super) fn closed_up(elements: &mut [SigElement]) {
    let mut rows: Vec<u32> = elements.iter().filter_map(|e| e.row).collect();
    rows.sort_unstable();
    rows.dedup();
    for e in elements {
        e.row = e.row.map(|r| rows.partition_point(|&x| x < r) as u32);
    }
}
