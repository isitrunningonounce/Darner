//! Content anchors find long equal spans even when adjacent size variants of
//! a shader differ in length. Only used while bundling the native library.
pub fn copies(bytes: &[u8]) -> Vec<(u32, u32, u32)> {
    const WINDOW: usize = 32768; // shorter distances already fit in DEFLATE
    const MIN: usize = 128;
    if bytes.len() > u32::MAX as usize || bytes.len() <= WINDOW {
        return Vec::new();
    }
    let mut last = vec![u32::MAX; 1 << 19];
    let mut copies = Vec::new();
    let mut at = 0;
    while at + MIN <= bytes.len() {
        let start = at;
        at += 1;
        let key = u64::from_le_bytes(bytes[start..start + 8].try_into().unwrap());
        // Sample by content, not by position. A collision can only lose a match.
        let hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
        if key == 0 || hash & 31 != 0 {
            continue;
        }
        let from = std::mem::replace(&mut last[(hash >> 5) as usize], start as u32) as usize;
        if from >= start || start - from <= WINDOW {
            continue;
        }
        let n = bytes[from..start]
            .iter()
            .zip(&bytes[start..])
            .take_while(|(a, b)| a == b)
            .count();
        if n >= MIN {
            copies.push((from as u32, start as u32, n as u32));
            at = start + n;
        }
    }
    copies
}
