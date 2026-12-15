# Building and testing on Linux

Darner is a Windows program, but it builds on Linux: cargo-xwin cross-compiles it for `x86_64-pc-windows-msvc`
with Microsoft's CRT and Windows SDK, which it downloads once. The result runs under Proton
(`docs/linux-proton.md`). The checks of CONTRIBUTING.md rule 4 run the same way, with the tests run under Wine.

## What you need
- Rust (rustup) with the target: `rustup target add x86_64-pc-windows-msvc`
- cargo-xwin: `cargo install --locked cargo-xwin`
- clang and lld (`clang-cl`, `lld-link`), and dxc for the shaders: on Arch `clang lld directx-shader-compiler`.
  The build finds dxc on `PATH`, or where `DXC` names it (`apps/darner/build.rs`).
- Steam with Proton Experimental, to run the game and the tests.

cargo-xwin asks once to accept Microsoft's license for the CRT and SDK it downloads; `XWIN_ACCEPT_LICENSE=1`
accepts it without asking.

## Build
```sh
cargo xwin build --release -p darner --target x86_64-pc-windows-msvc
```
The exe is `target/x86_64-pc-windows-msvc/release/darner.exe`. To play it, put it where your Steam shortcut
points (or point the shortcut at it, then pick Proton Experimental again: editing the Target resets it).

The other checks of rule 4:
```sh
cargo xwin check --workspace --features diagnostics --target x86_64-pc-windows-msvc
cargo xwin test --workspace --no-run --target x86_64-pc-windows-msvc
```

## Run the tests under Wine
`cargo xwin test` builds Windows test exes but cannot run them; run them with Proton's Wine. Make a prefix once
(any empty folder; Proton fills it):
```sh
PROTON="$HOME/.local/share/Steam/steamapps/common/Proton - Experimental"
mkdir -p ~/darner-test
STEAM_COMPAT_CLIENT_INSTALL_PATH=~/.local/share/Steam STEAM_COMPAT_DATA_PATH=~/darner-test \
  "$PROTON/proton" run cmd /c exit
```
Then run a crate's test exe (the path `cargo xwin test --no-run -p <crate>` prints), with Proton's D3D12
(vkd3d-proton) and DXGI (DXVK) as `proton run` would use them, so the GPU tests use your card:
```sh
WINEPREFIX=~/darner-test/pfx WINEDLLOVERRIDES="d3d12,d3d12core,dxgi,d3d11,d3d10core=n,b" WINEDEBUG=-all \
  __GL_SHADER_DISK_CACHE_SIZE=4294967295 \
  "$PROTON/files/bin/wine" target/x86_64-pc-windows-msvc/debug/deps/darner_gpu-<hash>.exe [filter]
```
`__GL_SHADER_DISK_CACHE_SIZE` is for NVIDIA: without it the driver may trim its shared shader cache, the one your
game's cache is in.

State the result as what it is: unit tests under Wine, on which card and driver. A few tests fail under Wine
on `main` too: in `darner`, `preload::tests::a_silent_child_is_killed_by_the_watchdog` and
`preload::start::tests::an_empty_cache_gets_the_newest_older_list`; `offline_store`'s
`query_machine_code_handles_inline_completion_and_failure_without_a_late_state_overwrite` fails about one run in
three.

## Shaders compiled at run time
Helper shaders that Darner compiles while it runs (`D3DCompile`) are built under Proton by Wine's own compiler
(vkd3d-shader), not Microsoft's. Write them so both build them the same:
- no `Load` on `RWByteAddressBuffer` (use `RWStructuredBuffer<uint>`);
- no two-dimensional `groupshared` arrays (Wine compiles them but indexes them wrong; use `a[y * W + x]`);
- root signatures from the `#define RS` text (`root_text::make`), not the `[RootSignature]` attribute, which Wine ignores;
- some intrinsics are missing in some shaders (`isfinite` was one).

A compile test under Wine (above) finds what Wine refuses; what it builds wrong shows only on the GPU.
