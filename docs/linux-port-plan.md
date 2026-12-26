# Linux native port — plan

Goal: build GTA VI (ProjectScarlett / Cyberleek 1.0.2.1) **natively** on this Linux PC the way
Tequila's native mode does — ahead-of-time (AOT) compile the game's shaders into `render.pack`
from the player's own files, instead of translating them at run time — and run it here.

Status of this doc: plan, written 2026-12-26 from a read of the tree. Fork:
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
- [ ] `cargo build -p larp-pack --release` (native). If it fails to link on `LoadLibraryW`, gate
      `emit/validator.rs` behind `#[cfg(windows)]` (keep `--check` working on Windows only).
- [ ] Run `make-pack` against the staged game (`/run/media/hernan/Data/scarlett-run/`, the
      Cyberleek 1.0.2.1 build) → produce `render.pack`. Confirm it matches the documented format
      (`HUSTLER2`, program counts from `MAKING_THE_PACK.md`).
- [ ] Port `--check` validation to Linux `dxc` (or leave it Windows-only for now).
- [ ] Record the pack's identity (`larp_pack::identity(card)`) and program counts.

### Phase 2 — wire the pack into a runnable game  *(decide Path A vs B/C first)*
- [ ] **Path A:** get `tequila-native.exe`/`tequila_native.dll` running under Wine/vkd3d with the
      Linux-made `render.pack`; reuse `linux/run.sh`. Measure FPS vs the classic runtime.
- [ ] **Path B/C:** scope the Vulkan renderer against `render.pack` + `render.pipelines`.
- [ ] Decide `LARP_ENGINE` handling and the fallback-to-classic path on Linux.

### Phase 3 — polish / true-native (optional, long-term)
- [ ] Vulkan renderer (Path B) or Linux-native runtime (Path C).
- [ ] Fold the launcher's native-prep progress into the Linux scripts.

## 5. Inputs / environment
- Game: `/run/media/hernan/Data/scarlett-run/` (Cyberleek Xbox Series build, **1.0.2.1** — the
  version Tequila's native mode expects; `larp-game` `KNOWN_BUILDS` has its BLAKE3).
- Runtime reference: `~/Projects/vodka-patched` (official 0.9.0 installed; runs ~40 fps via
  Wine/vkd3d). Upstream VODKA is DMCA-taken-down — no upstream fetch; local 0.9.0 source is at
  `/tmp/vodka090/vodka-src`.
- GPU: RTX 4070 + 5060 Ti (both currently full with the local LLM — any GPU run needs `gpu-run`).
- Toolchain: Rust 1.98 (workspace needs ≥1.88), `dxc` for Linux shader validation.

## 6. Open questions
1. Path A vs B/C for Phase 2 — the fundamental renderer decision.
2. Does the D3D12 native renderer actually run under vkd3d-proton, or does it need real D3D12
   hardware features vkd3d lacks (ray tracing, mesh shaders)? (Phase 2 risk.)
3. `render.pipelines` requires the game to have run once (Tequila records what the engine creates).
   On Linux that means a classic-runtime pass first to capture the list — confirm the flow.