//! `cargo run --example tune_wav -- <file.wav>`: the window's music as a file.
fn main() {
    let tune = darner_setup::tune::make();
    let (rate, bytes) = (darner_setup::tune::RATE as u32, tune.len() as u32 * 2);
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 2, 0]);
    out.extend(rate.to_le_bytes());
    out.extend((rate * 4).to_le_bytes());
    out.extend([4, 0, 16, 0]);
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    out.extend(tune.iter().flat_map(|v| v.to_le_bytes()));
    std::fs::write(std::env::args().nth(1).expect("a file's name"), out).expect("writing it");
}
