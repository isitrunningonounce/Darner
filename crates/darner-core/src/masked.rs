//! The player's Windows name is kept out of the logs: they get shared as they are, and paths of the profile's folder are all over them.
//!
//! Both workspaces have this file (the native program's core names it by its path).
use std::io::Write;

/// What stands in the name's place, as in the logs `darner zip-logs` packs.
const NAME: &[u8] = b"<user>";

fn is_separator(b: u8) -> bool {
    matches!(b, b'/' | b'\\')
}

/// The profile's folder (`USERPROFILE`), and a text's bytes that may still become it.
pub struct Mask {
    /// The folder's parts (`C:`, `Users`, the name); none: nothing is looked for.
    parts: Vec<Vec<u8>>,
    held: Vec<u8>,
}

/// How a text begins with the folder.
enum Found {
    No,
    /// It ends before that is known.
    Perhaps,
    /// The name is there, from and to.
    Name(usize, usize),
}

impl Mask {
    pub fn new() -> Mask {
        Mask::of(&std::env::var("USERPROFILE").unwrap_or_default())
    }

    fn of(profile: &str) -> Mask {
        let parts: Vec<Vec<u8>> = profile.trim().split(['/', '\\']).filter(|p| !p.is_empty()).map(|p| p.as_bytes().to_vec()).collect();
        // (A folder with nothing above it is a word like any other.)
        Mask { parts: if parts.len() < 2 { Vec::new() } else { parts }, held: Vec::new() }
    }

    fn look(&self, text: &[u8]) -> Found {
        let (mut at, mut name) = (0, 0);
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                // (One or two of them: paths in quotes have each twice.)
                let run = text[at..].iter().take_while(|b| is_separator(**b)).count();
                match (run, at + run == text.len()) {
                    (_, true) => return Found::Perhaps,
                    (0, _) => return Found::No,
                    _ => at += run,
                }
            }
            name = at;
            let here = &text[at..];
            let len = part.len().min(here.len());
            if !here[..len].eq_ignore_ascii_case(&part[..len]) {
                return Found::No;
            }
            if len < part.len() {
                return Found::Perhaps;
            }
            at += len;
        }
        match text.get(at) {
            None => Found::Perhaps,
            // (A longer name that begins alike.)
            Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || !b.is_ascii() => Found::No,
            Some(_) => Found::Name(name, at),
        }
    }

    /// The text behind what came before, the name left out. Its last bytes wait for the next call if they may be the folder's beginning.
    pub fn next(&mut self, text: &[u8]) -> Vec<u8> {
        if self.parts.is_empty() {
            return text.to_vec();
        }
        self.held.extend_from_slice(text);
        let first = self.parts[0][0];
        let (mut out, mut copied, mut at) = (Vec::with_capacity(self.held.len()), 0, 0);
        while at < self.held.len() {
            if self.held[at].eq_ignore_ascii_case(&first) {
                match self.look(&self.held[at..]) {
                    Found::No => {}
                    Found::Perhaps => break,
                    Found::Name(from, to) => {
                        out.extend_from_slice(&self.held[copied..at + from]);
                        out.extend_from_slice(NAME);
                        copied = at + to;
                        at = copied;
                        continue;
                    }
                }
            }
            at += 1;
        }
        out.extend_from_slice(&self.held[copied..at]);
        self.held.drain(..at);
        out
    }

    /// What still waited: the text is over.
    pub fn rest(&mut self) -> Vec<u8> {
        // (With an end behind it what waits is the folder or is not.)
        let mut out = self.next(b"\n");
        out.append(&mut self.held);
        out.pop();
        out
    }
}

impl Default for Mask {
    fn default() -> Self {
        Mask::new()
    }
}

/// Writes whole lines without the name.
pub struct Masked<W>(W, Mask);

impl<W: Write> Masked<W> {
    pub fn new(to: W) -> Masked<W> {
        Masked(to, Mask::new())
    }
}

impl<W: Write> Write for Masked<W> {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        let mut out = self.1.next(text);
        out.append(&mut self.1.rest());
        self.0.write_all(&out).map(|()| text.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(profile: &str, text: &str) -> String {
        let mut mask = Mask::of(profile);
        let mut out = mask.next(text.as_bytes());
        out.extend(mask.rest());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_name_goes_and_the_rest_stays() {
        for (text, wanted) in [
            (r"file=C:\Users\Al Ice\AppData\x.bin end", r"file=C:\Users\<user>\AppData\x.bin end"),
            (r"c:/users/AL ICE/a and C:\Users\Al Ice\b", r"c:/users/<user>/a and C:\Users\<user>\b"),
            (r#"{"at":"C:\\Users\\Al Ice\\x"}"#, r#"{"at":"C:\\Users\\<user>\\x"}"#),
            (r"home C:\Users\Al Ice", r"home C:\Users\<user>"),
            (r"C:\Users\Al Ice2\x C:\Users\Bob\x Al Ice CC:", r"C:\Users\Al Ice2\x C:\Users\Bob\x Al Ice CC:"),
            ("C:\\Users\\Al Ice\nnext C", "C:\\Users\\<user>\nnext C"),
        ] {
            assert_eq!(whole(r"C:\Users\Al Ice", text), wanted);
        }
        assert_eq!(whole(r"D:\Profiles\Zoë", r"D:\Profiles\Zoë\x"), r"D:\Profiles\<user>\x");
        assert_eq!(whole("", r"C:\Users\Al Ice\x"), r"C:\Users\Al Ice\x");
        assert_eq!(whole("C:", r"C:\x"), r"C:\x");
    }

    #[test]
    fn text_in_pieces_comes_out_the_same() {
        let text = r"a CC:\Users\Alice\x C:\Users\Alice, C:\User C:\Users\Alicent C:";
        for size in 1..text.len() {
            let mut mask = Mask::of(r"C:\Users\Alice");
            let mut out: Vec<u8> = text.as_bytes().chunks(size).flat_map(|c| mask.next(c)).collect();
            out.extend(mask.rest());
            assert_eq!(String::from_utf8(out).unwrap(), r"a CC:\Users\<user>\x C:\Users\<user>, C:\User C:\Users\Alicent C:", "{size}");
        }
    }

    #[test]
    fn a_writer_gives_lines_on_at_once() {
        let mut to = Masked(Vec::new(), Mask::of(r"C:\Users\Alice"));
        to.write_all(b"drive C").unwrap();
        assert_eq!(to.0, b"drive C");
        to.write_all(b"\nC:\\Users\\Alice\\x\n").unwrap();
        assert_eq!(to.0, b"drive C\nC:\\Users\\<user>\\x\n");
    }
}
