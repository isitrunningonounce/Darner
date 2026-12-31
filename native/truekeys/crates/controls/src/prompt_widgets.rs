//! Prompt widgets are rebuilt on demand. A visible hold ring may not run
//! the resolver again for the entire time it is on screen. Re-read its
//! token when input is processed. Both mouse and keyboard prompts can
//! reuse the same widget while a held action changes.

#[derive(Clone, Copy)]
struct Widget {
    address: usize,
    vtable: usize,
}

// Keep only a handful of candidate addresses. Never dereference a remembered
// pointer directly. Even the widget itself may have been destroyed or reused.
#[derive(Clone, Copy)]
pub(crate) struct Widgets {
    slots: [Option<Widget>; 12],
    next: usize,
}

fn visible(bytes: &[u8]) -> bool {
    bytes[0x149] & 4 == 0 && bytes[0x155] == 1
}

fn pointer(bytes: &[u8], offset: usize) -> usize {
    usize::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

impl Widgets {
    pub const fn new() -> Self {
        Self {
            slots: [None; 12],
            next: 0,
        }
    }

    pub fn remember(&mut self, address: usize, vtable: usize) {
        if let Some(w) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|w| w.address == address)
        {
            w.vtable = vtable;
            return;
        }
        self.slots[self.next] = Some(Widget { address, vtable });
        self.next = (self.next + 1) % self.slots.len();
    }

    pub fn visit(&self, read: impl Fn(usize, &mut [u8]) -> bool, mut observe: impl FnMut(&str)) {
        for w in self.slots.iter().flatten() {
            let mut token = [0; 96];
            if let Some(text) = w.current(&read, &mut token) {
                observe(text);
            }
        }
    }
}

impl Widget {
    fn current<'a>(
        &self,
        read: &impl Fn(usize, &mut [u8]) -> bool,
        token: &'a mut [u8],
    ) -> Option<&'a str> {
        let mut bytes = [0; 0x1cc];
        if !read(self.address, &mut bytes) || pointer(&bytes, 0) != self.vtable || !visible(&bytes)
        {
            return None;
        }
        let count = i32::from_le_bytes(bytes[0x1c8..].try_into().ok()?);
        if count <= 0 {
            return None;
        }
        if !read(pointer(&bytes, 0x160), token) {
            return None;
        }
        let len = token.iter().position(|&b| b == 0).unwrap_or(token.len());
        let prompt = core::str::from_utf8(&token[..len]).ok()?;

        // A screen can hide a whole panel without changing the icon itself.
        let mut parent = pointer(&bytes, 0x70);
        let mut child = self.address;
        for _ in 0..32 {
            if parent == 0 || parent == child {
                return Some(prompt);
            }
            if !read(parent, &mut bytes[..0x156]) || !visible(&bytes) {
                return None;
            }
            child = parent;
            parent = pointer(&bytes, 0x70);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn widget(token: usize) -> [u8; 0x1cc] {
        let mut bytes = [0; 0x1cc];
        bytes[..8].copy_from_slice(&1234usize.to_le_bytes());
        bytes[0x155] = 1;
        bytes[0x160..0x168].copy_from_slice(&token.to_le_bytes());
        bytes[0x1c8] = 1;
        bytes
    }

    fn copy(src: &[u8], dst: &mut [u8]) -> bool {
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        true
    }

    #[test]
    fn cached_prompt_follows_live_token_and_visibility() {
        let mut widgets = Widgets::new();
        widgets.remember(1, 1234);
        let mut w = widget(2);
        let mut panel = widget(0);
        w[0x70..0x78].copy_from_slice(&3usize.to_le_bytes());
        let check = |w: &[u8], panel: &[u8], token: &str| {
            let mut observed = None;
            widgets.visit(
                |at, buf| match at {
                    1 => copy(w, buf),
                    2 => copy(token.as_bytes(), buf),
                    3 => copy(panel, buf),
                    _ => false,
                },
                |s| observed = Some(alloc::string::String::from(s)),
            );
            observed
        };
        let drop = "INPUTHC_0xa9f2f468";
        w[0x1c8] = 0;
        assert_eq!(check(&w, &panel, drop), None);
        w[0x1c8] = 1;
        assert_eq!(check(&w, &panel, drop).as_deref(), Some(drop));
        let cancel = "~INPUTHC_0x83809060~";
        assert_eq!(check(&w, &panel, cancel).as_deref(), Some(cancel));
        panel[0x149] = 4;
        assert_eq!(check(&w, &panel, drop), None);
        panel[0x149] = 0;
        w[0x155] = 0;
        assert_eq!(check(&w, &panel, drop), None);
        w[0x155] = 1;
        w[0] = 0;
        assert_eq!(check(&w, &panel, drop), None);
        widgets.visit(|_, _| false, |_| panic!("unreadable widget"));
    }
}
