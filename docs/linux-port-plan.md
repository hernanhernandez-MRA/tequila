# Linux native port — plan

Goal: build GTA VI (ProjectScarlett / Cyberleek 1.0.2.1) **natively** on this Linux PC the way
Tequila's native mode does — ahead-of-time (AOT) compile the game's shaders into `render.pack`
from the player's own files, instead of translating them at run time — and run it here.

Status of this doc: plan, written 2026-12-26 from a read of the tree. **Phase 1 and Phase 2 (Path A)
DONE 2026-12-26** — the native renderer runs under Wine/vkd3d on the RTX 5060 Ti; see
"Phase 2 — result" below and the vault handoff `2026-12-26 1535 Tequila Path A - native renderer RUNS
on the 5060 Ti`. Phase 4 (launcher on Linux) is the open work. Fork:
`hernanhernandez-MRA/tequila` (local `origin`), upstream `recompdev/tequila` as `upstream`.

---

## 1. What the tree actually is (verified)

The repo has **two** workspaces, and the names overlap confusingly:

- **Repo root** (`Cargo.toml`, `crates/*`, `apps/*`) — the **VODKA-lineage classic runtime** plus
  the **AOT native-build tooling**. This is the same code family as `~/Projects/vodka-patched/source`
  (VODKA), *plus* `larp-pack`, `larp-archive`, `larp-recomp`, `larp-modman`. It already ships Linux
  support under `linux/` (cross-compiles the Windows CLI, runs it via Wine/Proton + vkd3d-proton).
- **`native/`** (separate workspace, `exclude`d from the root) — the **Windows D3D12 native
  renderer**: `tequila-native.exe` + `tequila_native.dll`. This is Tequila's "native mode" renderer.
  Windows-only (D3D12, Win32 input/overlay).

### The native-build flow (from `apps/larp/src/native.rs`)

`tequila run <game> --execute` does:

1. writes the embedded `tequila_native.dll` + `tequila-native.exe` into a `native/` folder beside
   the launcher (nothing is written among the game's files);
2. **makes `render.pack` once from the game's files** (`making.rs` → `larp-pack`);
3. `render.pipelines` — the engine's pipeline list (what Tequila saw the engine create, plus a
   carried list);
4. `tequila-native.exe` builds `tequila.exe` (the game program) at each start and runs it with the
   D3D12 renderer;
5. `LARP_ENGINE` (`native` / `classic` / `auto`) chooses; if native can't run, classic starts.

`render.pack` format: `HUSTLER2` header, per-program records (hash, stage, form, code offset),
DXIL shader-model-6.6 code + `VSH5` binding data. See `native/docs/MAKING_THE_PACK.md` (full spec).

## 2. Portability audit (what builds on Linux today)

**Verified:** `cargo check -p larp-pack` **passes on Linux in ~14 s** (dev profile, no target
override). The AOT toolchain compiles natively.

| piece | state on Linux |
|---|---|
| `larp-pack` (pack maker, `make-pack` CLI) | **compiles clean** (deps: blake3, larp-archive, larp-shader) |
| `larp-shader` core (console→DXIL translator) | **compiles**; the only Win-specific code is the validator |
| `larp-shader` validator (`emit/validator.rs`) | loads Windows `dxil.dll` via `windows-sys` `LoadLibraryW`. **Only used with `--check`.** Core make-pack never calls it. |
| `larp-archive`, `larp-formats`, `larp-deflate`, `larp-opus` | portable |
| `larp-tracy` | portable ("works the same on Windows and under Wine") |
| `native/` D3D12 renderer (`tequila-native.exe`) | **Windows-only** — the hard part |
| `apps/larp/src/native/window.rs` (44 KB UI) | Windows UI, not needed for a headless build |

