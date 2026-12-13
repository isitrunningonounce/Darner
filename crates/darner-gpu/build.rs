//! Compiles D3D12 Memory Allocator and the layer's two C functions over it (`d3d12ma/`), for
//! `src/texheap.rs`. Only a Windows target has D3D12.

fn main() {
    println!("cargo:rerun-if-changed=d3d12ma");
    // The directory line covers files added or removed; these name the files
    // compiled below and the header both of them include, so an edit of one
    // reruns the build even where a directory timestamp would not.
    println!("cargo:rerun-if-changed=d3d12ma/D3D12MemAlloc.cpp");
    println!("cargo:rerun-if-changed=d3d12ma/D3D12MemAlloc.h");
    println!("cargo:rerun-if-changed=d3d12ma/shim.cpp");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include("d3d12ma")
        // darner.exe beside the title (a double click's start) loads the game folder's
        // MSVCP140, an older one (14.29), whose _Mtx_lock reads null on a mutex made by the
        // newer constexpr constructor: a crash at MSVCP140+0x12f70 at the first lock.
        .define("_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR", None)
        .file("d3d12ma/D3D12MemAlloc.cpp")
        .file("d3d12ma/shim.cpp")
        .warnings(false)
        .compile("darner_d3d12ma");
    forwarder();
}

/// `forward/nvngx.rs` as a DLL in `OUT_DIR`, which `dlss/neural.rs` carries.
fn forwarder() {
    println!("cargo:rerun-if-changed=forward/nvngx.rs");
    let var = |name: &str| std::env::var_os(name).expect("cargo sets it");
    let out = std::path::PathBuf::from(var("OUT_DIR")).join("darner_nvngx.dll");
    // A cross build names its linker to cargo (cargo-xwin: lld-link), which hands it to build
    // scripts as RUSTC_LINKER. Without it rustc looks for MSVC's link.exe, which Linux lacks.
    let linker = std::env::var_os("RUSTC_LINKER").map(|path| {
        let mut arg = std::ffi::OsString::from("linker=");
        arg.push(path);
        ["-C".into(), arg]
    });
    let status = std::process::Command::new(var("RUSTC"))
        .args(["--crate-type", "cdylib", "--crate-name", "darner_nvngx", "--edition", "2021"])
        .args(["-C", "opt-level=2", "-C", "panic=abort", "-C", "strip=symbols", "-C", "target-feature=+crt-static"])
        // No debug record: it would name this machine's folders in the released program.
        .args(["-C", "link-arg=/DEBUG:NONE"])
        .arg("--target")
        .arg(var("TARGET"))
        .arg("-o")
        .arg(&out)
        .arg("forward/nvngx.rs")
        .args(linker.into_iter().flatten())
        .status()
        .expect("rustc runs");
    assert!(status.success(), "the DLSS 5 forwarder did not compile");
}
