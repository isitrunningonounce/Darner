include!(concat!(env!("OUT_DIR"), "/embedded_dlss.rs"));

pub(crate) fn install() -> std::io::Result<()> {
    if MODELS.is_empty() {
        return Ok(());
    }
    let folder = match darner_gpu::dlss::model_folder() {
        Some(path) => std::path::PathBuf::from(path),
        None => std::env::current_exe()?.with_file_name("dlss"),
    };
    std::fs::create_dir_all(&folder)?;
    for (name, bytes) in MODELS {
        use std::io::Write;
        let destination = folder.join(name);
        if destination.is_file() {
            continue;
        }
        let (mut staged, path) = staged_file(&folder, name)?;
        let written = staged.write_all(bytes).and_then(|()| staged.sync_all());
        drop(staged);
        let outcome = written.and_then(|()| {
            match publish(&path, &destination) {
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                result => result,
            }
        });
        let _ = std::fs::remove_file(path);
        outcome?;
    }
    Ok(())
}

fn staged_file(folder: &std::path::Path, name: &str) -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
    let path = folder.join(format!(".{name}.{}.part", std::process::id()));
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    Ok((file, path))
}

fn publish(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let from: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both paths are terminated and remain live for the call.
    // Flags zero keeps an existing destination intact.
    let moved = unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if moved == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}
