//! Files the program carries deflated (`build.rs`'s `pack`): the D3D12 runtime and the
//! game's Windows program, inflated where they are written out. Kept this way, darner.exe fits
//! the 50 MB a chat upload takes.

/// `packed` inflated.
pub(crate) fn inflate(packed: &[u8]) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::with_capacity(packed.len() * 3);
    flate2::read::DeflateDecoder::new(packed).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inflates_what_was_deflated() {
        use std::io::Write;
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&data).unwrap();
        assert_eq!(super::inflate(&z.finish().unwrap()).unwrap(), data);
    }
}
