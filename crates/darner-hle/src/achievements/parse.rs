//! Reads the title's achievement update: the JSON body it hands its HTTP
//! library when an achievement moves (`"action": "progressUpdate"` with an
//! `"achievements"` array of `{ "id", "percentComplete" }`).
//!
//! A small bounded decoder of that one shape: anything else, or anything
//! malformed, gives no events rather than a guess. Ported (credited in
//! NOTICE.md).

/// The most bytes a body may have to be read at all.
pub(super) const MAX_BODY: usize = 64 * 1024;

struct Cursor<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Cursor { text, pos: 0 }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.as_bytes().get(at).copied()
    }

    fn peek(&mut self) -> Option<u8> {
        while self.byte(self.pos).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
        self.byte(self.pos)
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> Option<&'a str> {
        if !self.take(b'"') {
            return None;
        }
        let start = self.pos;
        while let Some(c) = self.byte(self.pos) {
            self.pos += 1;
            match c {
                b'"' => return self.text.get(start..self.pos - 1),
                b'\\' => {
                    let escape = self.byte(self.pos)?;
                    self.pos += 1;
                    if escape == b'u' {
                        for _ in 0..4 {
                            if !self.byte(self.pos)?.is_ascii_hexdigit() {
                                return None;
                            }
                            self.pos += 1;
                        }
                    } else if !matches!(escape, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') {
                        return None;
                    }
                }
                0..=31 => return None,
                _ => {}
            }
        }
        None
    }

    /// One value, as the text it spans; nested values are checked and skipped.
    fn value(&mut self, depth: usize) -> Option<&'a str> {
        if depth > 24 {
            return None;
        }
        let first = self.peek()?;
        let start = self.pos;
        match first {
            b'"' => {
                self.string()?;
            }
            b'{' => {
                self.pos += 1;
                if !self.take(b'}') {
                    loop {
                        self.string()?;
                        if !self.take(b':') {
                            return None;
                        }
                        self.value(depth + 1)?;
                        if self.take(b'}') {
                            break;
                        }
                        if !self.take(b',') {
                            return None;
                        }
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                if !self.take(b']') {
                    loop {
                        self.value(depth + 1)?;
                        if self.take(b']') {
                            break;
                        }
                        if !self.take(b',') {
                            return None;
                        }
                    }
                }
            }
            _ => {
                while self
                    .byte(self.pos)
                    .is_some_and(|c| !matches!(c, b' ' | b'\r' | b'\n' | b'\t' | b',' | b']' | b'}'))
                {
                    self.pos += 1;
                }
                let token = self.text.get(start..self.pos)?;
                let number = token.as_bytes().first().is_some_and(|c| c.is_ascii_digit() || *c == b'-')
                    && token.parse::<f64>().is_ok();
                if !matches!(token, "true" | "false" | "null") && !number {
                    return None;
                }
            }
        }
        self.text.get(start..self.pos)
    }
}

/// The members of one object, or `None` when `text` is not exactly one object.
fn object(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut c = Cursor::new(text);
    let mut entries = Vec::new();
    if !c.take(b'{') {
        return None;
    }
    if !c.take(b'}') {
        loop {
            let key = c.string()?;
            if !c.take(b':') {
                return None;
            }
            let value = c.value(1)?;
            entries.push((key, value));
            if c.take(b'}') {
                break;
            }
            if !c.take(b',') {
                return None;
            }
        }
    }
    if c.peek().is_some() {
        return None;
    }
    Some(entries)
}

/// The one member called `name` (`None` when missing or there twice).
fn field<'a>(entries: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    let mut found = entries.iter().filter(|(key, _)| *key == name).map(|(_, value)| *value);
    let value = found.next()?;
    if found.next().is_some() { None } else { Some(value) }
}

/// A whole number, bare or in quotes.
fn integer(value: &str) -> Option<u32> {
    let number = if value.starts_with('"') {
        value.strip_prefix('"')?.strip_suffix('"')?
    } else {
        value
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

/// The `(id, percent)` pairs of an update body, for ids `1..=count` and percents
/// up to 100. Empty for any other body.
pub(super) fn parse_update(body: &str, count: usize) -> Vec<(u32, u32)> {
    if body.len() > MAX_BODY {
        return Vec::new();
    }
    let Some(root) = object(body) else {
        return Vec::new();
    };
    if field(&root, "action") != Some("\"progressUpdate\"") {
        return Vec::new();
    }
    let Some(array) = field(&root, "achievements") else {
        return Vec::new();
    };
    let mut c = Cursor::new(array);
    let mut events = Vec::new();
    if !c.take(b'[') || c.take(b']') {
        return events;
    }
    loop {
        let Some(raw) = c.value(1) else {
            return Vec::new();
        };
        if let Some(entry) = object(raw) {
            let id = field(&entry, "id").and_then(integer);
            let pct = field(&entry, "percentComplete").and_then(integer);
            if let (Some(id), Some(pct)) = (id, pct) {
                if (1..=count as u32).contains(&id) && pct <= 100 {
                    events.push((id, pct));
                }
            }
        }
        if c.take(b']') {
            break;
        }
        if !c.take(b',') {
            return Vec::new();
        }
    }
    if c.peek().is_some() {
        return Vec::new();
    }
    events
}

#[cfg(test)]
mod tests {
    use super::parse_update;

    #[test]
    fn reads_ids_and_percents_bare_or_quoted() {
        let body = r#"{"achievements":[{"percentComplete":74,"id":"34"},{"id":1,"percentComplete":"100"}],"action":"progressUpdate"}"#;
        assert_eq!(parse_update(body, 54), vec![(34, 74), (1, 100)]);
    }

    #[test]
    fn other_or_broken_bodies_give_nothing() {
        for body in [
            r#"{"action":"progressUpdate","achievements":[{"id":1},{"percentComplete":100}]}"#,
            r#"{"nested":{"action":"progressUpdate"},"achievements":[{"id":1,"percentComplete":100}]}"#,
            r#"{"action":"progressUpdate","achievements":[{"id":1,"id":2,"percentComplete":100}]}"#,
            r#"{"action":"progressUpdate","achievements":[{"id":55,"percentComplete":100},{"id":1,"percentComplete":101}]}"#,
            r#"{"action":"progressUpdate","achievements":[{"id":1,"percentComplete":100}]} trailing"#,
            r#"{"action":"somethingElse","achievements":[{"id":1,"percentComplete":100}]}"#,
            "not json",
        ] {
            assert!(parse_update(body, 54).is_empty(), "{body}");
        }
    }

    #[test]
    fn too_long_a_body_is_not_read() {
        let pad = " ".repeat(super::MAX_BODY);
        let body = format!(r#"{{"action":"progressUpdate","achievements":[{{"id":1,"percentComplete":100}}]}}{pad}"#);
        assert!(parse_update(&body, 54).is_empty());
    }
}
