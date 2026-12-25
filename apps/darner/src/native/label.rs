//! Whether Windows holds one of our programs for untrusted. Files and folders can carry a label for that; a program with a low one runs and writes
//! nowhere, on no drive, not even into a folder that everybody may write to. A new file takes it from its folder, so the native program can have
//! one while Darner itself, put there with its own, has none. All that is seen of it otherwise is "access is denied".
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Security::{
    ACE_HEADER, ACL, GetAce, GetFileSecurityW, GetSecurityDescriptorSacl, GetSidSubAuthority, GetSidSubAuthorityCount, LABEL_SECURITY_INFORMATION, SYSTEM_MANDATORY_LABEL_ACE,
};

/// The kind of entry that is a label.
const LABEL: u8 = 0x11;
/// What a program needs for our files: what no label gives it.
const USUAL: u32 = 0x2000;

/// How far Windows trusts what is at `path`, if a label says so.
fn trust(path: &Path) -> Option<u32> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // (Of words, so that it lies as the description wants it. A label takes some forty bytes.)
    let mut room = [0u64; 64];
    let size = u32::try_from(size_of_val(&room)).ok()?;
    let (mut needed, mut there, mut usual, mut list) = (0, 0, 0, std::ptr::null_mut::<ACL>());
    // SAFETY: the path ends in a nought, and nothing is written behind `room`; the description stays in it as long as `list` is looked at.
    let read = unsafe {
        GetFileSecurityW(path.as_ptr(), LABEL_SECURITY_INFORMATION, room.as_mut_ptr().cast(), size, &raw mut needed) != 0
            && GetSecurityDescriptorSacl(room.as_mut_ptr().cast(), &raw mut there, &raw mut list, &raw mut usual) != 0
    };
    if !read || there == 0 || list.is_null() {
        return None;
    }
    // SAFETY: Windows gave that list, in `room`, with so many entries; a label's has the form of `SYSTEM_MANDATORY_LABEL_ACE`, and whose it is
    // stands at its end with one number at least.
    unsafe {
        (0..u32::from((*list).AceCount)).find_map(|i| {
            let mut entry = std::ptr::null_mut();
            if GetAce(list, i, &raw mut entry) == 0 || (*entry.cast::<ACE_HEADER>()).AceType != LABEL {
                return None;
            }
            let whose = (&raw mut (*entry.cast::<SYSTEM_MANDATORY_LABEL_ACE>()).SidStart).cast();
            let last = (*GetSidSubAuthorityCount(whose)).checked_sub(1)?;
            Some(*GetSidSubAuthority(whose, u32::from(last)))
        })
    }
}

fn low(path: &Path) -> bool {
    trust(path).is_some_and(|trust| trust < USUAL)
}

/// What there is to say of a program that Windows holds for untrusted: which folder it has that from, and what gives that one the usual trust.
pub(super) fn says(program: &Path) -> Option<String> {
    if !low(program) {
        return None;
    }
    let from = program.ancestors().take_while(|at| low(at)).last().unwrap_or(program);
    let inside = if from.is_dir() { "(OI)(CI)" } else { "" };
    Some(format!(
        "Windows holds {} for untrusted (its label is \"Low\"), so this program may write nowhere; with the game closed, this gives it the usual trust: icacls \"{}\" /setintegritylevel \"{inside}M\"",
        from.display(),
        from.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::*;
    use std::process::Command;

    #[test]
    fn a_program_in_an_untrusted_folder_is_known() {
        let at = Scratch::new("label");
        let folder = at.0.join("game").join("native");
        std::fs::create_dir_all(&folder).unwrap();
        let (before, after) = (folder.join("before.exe"), folder.join("after.exe"));
        std::fs::write(&before, "").unwrap();
        assert!(!low(&before) && says(&before).is_none());
        let icacls = |to: &str| {
            let told = Command::new("icacls").arg(at.0.join("game")).args(["/setintegritylevel", to]).output().unwrap();
            assert!(told.status.success(), "{told:?}");
        };
        icacls("(OI)(CI)L");
        std::fs::write(&after, "").unwrap();
        assert!(low(&after) && !low(&at.0));
        let said = says(&after).unwrap();
        assert!(said.contains(&format!("icacls \"{}\" /setintegritylevel \"(OI)(CI)M\"", at.0.join("game").display())), "{said}");
        icacls("(OI)(CI)M");
        assert!(!low(&after) && says(&after).is_none());
        assert!(trust(&at.0.join("nothing")).is_none());
    }
}
