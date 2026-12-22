//! The geometry shader that completes the console's rectangle lists (list
//! topology 17, pipeline topology type 19). A rectangle comes as three
//! vertices, three corners of a screen-aligned rectangle; the hardware
//! draws the whole rectangle and continues every vertex shader output
//! linearly into the fourth corner. The host has no such topology: the
//! draw goes out as a triangle list with this shader behind the translated
//! vertex shader, so vertex counts, vertex numbers, indices and indirect
//! arguments stay the title's, and each rectangle arrives here as one
//! triangle.
//!
//! Which vertex is the corner between the other two varies:
//! the title's full-screen rectangles come as top left, bottom left, bottom
//! right (the second), its tiled lighting as top left, bottom left, top
//! right (the first). The corner is the vertex that shares x with one of
//! the others and y with the other; the fourth vertex lies opposite it,
//! `a + b - corner` for the position and every float output. That holds
//! for three vertices with one positive w (then it is the same in clip
//! space and on the screen, whatever the interpolation mode); three that
//! differ in w, or are not such corners, stay the triangle they make.
//!
//! A rectangle with a NaN in the x, y or w of any vertex is one the title
//! left out (its tiled lighting draws the whole tile grid once for each
//! material and gives the other materials' tiles NaN positions): nothing is
//! emitted for it ([`skip_dropped`]). That is the picture the six vertices
//! give: each of their two triangles has a NaN, for which the host drops
//! it, or no area.
//!
//! Flat values are the first vertex's: both triangles start with it (the
//! halves on either side of the diagonal through it, turning as the three
//! vertices do), which is the vertex the host takes a flat input from, and
//! the fourth vertex's integer outputs are the first vertex's.
//!
//! shortcut: that the console takes a rectangle's flat values from its
//! first vertex follows from the hardware's provoking-vertex setting for
//! triangles; it is not measured on a rectangle.

use super::bitcode::{Attr, Bin, Term, V, pred};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

/// Vertices emitted per rectangle: two triangles.
const VERTICES: u32 = 6;

/// The scalars a geometry shader may emit per invocation (vertices times
/// output components).
const MAX_SCALARS: u32 = 1024;

/// The geometry shader (a DXIL container) for rectangle lists drawn with
/// the translated vertex shader `vs` and, if the pipeline has one, the
/// translated pixel shader `ps` (both as [`super::HostShader::dxil`]). Its
/// inputs and outputs are the vertex shader's outputs, register for
/// register, so it links with both. A pixel shader that declares a
/// primitive id gets the rectangle's number, which the host leaves to the
/// geometry stage when there is one. Rectangles the title left out emit
/// nothing, unless `DARNER_RECT_SKIP=0`.
pub fn rect_list_gs(vs: &[u8], ps: Option<&[u8]>) -> Result<Vec<u8>, ShaderError> {
    let sig = |dxil: &[u8], fourcc| -> Result<Vec<SigElement>, ShaderError> {
        let c = Container::parse(dxil)?;
        match c.part(fourcc) {
            Some(part) => super::signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let outputs = sig(vs, FourCC::OSG1)?;
    let wanted = match ps {
        Some(ps) => sig(ps, FourCC::ISG1)?,
        None => Vec::new(),
    };
    Ok(stage(outputs, &wanted, skip_dropped())?.finish())
}

/// `DARNER_RECT_SKIP` (on; `0` off): a rectangle with a NaN position emits
/// nothing. Off, the shader is the one made before the switch, byte for
/// byte. Not one of [`crate::SWITCHES`]: no translation reads it, and a
/// pipeline's name on disk holds this shader's bytes.
///
/// Plan: goes, with the way without it, once it is measured.
fn skip_dropped() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::on_by_default(std::env::var("DARNER_RECT_SKIP").ok().as_deref()))
}

