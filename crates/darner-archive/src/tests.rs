use super::*;

/// A container without parts, `len` bytes long, unlike any of another `mark`.
fn container(mark: u8, len: usize) -> Vec<u8> {
    let mut out = b"DXBC".to_vec();
    out.extend([mark; 16]);
    out.extend([1, 0, 0, 0]);
    out.extend((len as u32).to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.resize(len, mark);
    out
}

/// The record of `container`, its deflate stream of stored blocks. The first ends within the
/// magic, which would else lie there to be found as an unpacked container's.
fn record(name: &str, container: &[u8]) -> Vec<u8> {
    let mut packed = Vec::new();
    let (first, rest) = container.split_at(2);
    let mut blocks = std::iter::once(first).chain(rest.chunks(0xFFFF)).peekable();
    while let Some(block) = blocks.next() {
        packed.push(u8::from(blocks.peek().is_none()));
        packed.extend((block.len() as u16).to_le_bytes());
        packed.extend((!(block.len() as u16)).to_le_bytes());
        packed.extend(block);
    }
    let n = (packed.len() as u32 + 12).to_le_bytes();
    let mut out = vec![name.len() as u8 + 1];
    out.extend(name.as_bytes());
    out.extend([0, 0x32]);
    out.extend(n);
    out.extend(0x000D_DCE7_u32.to_le_bytes());
    out.extend(n);
    out.extend((container.len() as u32).to_le_bytes());
    out.extend(packed);
    out
}

fn found(name: &str, data: &[u8]) -> (Counts, Vec<(u64, Option<String>, u64)>) {
    let path = std::env::temp_dir().join(format!("darner-archive-{name}-{}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let out = Mutex::new(Vec::new());
    let counts = each(std::slice::from_ref(&path), 3, |s| {
        assert_eq!(s.hash, hash(s.container));
        out.lock().unwrap().push((s.hash, s.name.map(str::to_owned), s.offset));
    });
    std::fs::remove_file(&path).unwrap();
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|s| s.2);
    (counts.unwrap(), out)
}

#[test]
fn a_container_is_found_once_wherever_a_piece_ends() {
    let packed = container(1, 100_000);
    let packed = (hash(&packed), record("PS_some_name", &packed));
    let plain = container(2, 5000);
    // The marker lies behind the name (13 with its length), the NUL, the kind and a number.
    let marker = 1 + 12 + 1 + 1 + 4;
    for shift in [0, 3, 4, 5, 15, 19, 20, 40, 300, 60_000] {
        let mut data = vec![0u8; PIECE as usize - shift];
        let at = data.len() as u64;
        data.extend(&packed.1);
        data.resize(2 * PIECE as usize - shift, 0);
        let raw = data.len() as u64;
        data.extend(&plain);
        let (counts, found) = found("ends", &data);
        assert_eq!(counts, Counts { met: 2, handed: 2, damaged: 0 }, "{shift}");
        assert_eq!(found[0], (packed.0, Some("PS_some_name".into()), at + marker), "{shift}");
        assert_eq!(found[1], (hash(&plain), None, raw), "{shift}");
    }
}

#[test]
fn a_container_met_again_is_handed_over_once() {
    let one = record("VS_a", &container(1, 200));
    let (counts, found) = found("again", &[one.clone(), one, container(1, 200)].concat());
    assert_eq!((counts, found.len()), (Counts { met: 3, handed: 1, damaged: 0 }, 1));
}

#[test]
fn a_damaged_record_is_counted() {
    let mut broken = record("VS_a", &container(1, 200));
    // The length of its stored block no longer agrees with its complement.
    let at = 1 + 4 + 1 + 1 + 16 + 1;
    broken[at] ^= 1;
    let mut cut = record("VS_b", &container(2, 200));
    cut.truncate(cut.len() - 30);
    let (counts, found) = found("damage", &[broken, record("VS_c", &container(3, 200)), cut].concat());
    assert_eq!((counts, found.len()), (Counts { met: 1, handed: 1, damaged: 2 }, 1));
}

#[test]
fn the_stage_is_read_from_the_pipeline_state() {
    for (number, stage) in [(0, Some(ShaderKind::Pixel)), (5, Some(ShaderKind::Compute)), (13, Some(ShaderKind::Mesh)), (99, None)] {
        let mut code = container(0, 0x24);
        code[0x1C] = 1;
        code[0x20] = 0x24;
        code.extend(b"PSV0");
        code.extend(56u32.to_le_bytes());
        code.extend(52u32.to_le_bytes());
        code.extend([0; 24]);
        code.push(number);
        code.extend([0; 27]);
        let len = code.len() as u32;
        code[0x18..0x1C].copy_from_slice(&len.to_le_bytes());
        assert_eq!(kind(&Container::parse(&code).unwrap()), stage);
    }
}