Two things to confirm in Phase 1 (compile ≠ run):
- **linking**: a Linux *binary* that references `LoadLibraryW` may not link. If so, gate the
  validator behind `#[cfg(windows)]` (it's only for `--check`).
- **runtime**: `make-pack` without `--check` should produce `render.pack` unchanged.

## 3. The key decision — what renders the game on Linux

`render.pack` is consumed by the **D3D12 renderer**. On Linux there are three ways to run it:

- **Path A — AOT pack + Windows renderer under Wine/vkd3d (recommended first).**
  Make `render.pack` natively on Linux (fast, no Windows needed), then run the existing Windows
  native renderer under Wine/vkd3d like `linux/` already does for the classic runtime.
  *Gain:* skips run-time console→D3D12 shader translation (Tequila's main win: native 42 vs
  classic 30 FPS). *Cost:* least work; reuses `linux/`. *Risk:* the D3D12 renderer under
  vkd3d is untested here. *Not* a Linux-native binary.
- **Path B — port the D3D12 renderer to Vulkan (true native, long-term).**
  Rewrite `native/`'s renderer against Vulkan. *Gain:* a real Linux-native program, no D3D12→Vulkan
  hop. *Cost:* very large (the whole renderer). This is the "own Linux port" end-state.
- **Path C — Linux-native runtime that reads `render.pack` via Vulkan.**
  Middle ground: a Vulkan backend that consumes the AOT pack. *Cost:* large but bounded.

**Recommendation:** do **Phase 1** (AOT tooling runs on Linux) now — it's a prerequisite for every
path and is nearly free. Then **Path A** as the first runnable end-to-end (fastest route to a
playable native-build on this PC), and treat **Path B/C** as the follow-on once the pack pipeline is
proven. Decide A-vs-B explicitly before Phase 2.

## 4. Phases

### Phase 1 — AOT pack maker runs on Linux  *(start here)*
- [x] `cargo build -p larp-pack --release` (native). If it fails to link on `LoadLibraryW`, gate
      `emit/validator.rs` behind `#[cfg(windows)]` (keep `--check` working on Windows only).
- [x] Run `make-pack` against the staged game (`/run/media/hernan/Data/scarlett-run/`, the
      Cyberleek 1.0.2.1 build) → produce `render.pack`. Confirm it matches the documented format
      (`HUSTLER2`, program counts from `MAKING_THE_PACK.md`).
- [ ] Port `--check` validation to Linux `dxc` (or leave it Windows-only for now).
- [x] Record the pack's identity (`larp_pack::identity(card)`) and program counts.

### Phase 2 — wire the pack into a runnable game  *(decide Path A vs B/C first)*
- [x] **Path A:** get `tequila-native.exe`/`tequila_native.dll` running under Wine/vkd3d with the
      Linux-made `render.pack`; reuse `linux/run.sh`. Measure FPS vs the classic runtime.
- [ ] **Path B/C:** scope the Vulkan renderer against `render.pack` + `render.pipelines`.
- [x] Decide `LARP_ENGINE` handling and the fallback-to-classic path on Linux.

#### Phase 2 — result (verified 2026-12-26, `LARP_ENGINE=native` under `gpu-run`)
The native route runs: `engine native` → `G:\native\tequila.exe` (the PC program made from the
Series X exe), 50,492 pipelines compiled, 94,309 in the cache after one pass,
`30.0 fps / 33.3 ms a frame / 19 draws per frame`, zero errors, card kind `…+blackwell+wine`.
Five Linux-only requirements were found — a Linux launcher's checks and runtime installer must
supply all of them (launch script that works: `/tmp/tequila-native-launch.sh`, copied below):

1. **Agility SDK `D3D12\D3D12Core.dll` 1.620 beside `tequila.exe`** (sha256 `70a6d47d…`, NuGet
   `microsoft.direct3d.d3d12` 1.620.2, `build/native/bin/x64/`). `apps/larp/src/native/parts.rs`
   (`put_runtime`) refuses the native route without it; Wine's vkd3d-proton `d3d12core.dll` has no
   VS_FIXEDFILEINFO and is rejected. Wine's `d3d12.dll` stubs the Agility exports, so the file is
   only for the version gate. (Or rebuild `tequila.exe` with `TEQUILA_NATIVE_D3D12=<file>`.)
2. **Stock vkd3d-proton 3.1.0 beside `native\tequila.exe`** (`d3d12.dll`, `d3d12core.dll` from
   `GE-Proton*/files/lib/wine/vkd3d-proton/x86_64-windows/`). The TuxBox prefix's
   `system32\d3d12core.dll` is a patched 3.1.0 build (`4522cc1a`, modified `dxil-spirv`) whose
   `vkCreateComputePipelines` crashes on the first compute pipeline. Launcher must ship/choose a
   stock vkd3d-proton for the native program.
3. **`WINEDLLOVERRIDES="d3d12,d3d12core,dxgi=n,b"`** — without the `dxgi` override Wine's builtin
   `dxgi.dll` hands the D3D12 swapchain to Wine's own `libvkd3d-1.dll` and crashes at the first
   present (`libvkd3d-1.dll+0x3ffd0`). DXVK's `dxgi.dll` is the one that works with vkd3d-proton.
4. **`DXVK_CONFIG="dxgi.hideNvidiaGpu = False; dxgi.hideAmdGpu = False"`** — DXVK's default hides the
   NVIDIA card behind an AMD one (`vendor ID 0x1002`); the card gate
   (`apps/larp/src/native/card.rs::find`) then skips the NVIDIA-only `asks` and reports
   `lacks Resizable BAR`, falling back to classic.
5. **`LARP_CVV=1`** (starter's card gate) and **`LARP_PC_RENDER_SHARED=1`** (native program's
   in-place-memory gate: ordinary memory stands in for the Resizable BAR / CPU-visible VRAM vkd3d
   lacks; slower reads). Also `VKD3D_FILTER_DEVICE_NAME=RTX 5060 Ti`, `LARP_ENGINE=native`, and the
   gamescope presentation shim `gamescope --backend wayland --prefer-vk-device 10de:2d04 …`.

Runtimes: the **same** Tequila runtimes (pinned sha256 in `launcher/src-tauri/src/runtimes.rs`) work
under Wine when placed in `native\` beside `tequila.exe` (the native program's "beside the program"):
`SDL3.dll` → SDL 3.4.20 pads; `fsr\` (3 DLLs, AMD FidelityFX 3.1.6) → `upscaler: FSR` +
`frame generation: FSR` (was "the engine's own 0.667"); `xess\`, `dlss\`, `streamline\`, `mfg\`
are accepted. **DLSS / Reflex / Streamline stay off under Wine** — they need the NVIDIA driver's NGX
(`_nvngx.dll` from the registry, `native/crates/tequila-pc/src/render/dlss.rs::cores`) and
`nvapi64.dll`, which neither Wine nor dxvk-nvapi provides to this renderer.

Not yet fixed (cosmetic, one-line): `native/crates/tequila-pc/src/render/card.rs::name_of` still
uses `trim_end_matches('\0')` instead of stopping at the first NUL, so the card name in the native
log keeps the vkd3d adapter-description garbage (`apps/larp/src/native/card.rs` was fixed). The
pipeline cache HEAD (`render/compiled.rs`) uses VendorId/DeviceId/driver/module bytes, not the name.

Known quirk: the pipeline-compiler child exits with code 3 *after* logging `every pipeline is
compiled … 32275 of 32275` — the starter then prints `not every pipeline was made before play`;
the cache is written and the game runs.

### Phase 3 — polish / true-native (optional, long-term)
- [ ] Vulkan renderer (Path B) or Linux-native runtime (Path C).
- [x] Fold the launcher's native-prep progress into the Linux scripts. *(headless: `tequila.exe
      native-prepare` / the program's `LARP_PC_RENDER_COMPILE` prints progress; see
      `/tmp/native-compile-next.sh`.)*

### Phase 4 — the launcher on Linux (dependency checks + runtime installation)
Goal: the Tauri launcher (`launcher/`, Tauri 2, Rust `src-tauri` + TS `src/`) runs on Linux and does
what it does on Windows: pick the game folder, check the machine, install/verify the runtimes, set
settings, launch, update. Headless CLI pieces already exist (`tequila.exe prepare-shaders`, `config`,
`native-card`, `native-prepare`).

**Status 2026-12-26 (second pass, CPU-only work):**
- **`platform/linux`** (`src/platform/linux/mod.rs`): Wine/Proton runner discovery (`TEQUILA_WINE`,
  `TEQUILA_PROTON`, newest `GE-Proton*` under Steam's `compatibilitytools.d`, `wine` in PATH),
  prefix (`TEQUILA_WINEPREFIX`, default `~/.local/share/tequila/wineprefix`), unix→Wine path mapping
  through `<prefix>/dosdevices/*` (`G:\…`, else `Z:\…`), gamescope wrap (`TEQUILA_GAMESCOPE`,
  `TEQUILA_VK_DEVICE`, `TEQUILA_GAMESCOPE_SIZE`), and `wrap()` which turns a command built for
  `tequila.exe` into `gamescope … -- wine <exe> <args, paths as G:\…>` with the renderer's env
  (`WINEPREFIX`, `WINEDLLPATH`, `PROTONPATH`, `WINEDLLOVERRIDES=d3d12,d3d12core,dxgi=n,b`,
  `DXVK_CONFIG=dxgi.hideNvidiaGpu=False;dxgi.hideAmdGpu=False`, `LARP_CVV=1`,
  `LARP_PC_RENDER_SHARED=1`). `process.rs::execute` calls it on `cfg(not(windows))` — so **Play**,
  **Prepare shaders** and the benchmark now go through Wine.
- **Host facts on Linux**: `hardware::detect()` reads `nvidia-smi` (GPU, VRAM, driver; the card
  with the most VRAM wins), falls back to `/proc/driver/nvidia` and `/sys/class/drm`, and builds the
  OS string from `/etc/os-release` + the kernel release; `config::host_ram()` reads
  `/proc/meminfo`; `pcsetup::facts()` uses them; `pcsetup::free_gb()` uses `df -Pk`.
- **Setup checks on Linux** (`run_checks` cfg-split; Windows-only pagefile / NV profile / GPU
  preference / HAGS skipped): `check_gpu`, `check_driver` (from nvidia-smi's driver version),
  `check_preset`, `check_game_files`, `check_shader_replace`, `check_memory`, `check_native`, plus
  two new ones: **`check_wine`** (runner + prefix + gamescope present) and **`check_d3d12`**
  (stock vkd3d-proton beside `native\tequila.exe`, DXVK `dxgi.dll`, and Agility
  `D3D12\D3D12Core.dll` must read 1.620 from its `VS_FIXEDFILEINFO`).
- **Runtimes on Linux**: the existing packages install into the same root (`runtime_dir(larp_exe)`) —
  the folder `tequila.exe` is in — which is what the native program's `beside()` looks at, so
  `SDL3.dll`, `fsr/`, `xess/`, `dlss/`, `streamline/`, `mfg/`, `D3D12/D3D12Core.dll` land where the
  native renderer finds them. New Linux-only runtime `vkd3d` (`runtimes.rs`,
  `install_linux_d3d`): copies stock `vkd3d-proton/x86_64-windows/{d3d12.dll,d3d12core.dll}` and
  `dxvk/x86_64-windows/dxgi.dll` from the installed Proton into `native\`.
- Two Windows-only test cases (`cmd.exe`, a `D:\` path) are gated `#[cfg(windows)]`; the Linux test
  suite is green (174 passed, 3 ignored) and 3 new tests cover the path mapping and the wrap.
- Still open: native process detection (`native::running`/`Game` on Linux), updater gating,
  `tauri.conf.json` bundle targets (deb/appimage), looking at the window in a live session, and
  the frontend's runtime list showing `vkd3d`.

#### 4.1 Platform split (`platform/`)
`src-tauri/src/platform/` has only `windows/dll_search.rs`; 31 `cfg(windows)` sites across 15 files
(`config.rs`, `process.rs`, `hardware.rs`, `runtimes.rs`, `native.rs`, `pcsetup.rs`, `updater.rs`,
`saves.rs`, `settings.rs`, `foreground.rs`, `game_state.rs`, `cpu_profile.rs`, `discord_rpc.rs`,
`main.rs`). Add `platform/linux/` (XDG paths: config `~/.config/app.tequila.launcher`, data/cache
under `~/.local/share/larp`, no `dll_search` — the program dir is the Wine install) and make each
`cfg(windows)` block a `cfg` pair.

#### 4.2 Dependency checks (`pcsetup.rs`, `hardware.rs`) — what a Linux check must verify
- [ ] **Wine runner + prefix**: a Proton/GE-Proton build (or Wine ≥ 11) with `vkd3d-proton` and
      `dxvk` modules present; a prefix with the `g:` drive mapping to the game folder.
- [ ] **vkd3d-proton is stock** (not a patched build): the native pipeline compiler crashes in
      `vkCreateComputePipelines` on a patched `d3d12core.dll` (see Phase 2 note 2) — hash/version
      check of `d3d12core.dll` used by the native program.
- [ ] **DXVK `dxgi.dll` present + overrides** (`d3d12,d3d12core,dxgi=n,b`;
      `DXVK_CONFIG=dxgi.hideNvidiaGpu=False;dxgi.hideAmdGpu=False`).
- [ ] **Vulkan**: NVIDIA proprietary driver (Mesa/AMD: unsupported by the renderer's card gate —
      shader model 6.6, enhanced barriers, mesh shaders, DXR 1.1 are checked by
      `native-card`/`tequila.exe`; `VKD3D_FILTER_DEVICE_NAME` / `DXVK_FILTER_DEVICE_NAME`), and
      `gamescope` (Wayland presentation shim for the NVIDIA swapchain bug).
- [ ] **Card gate**: run the existing `tequila.exe native-card` (with the Phase-2 env) and parse
      `card: <name>, driver <v>, programs for <kind>` vs `no card: … lacks …`; resolve
      `lacks Resizable BAR` by noting `LARP_CVV=1` + `LARP_PC_RENDER_SHARED=1`.
- [ ] **Game files**: `game_scarlett_master.exe` BLAKE3 against `KNOWN_BUILDS`
      (`b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93` for 1.0.2.1) — the existing
      check in `native.rs` `go()` already bails with the hash.
- [ ] **Disk space**: `render.pack` needs **3 GiB + 4 GiB spare** (`LARP_KEEP_MIN_FREE_MB` lowers the
      spare to 2 GiB) on the disk of `native\`; pipeline cache **3 GiB + 4 GiB spare** in the cache
      dir; the program folder 512 MiB + spare (`apps/larp/src/native.rs::room_for`).
- [ ] **Vulkan device features** the renderer needs (shader model 6.6, resource binding tier 3,
      tiled resources tier 2, mesh shaders, DXR 1.1, enhanced barriers): already queried in
      `native-card`; show its `lacks` list verbatim.

#### 4.3 Runtime installation from the launcher (`runtimes.rs` on Linux)
Reuse the existing packages and pinned sha256 (`launcher/src-tauri/src/runtimes.rs`), but install to
Linux locations instead of the Windows install dir:

- [ ] **Wine side** — into the install dir the Wine program runs from (`native\` beside
      `tequila.exe` for the native renderer, install root for the classic one): `SDL3.dll`,
      `fsr\` (3), `xess\` (4), `dlss\` (nvngx_dlss/d/r, latewarp), `streamline\` (6), `mfg\`.
      The same files the Windows side gets work unchanged under Wine (verified: FSR 3.1.6 upscaler+
      FG and SDL 3.4.20 load; DLSS/Reflex/Streamline report unsupported — grey them out on Linux
      like the launcher greys features by GPU).
- [ ] **Agility SDK** `D3D12\D3D12Core.dll` 1.620.2 beside `tequila.exe` (the existing `agility`
      package; `build/native/bin/x64/D3D12Core.dll`, sha256 `70a6d47d…`) — required by the native
      route's version gate (Phase 2 note 1).
- [ ] **vkd3d-proton + DXVK** instead of the Windows driver: either take them from the installed
      Proton/GE-Proton (`files/lib/wine/vkd3d-proton/x86_64-windows/`,
      `files/lib/wine/dxvk/x86_64-windows/`), or download DXVK/vkd3d-proton releases with pinned
      hashes; refuse a patched vkd3d-proton for the native route; install stock copies beside
      `native\tequila.exe` and rely on `WINEDLLOVERRIDES=…=n,b`.
- [ ] **Wine prefix** creation + `g:` mapping (or run through umu-launcher with `GAMEID`), and the
      `WINEDLLOVERRIDES`/`DXVK_CONFIG`/`LARP_*` env from the Phase 2 notes written into the launch
      command the launcher spawns.
- [ ] **`LARP_ENGINE`**: keep `auto` → `native`; fall back to classic when `native-card` fails.

#### 4.4 Launch + process control (`process.rs`, `foreground.rs`, `game_state.rs`)
- [ ] Spawn through the same pipeline as the working script (`/tmp/tequila-native-launch.sh`):
      `gamescope --backend wayland --prefer-vk-device 10de:2d04 -w … -h … -- wine tequila.exe run
      G:\game_scarlett_master.exe --execute`, with the env above; keep the game's log path, and the
      starter's `native-prepare` progress window (`window.rs`) is Windows UI — on Linux the progress
      is the `PROGRESS n/m …`/`step …` stdout lines (`native-prepare` on the console).
- [ ] Detect "the game is running" without `CreateToolhelp32Snapshot`/foreground Win32 calls
      (a pgrep of the wine process / a lock file); saves stay in the shared prefix data dir.
- [ ] Optionally wrap the launch in `gpu-run` when the local model server shares the GPU (this PC
      only; not part of the upstream port).

#### 4.5 Build and package
- [ ] Tauri 2 on Linux needs `webkit2gtk-4.1`/`libappindicator`/`librsvg` and a `tauri.conf.json`
      `bundle.targets` entry (`deb`, `appimage`); `launcher/src-tauri/Cargo.toml` has no
      `cfg(unix)` dependency block yet.
- [ ] The updater (`updater.rs`, 1-click install from GitHub releases) is Windows-only; gate it or
      reuse the zip-extract path.
- [ ] A headless fallback `linux/launcher.sh`-style path (what works today: `linux/run.sh`) so the
      GUI is not required to play.

## 5. Inputs / environment
- Game: `/run/media/hernan/Data/scarlett-run/` (Cyberleek Xbox Series build, **1.0.2.1** — the
  version Tequila's native mode expects; `larp-game` `KNOWN_BUILDS` has its BLAKE3).
- Runtime reference: `~/Projects/vodka-patched` (official 0.9.0 installed; runs ~40 fps via
  Wine/vkd3d). Upstream VODKA is DMCA-taken-down — no upstream fetch; local 0.9.0 source is at
  `/tmp/vodka090/vodka-src`.
- GPU: RTX 4070 + 5060 Ti (both currently full with the local LLM — any GPU run needs `gpu-run`).
- Toolchain: Rust 1.98 (workspace needs ≥1.88), `dxc` for Linux shader validation.

## 6. Open questions
1. ~~Path A vs B/C for Phase 2~~ — settled: Path A runs (Phase 2 result); B/C remain the long-term end state.
2. ~~Does the D3D12 native renderer run under vkd3d-proton?~~ — yes, with the four Linux-only
   requirements in Phase 2 result (Agility 1.620 file, stock vkd3d-proton, DXVK dxgi override, DXVK
   no-hide); mesh shaders, DXR 1.1, enhanced barriers, tiled resources tier 2 and SM 6.6 are all
   reported present by vkd3d-proton on the RTX 5060 Ti.
3. ~~`render.pipelines` needs a classic run first~~ — the native start makes it itself from a packed
   list (`native render.pipelines`, 50,492 lines, and compiled 50,492 pipelines before play).
4. Launcher on Linux: whether to port the Tauri GUI or grow a headless `tequila-linux` CLI/native
   (Phase 4) — scope is in Phase 4; the GUI port needs webkit2gtk and a `platform/linux` module.
5. Does the launcher's `Get Runtimes` on Linux install into the Wine install dir (the layout this PC
   uses now: `native\fsr`, `native\xess`, `native\SDL3.dll`, …) or into a shared per-user dir?
   (Phase 4.3 assumes beside the program, matching where `tequila-pc` looks.)