/// [`rect_list_gs`] from the vertex shader's outputs and the pixel
/// shader's inputs, before it is written; `skip`: [`skip_dropped`].
fn stage(mut outputs: Vec<SigElement>, ps_inputs: &[SigElement], skip: bool) -> Result<Shader, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if outputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a rectangle list output without a register"));
    }
    let Some(position) = outputs
        .iter()
        .position(|e| e.kind == 3 && e.comp == 9 && e.cols == 4)
    else {
        return Err(unsupported("a rectangle list without a four-component position"));
    };
    for e in &mut outputs {
        // Interpolation as `emit_program` declares a vertex shader's
        // outputs; a geometry shader's inputs carry the same modes.
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry {
        max_vertices: VERTICES,
    });
    s.inputs = outputs.clone();
    // The primitive id the pixel shader declares, as one more output.
    let wanted = ps_inputs
        .iter()
        .find(|e| e.kind == 10 && e.row.is_some())
        .filter(|_| !outputs.iter().any(|o| o.kind == 10));
    let primitive = match wanted {
        Some(e) => {
            // Alone in its columns, and in a row of constant elements.
            let clash = outputs.iter().any(|o| {
                let overlap = o.col < e.col + e.cols && e.col < o.col + o.cols;
                o.row == e.row && (o.interp != 1 || overlap)
            });
            if clash {
                return Err(unsupported(
                    "a rectangle list whose primitive id shares a register with a vertex output",
                ));
            }
            outputs.push(SigElement {
                interp: 1,
                usage: (1 << e.cols) - 1,
                ..e.clone()
            });
            Some(outputs.len() - 1)
        }
        None => None,
    };
    let scalars: u32 = outputs.iter().map(|e| u32::from(e.cols)).sum();
    if scalars * VERTICES > MAX_SCALARS {
        return Err(unsupported(
            "a rectangle list with more output components than a geometry shader emits",
        ));
    }
    s.outputs = outputs;
    let mut b = s.entry;

    // Every input of the three vertices: [element][column][vertex].
    let mut corners: Vec<Vec<[V; 3]>> = Vec::new();
    for id in 0..s.inputs.len() {
        let mut columns = Vec::new();
        for col in 0..s.inputs[id].cols {
            columns.push([0, 1, 2].map(|vertex| load(&mut s, id, col, vertex)));
        }
        corners.push(columns);
    }

    // One positive w, and no two vertices in one place.
    let (x, y, w) = (
        corners[position][0],
        corners[position][1],
        corners[position][3],
    );
    let zero = s.m.f32(0);
    let mut plain = s.m.cmp(b, pred::OGT, w[0], zero);
    for &other in &w[1..] {
        let one_w = same(&mut s, other, w[0]);
        plain = both(&mut s, plain, one_w);
    }
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        let (same_x, same_y) = (same(&mut s, x[i], x[j]), same(&mut s, y[i], y[j]));
        let together = both(&mut s, same_x, same_y);
        let apart = not(&mut s, together);
        plain = both(&mut s, plain, apart);
    }
    // corner[i]: vertex i is the corner between the other two (the first
    // that shares x with one of them and y with the other).
    let mut corner: Vec<V> = Vec::new();
    for i in 0..3 {
        let (a, c) = ((i + 1) % 3, (i + 2) % 3);
        let (xa, yc) = (same(&mut s, x[i], x[a]), same(&mut s, y[i], y[c]));
        let (xc, ya) = (same(&mut s, x[i], x[c]), same(&mut s, y[i], y[a]));
        let (one, other) = (both(&mut s, xa, yc), both(&mut s, xc, ya));
        let shares = either(&mut s, one, other);
        let mut here = both(&mut s, shares, plain);
        for &found in &corner {
            let earlier = not(&mut s, found);
            here = both(&mut s, here, earlier);
        }
        corner.push(here);
    }

    // The rest runs only for a rectangle without a NaN in x, y or w (each
    // ordered compare tests two of the nine). What is above is read by it
    // and has no effect, so it stays in the entry block.
    let mut done = None;
    if skip {
        let pairs = [(x[0], x[1]), (x[2], y[0]), (y[1], y[2]), (w[0], w[1]), (w[2], x[0])];
        let mut kept = s.m.cmp(b, pred::ORD, pairs[0].0, pairs[0].1);
        for (one, other) in pairs.into_iter().skip(1) {
            let ordered = s.m.cmp(b, pred::ORD, one, other);
            kept = both(&mut s, kept, ordered);
        }
        let (emit, end) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(b, Term::CondBr(kept, emit, end));
        s.m.terminate(end, Term::Ret);
        b = emit;
        done = Some(end);
    }

    // What the six emitted vertices carry: [element][column][vertex].
    let mut emitted: Vec<Vec<[V; 6]>> = Vec::new();
    for (id, columns) in corners.iter().enumerate() {
        let float = s.inputs[id].comp == 9;
        let mut out = Vec::new();
        for &[p0, p1, p2] in columns {
            // The fourth vertex: `a + b - corner`. Integers (flat), and
            // three vertices without a corner, keep the first vertex's
            // value; the second triangle of the latter is then empty.
            let mut fourth = p0;
            if float {
                for (k, (a, c, at)) in [(p1, p2, p0), (p2, p0, p1), (p0, p1, p2)]
                    .into_iter()
                    .enumerate()
                {
                    let sum = s.m.bin(b, Bin::Add, a, c);
                    let opposite = s.m.bin(b, Bin::Sub, sum, at);
                    fourth = s.m.select(b, corner[k], opposite, fourth);
                }
            }
            // Corner first: (v0, v1, v3), (v0, v3, v2). Second: (v0, v1,
            // v2), (v0, v2, v3). Third: (v0, v1, v2), (v0, v3, v1).
            let third = s.m.select(b, corner[0], fourth, p2);
            let fifth = s.m.select(b, corner[1], p2, fourth);
            let sixth = s.m.select(b, corner[0], p2, p1);
            let sixth = s.m.select(b, corner[1], fourth, sixth);
            out.push([p0, p1, third, p0, fifth, sixth]);
        }
        emitted.push(out);
    }

    // The rectangle's number: the triangle's, three vertices a rectangle.
    let mut number = None;
    if let Some(id) = primitive {
        let n = s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]);
        number = Some((id, n));
    }
    let stream = s.m.i8(0);
    for vertex in 0..VERTICES as usize {
        for (id, columns) in emitted.iter().enumerate() {
            let name = if s.outputs[id].comp == 9 {
                "storeOutput.f32"
            } else {
                "storeOutput.i32"
            };
            for (col, values) in columns.iter().enumerate() {
                let args = [
                    s.m.i32(id as u32),
                    s.m.i32(0),
                    s.m.i8(col as u8),
                    values[vertex],
                ];
                s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        if let Some((id, n)) = number {
            let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(0), n];
            s.op(b, "storeOutput.i32", Attr::NoUnwind, s.t.void, 5, &args);
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
        // The strip ends after the first triangle.
        if vertex == 2 {
            s.op(b, "cutStream", Attr::NoUnwind, s.t.void, 98, &[stream]);
        }
    }
    s.m.terminate(b, done.map_or(Term::Ret, Term::Br));
    Ok(s)
}

/// Column `col` of input `id` at vertex `vertex` of the triangle.
fn load(s: &mut Shader, id: usize, col: u8, vertex: u32) -> V {
    let (name, ty) = if s.inputs[id].comp == 9 {
        ("loadInput.f32", s.t.f32)
    } else {
        ("loadInput.i32", s.t.i32)
    };
    let args = [
        s.m.i32(id as u32),
        s.m.i32(0),
        s.m.i8(col),
        s.m.i32(vertex),
    ];
    let entry = s.entry;
    s.op(entry, name, Attr::ReadNone, ty, 4, &args)
}

/// Two floats are equal.
fn same(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.cmp(entry, pred::OEQ, a, b)
}

fn both(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.bin(entry, Bin::And, a, b)
}

fn either(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.bin(entry, Bin::Or, a, b)
}

fn not(s: &mut Shader, a: V) -> V {
    let (entry, on) = (s.entry, s.m.bool(true));
    s.m.bin(entry, Bin::Xor, a, on)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(name: &str, kind: u8, comp: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp,
            interp: 0,
            row: Some(row),
            col: 0,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        }
    }

    /// A position alone, as the title's tiled lighting has it.
    fn position() -> Vec<SigElement> {
        vec![element("SV_Position", 3, 9, 0, 4)]
    }

    /// A float output, an integer output and the position.
    fn several() -> Vec<SigElement> {
        vec![
            element("TEXCOORD", 0, 9, 0, 2),
            element("COLOR", 0, 5, 1, 1),
            element("SV_Position", 3, 9, 2, 4),
        ]
    }

    /// The primitive id of a pixel shader, in a row of its own.
    fn primitive_id() -> Vec<SigElement> {
        vec![element("SV_PrimitiveID", 10, 5, 3, 1)]
    }

    fn made(outputs: Vec<SigElement>, ps: &[SigElement], skip: bool) -> Vec<u8> {
        stage(outputs, ps, skip).expect("a geometry stage").finish()
    }

    /// Off, the shader is one block as it always was; on, the entry block
    /// chooses between a block that emits and the end.
    #[test]
    fn the_skip_adds_one_branch_and_nothing_when_off() {
        for outputs in [position(), several()] {
            let off = stage(outputs.clone(), &[], false).expect("off");
            assert!(matches!(off.m.term(off.entry), Some(Term::Ret)));
            let on = stage(outputs.clone(), &[], true).expect("on");
            let Some(Term::CondBr(_, emit, end)) = on.m.term(on.entry) else {
                panic!("the entry block does not branch");
            };
            assert!(matches!(on.m.term(emit), Some(Term::Br(to)) if to == end));
            assert!(matches!(on.m.term(end), Some(Term::Ret)));
            assert_ne!(made(outputs.clone(), &[], false), made(outputs, &[], true));
        }
    }

    #[test]
    fn the_validator_takes_it_with_the_skip_and_without() {
        use crate::emit::validator::Validator;
        let Ok(mut v) = Validator::load(Validator::default_path().as_deref()) else {
            eprintln!("no dxil.dll: not validated");
            return;
        };
        for skip in [false, true] {
            for (what, outputs, ps) in [
                ("position", position(), Vec::new()),
                ("several", several(), Vec::new()),
                ("primitive id", several(), primitive_id()),
            ] {
                let mut dxil = made(outputs, &ps, skip);
                v.validate(&mut dxil)
                    .unwrap_or_else(|e| panic!("{what}, skip {skip}: DXIL validation failed: {e}"));
            }
        }
    }

    /// The pictures of the stage with the skip and without, on the host's
    /// card (WARP with `DARNER_WARP=1`).
    #[cfg(windows)]
    mod drawn {
        use super::*;
        use crate::emit::host::{GPU_TEST_LOCK, Host};
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::core::{Interface, PCSTR};

        /// Pixels a side of one case's square. Four floats a pixel make a
        /// row 256 bytes, the row pitch a copy asks for.
        const SIDE: usize = 16;

        /// A vertex: its position in clip space and one value.
        type Vertex = [f32; 5];

        /// The value every case continues over the rectangle: linear in
        /// the place on the screen.
        fn value(x: f32, y: f32) -> f32 {
            1.0 + x + 2.0 * y
        }

        fn at(x: f32, y: f32) -> Vertex {
            [x, y, 0.5, 1.0, value(x, y)]
        }

        /// A stage that passes `inputs` on as `outputs`, column for column;
        /// a pixel stage writes (1, the value, 0, 0) instead.
        fn pass(pixel: bool, inputs: Vec<SigElement>, outputs: Vec<SigElement>) -> Vec<u8> {
            let mut s = Shader::new(pixel);
            s.inputs = inputs;
            s.outputs = outputs;
            let b = s.entry;
            let (void, f32t) = (s.t.void, s.t.f32);
            let vertex = s.m.undef(s.t.i32);
            let mut stores = Vec::new();
            if pixel {
                // (Input 1: the value.)
                let args = [s.m.i32(1), s.m.i32(0), s.m.i8(0), vertex];
                let v = s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args);
                let (one, zero) = (s.m.f32(1.0f32.to_bits()), s.m.f32(0));
                stores.extend([(0, 0, one), (0, 1, v), (0, 2, zero), (0, 3, zero)]);
            } else {
                for id in 0..s.inputs.len() {
                    for col in 0..s.inputs[id].cols {
                        let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), vertex];
                        let v = s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args);
                        stores.push((id, col, v));
                    }
                }
            }
            for (id, col, v) in stores {
                let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), v];
                s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &args);
            }
            s.m.terminate(b, Term::Ret);
            s.finish()
        }

        fn code(dxil: &[u8]) -> D3D12_SHADER_BYTECODE {
            D3D12_SHADER_BYTECODE { pShaderBytecode: dxil.as_ptr().cast(), BytecodeLength: dxil.len() }
        }

        fn resource(
            device: &ID3D12Device,
            heap: D3D12_HEAP_TYPE,
            desc: &D3D12_RESOURCE_DESC,
            state: D3D12_RESOURCE_STATES,
        ) -> ID3D12Resource {
            let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
            let mut r: Option<ID3D12Resource> = None;
            // SAFETY: valid descriptions and out pointer.
            unsafe { device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut r) }
                .expect("CreateCommittedResource");
            r.expect("a resource")
        }

        fn bytes(n: usize) -> D3D12_RESOURCE_DESC {
            D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: n as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            }
        }

        /// Each case drawn through the geometry stage into a square of its
        /// own, added up: per pixel how often it was drawn and the value.
        fn draw(host: &Host, cases: &[[Vertex; 3]], skip: bool) -> Vec<Vec<[f32; 2]>> {
            let device = &host.device;
            let interpolated = |interp, e: SigElement| SigElement { interp, ..e };
            let from_buffer = vec![element("POSITION", 0, 9, 0, 4), element("TEXCOORD", 0, 9, 1, 1)];
            let to_stage = vec![
                interpolated(4, element("SV_Position", 3, 9, 0, 4)),
                interpolated(2, element("TEXCOORD", 0, 9, 1, 1)),
            ];
            let vs = pass(false, from_buffer, to_stage.clone());
            let ps = pass(true, to_stage.clone(), vec![element("SV_Target", 16, 9, 0, 4)]);
            let gs = made(to_stage, &[], skip);
            let layout = [(c"POSITION", DXGI_FORMAT_R32G32B32A32_FLOAT, 0), (c"TEXCOORD", DXGI_FORMAT_R32_FLOAT, 16)]
                .map(|(name, format, offset)| D3D12_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(name.as_ptr().cast()),
                    SemanticIndex: 0,
                    Format: format,
                    InputSlot: 0,
                    AlignedByteOffset: offset,
                    InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                });
            let root = host.root_signature_for(&[]).expect("a root signature");
            let height = SIDE * cases.len();
            // SAFETY: D3D12 calls on live objects with valid descriptions;
            // everything the list names outlives its execution, which is
            // waited for below.
            unsafe {
                let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    // (A borrowed pointer the description never releases.)
                    pRootSignature: std::mem::transmute_copy(&root),
                    VS: code(&vs),
                    PS: code(&ps),
                    GS: code(&gs),
                    SampleMask: u32::MAX,
                    RasterizerState: D3D12_RASTERIZER_DESC {
                        FillMode: D3D12_FILL_MODE_SOLID,
                        CullMode: D3D12_CULL_MODE_NONE,
                        DepthClipEnable: true.into(),
                        ..Default::default()
                    },
                    InputLayout: D3D12_INPUT_LAYOUT_DESC {
                        pInputElementDescs: layout.as_ptr(),
                        NumElements: layout.len() as u32,
                    },
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    NumRenderTargets: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                desc.RTVFormats[0] = DXGI_FORMAT_R32G32B32A32_FLOAT;
                desc.BlendState.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: true.into(),
                    SrcBlend: D3D12_BLEND_ONE,
                    DestBlend: D3D12_BLEND_ONE,
                    BlendOp: D3D12_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D12_BLEND_ONE,
                    DestBlendAlpha: D3D12_BLEND_ONE,
                    BlendOpAlpha: D3D12_BLEND_OP_ADD,
                    RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
                    ..Default::default()
                };
                let pso: ID3D12PipelineState = device.CreateGraphicsPipelineState(&desc).expect("the pipeline");

                let picture = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: SIDE as u64,
                    Height: height as u32,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                };
                let target =
                    resource(device, D3D12_HEAP_TYPE_DEFAULT, &picture, D3D12_RESOURCE_STATE_RENDER_TARGET);
                let size = SIDE * 16 * height;
                let back = resource(device, D3D12_HEAP_TYPE_READBACK, &bytes(size), D3D12_RESOURCE_STATE_COPY_DEST);
                let vertices = size_of_val(cases);
                let input =
                    resource(device, D3D12_HEAP_TYPE_UPLOAD, &bytes(vertices), D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut p = std::ptr::null_mut();
                input.Map(0, None, Some(&mut p)).expect("Map");
                std::ptr::copy_nonoverlapping(cases.as_ptr().cast::<u8>(), p.cast::<u8>(), vertices);
                input.Unmap(0, None);

                let heap: ID3D12DescriptorHeap = device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                        NumDescriptors: 1,
                        ..Default::default()
                    })
                    .expect("a heap");
                let rtv = heap.GetCPUDescriptorHandleForHeapStart();
                device.CreateRenderTargetView(&target, None, rtv);

                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                        ..Default::default()
                    })
                    .expect("a queue");
                let alloc: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
                list.SetGraphicsRootSignature(&root);
                list.SetPipelineState(&pso);
                list.OMSetRenderTargets(1, Some(&rtv), false, None);
                list.ClearRenderTargetView(rtv, &[0.0; 4], None);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                list.IASetVertexBuffers(
                    0,
                    Some(&[D3D12_VERTEX_BUFFER_VIEW {
                        BufferLocation: input.GetGPUVirtualAddress(),
                        SizeInBytes: vertices as u32,
                        StrideInBytes: size_of::<Vertex>() as u32,
                    }]),
                );
                for case in 0..cases.len() {
                    let top = SIDE * case;
                    list.RSSetViewports(&[D3D12_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: top as f32,
                        Width: SIDE as f32,
                        Height: SIDE as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    }]);
                    list.RSSetScissorRects(&[RECT {
                        left: 0,
                        top: top as i32,
                        right: SIDE as i32,
                        bottom: (top + SIDE) as i32,
                    }]);
                    list.DrawInstanced(3, 1, 3 * case as u32, 0);
                }
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            // (A borrowed pointer the barrier never releases.)
                            pResource: std::mem::transmute_copy(&target),
                            Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                            StateBefore: D3D12_RESOURCE_STATE_RENDER_TARGET,
                            StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                        }),
                    },
                }]);
                // (Borrowed pointers the places never release.)
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&back),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                                Width: SIDE as u32,
                                Height: height as u32,
                                Depth: 1,
                                RowPitch: SIDE as u32 * 16,
                            },
                        },
                    },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&target),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                list.Close().expect("Close");
                queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
                queue.Signal(&fence, 1).expect("Signal");
                let start = std::time::Instant::now();
                while fence.GetCompletedValue() < 1 {
                    assert!(start.elapsed().as_secs() < 60, "the draws did not complete");
                    std::thread::yield_now();
                }
                device.GetDeviceRemovedReason().expect("the device is there");
                let mut p = std::ptr::null_mut();
                back.Map(0, None, Some(&mut p)).expect("Map");
                let pixels = std::slice::from_raw_parts(p.cast::<[f32; 4]>(), SIDE * height);
                let out = pixels
                    .chunks(SIDE * SIDE)
                    .map(|square| square.iter().map(|c| [c[0], c[1]]).collect())
                    .collect();
                back.Unmap(0, None);
                out
            }
        }

        #[test]
        fn the_skip_draws_the_same_pictures() {
            let _one = GPU_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let host = match Host::new() {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("no device: not drawn ({e})");
                    return;
                }
            };
            // The middle 8 x 8 pixels of the square.
            let (tl, tr) = (at(-0.5, 0.5), at(0.5, 0.5));
            let (bl, br) = (at(-0.5, -0.5), at(0.5, -0.5));
            // The corner between the other two is the first, the second, the third.
            let whole = [[tl, bl, tr], [tl, bl, br], [tl, br, bl]];
            // No corner: a w of its own, and a triangle that is no half rectangle.
            let mut far = tr;
            for v in &mut far[..4] {
                *v *= 2.0;
            }
            let triangles = [[tl, bl, far], [tl, bl, at(0.5, 0.25)]];
            let mut cases: Vec<[Vertex; 3]> = whole.into_iter().chain(triangles).collect();
            let drawn = cases.len();
            // One NaN (the title's, all bits set): in x, y or w of each vertex.
            for vertex in 0..3 {
                for component in [0, 1, 3] {
                    let mut case = whole[0];
                    case[vertex][component] = f32::from_bits(u32::MAX);
                    cases.push(case);
                }
            }
            // The title's tiles: x and y of all three.
            let mut tile = whole[0];
            for v in &mut tile {
                v[0] = f32::from_bits(u32::MAX);
                v[1] = v[0];
            }
            cases.push(tile);

            let (off, on) = (draw(&host, &cases, false), draw(&host, &cases, true));
            for (case, (off, on)) in off.iter().zip(&on).enumerate() {
                assert_eq!(off, on, "case {case}: the skip changes the picture");
                let count: f32 = on.iter().map(|p| p[0]).sum();
                if case >= drawn {
                    assert_eq!(count, 0.0, "case {case}: a rectangle left out was drawn");
                } else if case >= whole.len() {
                    assert!(count > 0.0 && count < 64.0, "case {case}: {count} pixels of a triangle");
                    assert!(on.iter().all(|p| p[0] <= 1.0), "case {case}: a pixel drawn twice");
                } else {
                    for (i, p) in on.iter().enumerate() {
                        let (x, y) = (i % SIDE, i / SIDE);
                        let inside = (4..12).contains(&x) && (4..12).contains(&y);
                        assert_eq!(p[0], f32::from(u8::from(inside)), "case {case}: pixel {x}, {y}");
                        if inside {
                            let want = value((x as f32 + 0.5) / 8.0 - 1.0, 1.0 - (y as f32 + 0.5) / 8.0);
                            assert!((p[1] - want).abs() < 1e-3, "case {case}: pixel {x}, {y}: {} for {want}", p[1]);
                        }
                    }
                }
            }
        }
    }
}
