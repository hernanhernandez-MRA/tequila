# Full Vulkan route — scout report and plan

Written 2026-12-26 (Pi), CPU-only from a read of the tree, the Path A logs and two CPU
spikes (`dxil-spirv` over `render.pack`, `vulkaninfo`). No game run, no GPU work, nothing
built. Companion to `docs/linux-port-plan.md` (Path A done; Phase 3 "true-native" is this).

Goal: **Tequila's native renderer talks Vulkan directly** instead of D3D12 → vkd3d-proton →
Vulkan. No D3D12, no Agility SDK, no DXGI/DXVK, no vkd3d-proton, no `WINEDLLOVERRIDES`.

---

## 0. Two ends of the route — decide before writing code

The game's CPU code (`game_scarlett_master.exe`) is an Xbox/Windows x86-64 PE. Today it runs
inside the PC program `tequila.exe` (the console exe with a rewritten import table) on Wine.
"Vulkan route" changes the **graphics API**; it does not by itself remove Wine.

| | What changes | Removes | Needs | Size |
|---|---|---|---|---|
| **B-W — Wine-hosted Vulkan** *(recommended first)* | `tequila-pc`'s renderer calls Vulkan (`ash` → `vulkan-1.dll` → Wine's `winevulkan`) instead of D3D12. The PE program, Win32 input/sound/window/saves/PE loading stay under Wine. | D3D12Core.dll 1.620 gate, vkd3d-proton (patched or stock), DXVK `dxgi`, `WINEDLLOVERRIDES`, `DXVK_CONFIG`, `LARP_CVV`, `LARP_PC_RENDER_SHARED`, `VKD3D_FILTER_DEVICE_NAME` | A Vulkan backend (~20k LOC) | weeks–months |
| **B-L — Linux ELF runtime** (Path C end state) | B-W **plus** replacing Wine: own PE mapper (map/relocate/TLS/unwind), Win32 shim for the 437 imports `tequila.exe` calls, `system/` rewrite (14k LOC / 43 files), `tequila-input` (34k LOC), `tequila-sound` (5k), window/panels (GDI→own bitmap; Wayland/XDG) | Wine, GE-Proton, prefix, `g:` mapping, gamescope | B-W + a Win32 compatibility layer and user32/window rewrite | much larger; separate workstream |

Both share the whole Vulkan renderer. **Plan below is the renderer; B-L is Phase V6.**

---

## 1. Baseline: what runs today (Path A, measured)

Latest full run (`/run/media/hernan/Data/tuxbox-diag/tequila-native-20261226-182704.log`,
18:27 local, under `gpu-run`, GE-Proton11-15 prefix, `WINEDLLOVERRIDES=d3d12,d3d12core,dxgi=n,b;nvapi64=n`,
`DXVK_ENABLE_NVAPI=1`, `LARP_CVV=1`, ReBAR on, `LARP_PC_RENDER_SHARED=0`):

- `engine native`, RTX 5060 Ti (LUID …3f4), 16311 MiB, `Can { model: 66, binding: 3, tiles: 4, mesh: a,
  rays: c, barriers: true, in_place: true }`, driver `35.0.19.9999`, `uses Windows GPU_UPLOAD`,
  card kind `nvidia-32+half+blackwell+wine`.
- 114,314 pipelines in the disk cache; 4-ish engine pipeline objects ("not understood: 0"); **60.0 fps,
  16.7 ms a frame, 11 draws/frame, 2705 of 14656 MiB on the card, 4315 MiB shared with it**.
- **DLSS / Ray Reconstruction / DLSS frame generation / Reflex / Streamline all came up under Wine**
  after `nvapi64=n` + `DXVK_ENABLE_NVAPI=1` (log: `SL: ready`, `DLSS: ready (C:\Windows\System32\_nvngx.dll…`,
  `frame generation: DLSS makes up to 3 pictures`, `Ray Reconstruction: to be had`, `upscaler: DLSS`).
  The only recurring error is Streamline's `RSYNC: setDynamicMFGParams failed with status 1`
  (6,515 lines) plus NVAPI profile `-104` (cosmetic).
- The five Path A blockers were all **joints of the D3D12 layer**, not the game: Agility 1.620
  version gate; patched vkd3d-proton crashing `vkCreateComputePipelines`; Wine builtin `dxgi` +
  `libvkd3d-1` at first present; DXVK reporting the card as AMD `0x1002` (card gate); no
  Resizable-BAR heap under vkd3d (solved by `LARP_CVV`/`LARP_PC_RENDER_SHARED`, now ReBAR is on so
  not needed). A Vulkan backend deletes all five at the source.

**Trade-off to accept:** DLSS, NGX Ray Reconstruction, DLSS frame generation, neural rendering and
Streamline are D3D11/D3D12-only APIs. Under a Vulkan renderer they are gone (Reflex-level pacing can
come back through `VK_NV_low_latency2`). Upscaling falls back to the engine's own TAA/scale
(`upscaler=off`, `LARP_PC_SCALE=1` — the run above already logs `the engine draws 1.000 of the
output's width and height`) and possibly FSR/XeSS **Vulkan** SDKs (to verify: AMD FidelityFX SDK ships
a Vulkan backend; Intel XeSS 2 ships a Vulkan API), or the classic route stays the place where DLSS
lives. Worth stating in the launcher/settings when the Vulkan engine is picked.

---

## 2. What the code actually is (scouted)

Two workspaces: root = classic runtime + AOT tooling (`larp-pack`, `larp-shader` 181k LOC,
`larp-gpu` 390k LOC D3D12 classic renderer); `native/` = the Windows PC program (`tequila-pc`
180k LOC in 373 files; `tequila-input` 34k; `tequila-sound` 5k; `tequila-overlay` 1.5k;
`larp-loader` 10.7k; `larp-game` 11k; forked `larp-core` 2k, `larp-formats`/`larp-deflate`/`larp-pe`).
`native/` **compiles only for Windows**: `windows` 0.62.2 is `#![cfg(windows)]`, only 116
`cfg(windows/unix)` sites in the whole workspace, none a port path. Shared crates are duplicated
between the two workspaces (`larp-formats` and `larp-deflate` identical; `larp-modman` is the only
cross-workspace dependency).

### 2.1 The renderer and its D3D12 boundary (`native/crates/tequila-pc/src/render`, 82.5k LOC / 166 files)

- **69 files (47.1k LOC, incl. 10.1k test LOC) name `windows::...::Direct3D12`/DXGI COM types.**
- **35.3k LOC never name D3D12** — the engine-facing half: `hooks.rs` (84 engine functions replaced or
  watched), `engine.rs` (engine context state), `objects.rs` (the fake console device/list/queue/fence
  objects; 45 of 160 device methods reached), `resources.rs`, `records.rs`, `pace.rs`, `frames.rs`,
  `meshtrim.rs` (DXIL signature rewriting), `pack.rs` + `bindings.rs` (`HUSTLER2`/`VSH5` readers),
  `transfer.rs` logic, `programs.rs` logic.
- **There is no backend abstraction.** Every owning module holds concrete `ID3D12*` COM fields and
  calls COM directly. The only seam is the *inverse* one: fake objects handed **to** the engine
  (`objects.rs`/`device.rs`/`libraries.rs`).
- Tests fake nothing: `testgpu.rs` (160 LOC) calls `D3D12CreateDevice` for a real device and skips
  silently if none; `d3d.rs::tests::device()` the same.

Owner map of the D3D12-facing modules (LOC, role):

| Area | Module (LOC) | D3D12/DXGI use |
|---|---|---|
| Card / device / gate | `card.rs` 575, `cvv.rs` 297, `driver.rs` 493, `driver_profile.rs`, `cardawake.rs`, `unlock.rs`, `nvidia_files.rs` | `D3D12CreateDevice` (FL 12_0), `CreateDXGIFactory2/1` + `EnumAdapterByLuid`, `CheckFeatureSupport` (OPTIONS5/7/8/12/16, SHADER_MODEL, FORMAT_SUPPORT ×4), version queries `ID3D12Device2..11`, `ID3D12Device9::ShaderCacheControl`, `ID3D12Device6::SetBackgroundProcessingMode`, `MakeResident`, `SetResidencyPriority`, `D3D12GetDebugInterface`, NVAPI CVV heaps |
| Swapchain / present | `screen.rs` 1649, `screen_over.rs`, `present.rs` 42, `hdr.rs`, `canvas.rs`, `screen_generated.rs`, `laid.rs` | `CreateSwapChainForHwnd` / `…ForComposition`, `IDXGISwapChain3/4` `Present/ResizeBuffers/GetBuffer/GetCurrentBackBufferIndex`, tearing support, `IDCompositionDesktopDevice` fallback |
| Queues / lists / fences | `submit.rs` 1406, `waits.rs` 282, `pace.rs` 410 | 8× `ID3D12CommandQueue` (5 engine + build + 2 overlap), `CreateCommandAllocator/List`, `CreateFence` (×20 sites), `Signal` ×35, `Wait` ×92, `ExecuteCommandLists` ×14, `SetEventOnMultipleFenceCompletion` |
| Memory / VA space | `space.rs` 2427, `field.rs` 365, `mapper.rs` 331, `resources.rs` 519, `buffers.rs` 610, `kept.rs` 287, `cached.rs`, `targets.rs` 181, `textures.rs` 1350, `files_card.rs` 1478 | `CreateReservedResource` (4 GiB windows, 64 KiB tiles, 47-bit span, 2 GiB step), `CreateHeap`, `CreatePlacedResource`, `CreateCommittedResource3`, `ID3D12Device13::OpenExistingHeapFromAddress1` + `MakeResident`, `UpdateTileMappings`, `GetCopyableFootprints`, `GetResourceAllocationInfo2`, `Map/Unmap` (94/11) |
| Views / descriptors | `views.rs` 2503, `records.rs` 424, `desc.rs` 68, `plan.rs` 153, `places.rs` 222, `samplers.rs` 228, `sampler_places.rs`, `rootsig.rs` 709 | 1,000,000-slot CBV/SRV/UAV heap (`TITLE = 606_782`, `SLOTS = 1_000_000`) + sampler heap, `CreateDescriptorHeap` ×24, `CopyDescriptorsSimple`, `GetCPU/GPUDescriptorHandleForHeapStart`, `CreateShaderResourceView` ×18 / UAV ×13 / RTV ×9 / DSV ×5 / sampler, `CreateRootSignature` ×16, space1/space2 tables (words/shifts/strides t252–255), root constants (≤64 words → 32-bit constants else CBV), static samplers from VSH5, `D3D12SerializeVersionedRootSignature` (stubbed to a 4-byte blob in `libraries.rs`) |
| Pipelines / PSO cache | `pipelines.rs` 2704, `created.rs` 393, `compiled.rs` 392, `prepare.rs` 892, `ahead.rs` 797, `trial.rs` 250, `programs.rs` 329, `meshtrim.rs` 1755 | PSO stream (`D3D12_PIPELINE_STATE_STREAM_DESC` subobjects, `SUBOBJECT_TYPE_MS` mesh stage), `CreateComputePipelineState` ×14, `CreateGraphicsPipelineState` ×2, `CreatePipelineState` 2, `ID3D12PipelineLibrary1` `LoadPipeline`/`GetCachedBlob`, mesh trimming; disk cache `pipelines/pc/{pipelines.bin,pipelines.list,drawn.bin,created.bin,ready-<n>.bin,places.bin}` (111k+ pipelines in list, 99,168 measured; 114,314 now) |
| Barriers | `layouts.rs` 1267, `waits.rs`, `barriers_cost.rs` 383 | enhanced barriers: `D3D12_GLOBAL_BARRIER` (waits.rs 160–209) and `D3D12_TEXTURE_BARRIER` (layouts.rs 257–293); COMMON at both ends of every list; `WriteBufferImmediate` probe |
| Rays | `rays.rs` 859, `structures.rs` 696, `hooks_rays.rs` | **DXR 1.1 ray query only — no state objects, no RT PSOs, no `DispatchRays`**. `GetRaytracingAccelerationStructurePrebuildInfo`, `BuildRaytracingAccelerationStructure`, `CopyRaytracingAccelerationStructure` (compaction), `RAYTRACING_ACCELERATION_STRUCTURE` resource state, `RAY_QUERY` in shaders; 15 engine hooks; `shaders/rays.hlsl` (ours) expands the console's packed geometry and cleans instance lists on the GPU; 13 programs read the AS address (`Source::Address`) |
| Indirect | `recorder.rs` 2867 | 4 signatures: DRAW (16 B), DRAW_INDEXED (20 B), DISPATCH (12 B), DISPATCH_MESH (12 B) — **one argument each, no embedded root constants**; `ExecuteIndirect` ×4 |
| Queries / clocks | `clock.rs`, `work.rs`, `listing.rs` | timestamp + `PIPELINE_STATISTICS1` query heaps, `GetTimestampFrequency`, `BeginQuery`/`EndQuery`/`ResolveQueryData` |
| NVIDIA / upscalers | `dlss.rs` 1401, `dlssg.rs`, `neural.rs` 1128, `neural_direct.rs`, `streamline.rs` 1676, `reflex.rs`, `fsr.rs`, `fsrfg.rs`, `xess.rs`, `xefg.rs`, `sharpen.rs`, `warp.rs` 914, `warp/` | `nvngx_*`, `sl.*`, `nvapi64`, FSR/XeSS DLLs with D3D12 command lists; own HLSL programs in the present/upscale chain |

Hash and identity: program id = first 8 bytes of BLAKE3 of the console container (u64, big-endian read,
stored little-endian); pack entry 56 B sorted by (hash, stage, form); code = DXIL SM6.6 container.

### 2.2 `render.pack` as it is on disk (measured this session)

`/run/media/hernan/Data/scarlett-run/native/render.pack` — 1.087 GB, `HUSTLER2`, **38,269 programs**,
code 1.065 GB (1.2 KB–476 KB each):

| stage | count | | form | count |
|---|---|---|---|---|
| 2 pixel | 12,165 | | 0 usual | 37,773 |
| 0 pixel with quad mask | 12,156 | | 2 joined half | 326 |
| 4 mesh | 8,918 | | 82 title's own (shaders/replace) | 149 |
| 3 compute | 2,838 | | 81 raw shadows | 11 |
| 1 vertex | 2,192 | | 80 raw reflections / 83 native mesh | 5 / 5 |

`render.pipelines` 62 MB (`VICPSOS1`, 99,168 pipeline forms). The engine makes ~84k pipelines at
start, draws with a few thousand; `drawn.bin` + `often.bin` (3,808 names) drive the ahead-compile.

### 2.3 Non-renderer Windows surface (for Phase V6 only)

`tequila.exe` is the game's own PE with an appended `.pcdata`/`.pctext`: new import table (437 of 587
original imports + `tequila_native.dll`), TLS index 0 kept, no game byte moved; `tequila_start` is a
naked asm entry, mimalloc; SEH (`RtlAddFunctionTable`), `VirtualAlloc`/`VirtualProtect`/mapping,
Win32 window (CreateWindowExW, PeekMessage), GDI panels, XInput/RawInput/HID (34k LOC), WASAPI mixing
(5k), registry bits, `LoadLibrary`/`GetProcAddress` for NVAPI/NGX/FSR/XeSS. `system/mod.rs:143-160`
is the service table = the porting checklist if B-L is ever attempted.

---

## 3. Hardware and driver capability (verified via `vulkaninfo`, CPU-only)

Lenovo RTX 5060 Ti (deviceID `0x2d04`, UUID above), NVIDIA driver 621.73.04 / API **1.4.368**, and
the 4070 (0x2786) the same. Everything the card gate asks for has a direct Vulkan counterpart:

| D3D12 ask (`Can {…}`) | Vulkan truth on this card |
|---|---|
| `model: 66` (SM 6.6) | DXIL is translated before SPIR-V is built; nothing to ask. Capability report should say what our translator handles |
| `binding: 3` (1M views) | `maxPerStageDescriptorUpdateAfterBind* = 1,048,576` each; `maxUpdateAfterBindDescriptorsInAllPools = 4G-1`; `maxPerStageResources = 4G-1`; `maxBoundDescriptorSets = 32`; `VK_EXT_descriptor_indexing`, `VK_EXT_descriptor_buffer`, `VK_KHR_push_descriptor`, `VK_EXT_robustness2` (null descriptors) present |
| root signature (64 DWORD = 256 B) | `maxPushConstantsSize = 256` (exact match) |
| `tiles: 4` (tiled resources) | `sparseResidencyBuffer/Image2D/Aliased = true`; `sparseAddressSpaceSize = maxBufferSize = 1 TiB`; `maxMemoryAllocationSize = 2^64-1`; `bufferImageGranularity = 1 KiB` |
| `mesh: a` | `VK_EXT_mesh_shader` (+ `VK_NV_mesh_shader`) |
| `rays: c` (DXR 1.1, ray query) | `VK_KHR_ray_query`, `VK_KHR_acceleration_structure`, `VK_KHR_ray_tracing_pipeline`, `VK_NV_ray_tracing`, `VK_KHR_deferred_host_operations` |
| `barriers: true` (enhanced barriers) | `VK_KHR_synchronization2` (and `VK_KHR_maintenance5/7/8`) |
| `in_place: true` (GPU_UPLOAD / ReBAR) | memory type 4 = `DEVICE_LOCAL│HOST_VISIBLE│HOST_COHERENT` in heap 0 (15.93 GiB) — a real writable-BAR heap; plus `VK_EXT_external_memory_host` (import the title's own memory zero-copy) and `VK_EXT_map_memory_placed` |
| swapchain | `VK_KHR_swapchain` (+ `VK_EXT_swapchain_maintenance1`, `VK_KHR_present_id`/`present_wait`/`2`, `VK_EXT_hdr_metadata`, `VK_EXT_swapchain_colorspace`, `VK_KHR_incremental_present`); Steam's fossilize/overlay layers and `VK_LAYER_FROG_gamescope_wsi_x86_64` installed |
| other | `VK_KHR_dynamic_rendering`(+ local_read), `VK_EXT_extended_dynamic_state3`, `VK_EXT_vertex_input_dynamic_state`, `VK_EXT_conditional_rendering`, `VK_KHR_timeline_semaphore`, `VK_KHR_draw_indirect_count`, `VK_EXT_calibrated_timestamps`, `VK_EXT_host_query_reset`, `VK_NV_low_latency2`, `VK_EXT_shader_module_identifier`, `VK_EXT_pipeline_creation_cache_control` |

Wine side: GE-Proton11-15 ships `vulkan-1.dll`, `winevulkan.dll` (PE) and `winevulkan.so` (unix), so
a PE program can call Vulkan directly under Wine; `ash` can load `vulkan-1.dll` dynamically
(`ash::Entry::load()`), no import lib needed when building on winserver.

---

## 4. Shader path spike (`dxil-spirv`, CPU only)

`/home/hernan/scratch/dxil-spirv/build/dxil-spirv` is **v2.76.0**, the exact API version the local
vkd3d-proton 3.1.0 tree (`~/scratch/vkd3d-3.1.0/subprojects/dxil-spirv`, `libs/vkd3d-shader/dxil.c`)
links against. It is MIT (`dxil_spirv_c.h` = stable C API, 1174 lines).

- Sampled 228 programs across all (stage, form) classes: **213/228 convert in CLI defaults**
  (`ok/fail 213/15`), mean **13 ms** per program single-thread, SPIR-V mean **97 KB** (20.6 MB for
  the sample → ~3.7 GB if all 38k were materialised; cache what is used).
- **Settled 2026-12-27: the whole pack converts on dxil-spirv master `5544e408` — 38,269 / 38,269,
  zero failures, 197 s (§10).** The old build (`8b48f0e0` of 2026-10-26 + local patches) failed 1,112 of
  them, all in the legacy CFG structurizer, which upstream replaced. Build master: bump the
  `third_party/` submodules (SPIRV-Headers/-Tools/-Cross) or it does not compile.
- Failures: huge compute programs (128–253 KB DXIL) segfault (`rc -11`) and joined-half pixel/mesh
  (form 2) hit the structurizer ("Failed to find a common merge point"). **All but one failing hash
  are in the engine's own `created.bin`/`render.pipelines` and were compiled successfully in the real
  vkd3d-proton run.** *First hypothesis (option parity with `dxil.c`) was tested on 2026-12-27 and is
  wrong — see §10: the failures are all the **CFG structurizer**, which upstream replaced in Nov/Dec
  2026; there is no option that reaches it.* Full-pack numbers are in §9.
- Conclusion: **do not write a DXIL→SPIR-V converter**; embed dxil-spirv through its C API
  (a tiny `cc` shim crate calling `dxil_spv_*`, or `bindgen`), replicating vkd3d-proton's option setup
  (see `dxil.c:700-1480`) and its `dxil_srv_remap`/binding callback. This is also what the production
  vkd3d-proton run proved on all 114,314 pipelines of this very game.
- Not needed: DXC (only used at build time for `shaders/replace` + `shaders/native`, already DXIL in
  the pack); `--check` validator (Windows dxil.dll) stays out.

---

## 5. Design of the Vulkan backend

Keep the renderer's module structure and vocabulary (`Space`, `Views`, `Records`, `Plan`, `Layouts`,
`Pipelines`, `Submission`, `Ends`) and replace each module's COM calls with a thin Vulkan layer
(`tequila-vk` crate over `ash` + a few modules in `tequila-pc/src/render/vk/`). **Do not build a
general D3D12 API emulator** — the only client is this renderer and its own ABI (VSH5 plan) is known.
Concept mapping:

### 5.1 Device, queues, card gate
- Enumerate `VkPhysicalDevice`s; pick the first with the needed extensions/features (device-name env
  `TEQUILA_VK_DEVICE=RTX 5060 Ti` or index; hidden older name `VKD3D_FILTER_DEVICE_NAME` retired).
  Gate = same shape as `card.rs`: `Can { model, binding, tiles, mesh, rays, barriers, in_place }`
  computed from Vulkan limits (`binding`: 1M update-after-bind per type; `tiles`: sparse residency;
  `mesh`: EXT_mesh_shader; `rays`: ray_query + AS build; `barriers`: sync2; `in_place`: memory type
  DEVICE_LOCAL│HOST_VISIBLE of >256 MiB, else `SHARED` mode). `tequila.exe native-card` and the
  launcher's `check_d3d12` become Vulkan checks; `check_d3d12`'s Agility/vkd3d-proton/DXVK rules go.
- Queues: one family with ≥6 queues (engine graphics + build + overlap + present) and one compute
  family (≥4) — NVIDIA exposes multiple queues per family; `VkDeviceQueueCreateInfo` with priorities.
  `submit.rs`'s 8 queues map to 1 graphics-role queue set + compute queues; D3D12 "DIRECT vs COMPUTE"
  queue type switch (`async_compute`) → Vulkan queue family (graphics vs compute family) per engine
  queue, exactly as now.
- Replace `device.rs`'s COM `IID` probing with one `VkDevice` + feature struct; `libraries.rs`'s fake
  `D3D12SerializeVersionedRootSignature` disappears (we build the `Plan`/layout ourselves).

### 5.2 Memory and the card's address space (`space.rs` stays, its primitives change)
- **Card VA = real Vulkan device address.** vkd3d-proton does the same: `resource->va =
  vkGetBufferDeviceAddress` (`resource.c:4937/10906`) and a 47-bit VA tree only to find the resource
  behind an address (`va_map.c`). Our `Space` already keeps its own 47-bit window scheme (4 GiB
  reserved buffers every 2 GiB, 64 KiB granules, 2 GiB short mirror, 12-byte windows); the backing
  primitives become:
  - reserved 4 GiB windows → `VkBuffer` with `VK_BUFFER_CREATE_SPARSE_BINDING_BIT│SPARSE_RESIDENCY_BIT`
    (`maxBufferSize` 1 TiB, `sparseAddressSpaceSize` 1 TiB) and `vkQueueBindSparse` for the 64 KiB
    granule binds (`bufferImageGranularity` is 1 KiB; vkd3d-proton pads sparse buffers to 64 KiB and
    has been doing this on this card under vkd3d for the last runs). Fallback if sparse 64 KiB binds
    prove awkward on NVIDIA: one big buffer per window with suballocated ranges (renderer's
    `Space::hold`/granule allocator already never moves memory under a VA).
  - 4 MiB card heaps → `vkAllocateMemory` chunks (suballocate from larger arenas, offsets 64 KiB
    aligned) — `Space`'s allocator logic is untouched.
  - `in_place` memory (`show`/`OpenExistingHeapFromAddress1`): two options, both available —
    (1) allocate the engine's memory as a host-visible device-local `VkDeviceMemory` (type 4) mapped
    via `vkMapMemory`, or (2) import the title's own pages with `VK_EXT_external_memory_host`
    (the exact thing vkd3d-proton does under Wine, `memory.c:1229 vkd3d_import_host_memory` →
    `OpenExistingHeapFromAddress1`, `device.c:7553`). `LARP_PC_RENDER_SHARED` becomes "no type 4 or
    user asked: host-visible system memory + device reads over PCIe" — same semantics, no CVV/NVAPI
    probing (`cvv.rs` deleted; `driver_profile.rs`/`driver.rs` D3D12 cache calls deleted).
  - 64 KiB tiled field for ray structures (`field.rs`): same sparse/placed mechanism, AS buffer
    alignment comes from `vkGetAccelerationStructureBuildSizesInfoKHR`.
  - textures (`textures.rs`, `files_card.rs`): `VkImage` + `VkDeviceMemory`, depth "twins" unchanged;
    format/`FORMAT_SUPPORT` checks → `vkGetPhysicalDeviceFormatProperties2` (same feature flags:
    `VK_FORMAT_FEATURE_*_ATTACHMENT_BIT`, transfer, storage).
- Device loss (`GetDeviceRemovedReason`, crash.rs): `VkResult::ERROR_DEVICE_LOST` +
  `VK_EXT_device_fault` if present (not in list above — check; otherwise same handling minus the
  D3D12 DRED breadcrumbs; our own "marker in front of every draw" can be a debug label or
  `vkCmdWriteBufferMarker2AMD`? not on NVIDIA — use a small timestamp/query sid or just keep host-side
  record of the last recorded command per list).

### 5.3 Views, descriptors, the binding plan (`views.rs`, `rootsig.rs`, `plan.rs`)
The D3D12 model here is already renderer-owned: 1,000,000 slots, slot number == opt-in index,
words in tables are slot or short-address (bit 31), raw shifts in bits 28/29, `t252..255` system
views, 27 static samplers in a fixed order. Vulkan equivalent:

- **Descriptor arrays, one per type**, in 2–3 descriptor sets, each binding a runtime array of
  1,048,576 entries with `UPDATE_AFTER_BIND│PARTIALLY_BOUND`: sampled images, storage images,
  samplers, uniform buffers (CBV at table entries), storage texel buffers (raw/structured buffer
  SRVs at table entries); `VK_EXT_descriptor_buffer` is present and is the best fit for
  materialising only written slots (one buffer per type, `vkGetDescriptor*` offsets, host writes via
  mapped memory). `views.rs`'s `CopyDescriptorsSimple` (engine record → GPU descriptor) becomes a
  32-byte copy/`vkUpdateDescriptorSets` at the same slot number; null slot 606,782 = null descriptor
  (robustness2 `nullDescriptor`; 0 0 0 0 reads).
- **Raw buffers, constants by address, root views** (space1 `b/t/u`, `b128..`, `t128..`,
  `Source::Address`, `SystemViews`): **buffer device address** loads/stores — dxil-spirv turns
  D3D12 root descriptors/raw SRVs into `PhysicalStorageBuffer` accesses (`VK_KHR_buffer_device_address`
  + `VK_EXT_robustness2` for OOB); the renderer already emits a real 64-bit address for these. The
  short (<2 GiB) mirror and `LARP_CBV_PAD` copies stay as they are (they manufacture valid addresses
  for the shader; our device addresses just have to be usable — BDA addresses are 48-bit and can be
  had below 2 GiB only by luck, so **the short mirror becomes a renderer-owned small buffer range**:
  `Space` already allocates its window at a chosen offset; instead of relying on the driver to put a
  buffer low, allocate a dedicated "short region" VkDeviceMemory/buffer and emit its BDA as the
  short address. Design detail to settle in V1).
- **Root signature plan (`rootsig.rs`) → our own `VkPipelineLayout`**: one layout per unique binding
  plan (plan digest as key), built directly from `bindings.rs`/`VSH5`:
  - root constants/words (`b0` ≤ 256 B) → push constant block (256 B = D3D12's 64 DWORD, exact);
  - root descriptor addresses + per-draw table offsets → push constants (8 B each) where they fit,
    else a per-draw "root block" in a ring (one BDA in push constants); the current plan caps at 64
    words (compute) / 36 (pixel) / 28 (vertex, mesh) — choose the split (words vs addresses) in the
    same planner `rootsig.rs` already runs, now emitting our layout + a push-constant template;
  - static samplers (VSH5 registers, 27 of them in fixed order) → immutable `VkSampler` array in the
    pipeline layout (this also removes the NVIDIA sampler-table trap `sampler_places.rs` guards);
  - descriptor-array sets use `VK_DESCRIPTOR_SET_LAYOUT_CREATE_UPDATE_AFTER_BIND_POOL_BIT` + no
    dynamic offset; tables' word → slot semantics stay shader-side: dxil-spirv `--bindless` mode emits
    indexed loads into the arrays (`t2.t…` → `sampler2D tex[slot]`), raw shifts → typed-buffer offset
    arithmetic (`--bindless-typed-buffer-offsets`/`--bindless-offset-buffer-layout`), as vkd3d-proton
    configures it (`dxil.c`).
- Samplers: `samplers.rs`'s 16-byte records become `VkSampler`s cached by key; `sampler_places.rs`'s
  27-name order stays as a cache-key concern only.

### 5.4 Pipelines, PSO cache, prepare (`pipelines.rs`, `compiled.rs`, `prepare.rs`, `ahead.rs`)
- `created.rs` already parses the engine's `D3D12_PIPELINE_STATE_STREAM` subobjects into a `Pipeline`
  description (stages/hashes/forms, blend, rasterizer, depth-stencil, RT formats, sample count,
  topology, mesh/amplification flags). `pipelines.rs` stops building a D3D12 stream and builds
  `VkGraphicsPipelineCreateInfo`/`VkComputePipelineCreateInfo`:
  - dynamic rendering (`VK_KHR_dynamic_rendering`): color/depth-stencil formats from the PSO, no
    `VkRenderPass` (the engine binds targets per draw; D3D12 has no render passes either);
  - vertex input from `desc.rs`/draw state (the engine supplies the vertex buffer and layout; the DXIL
    input signature gives locations/scalars — `meshtrim.rs` already parses DXIL signature chunks);
  - mesh: `VK_EXT_mesh_shader` graphics pipeline (mesh + fragment; no amplification/task, matching
    `rootsig.rs` denial); `DXIL_SPV_STAGE_MESH` via dxil-spirv; mesh-out location/component must match
    the pixel shader's input: both come from DXIL signatures, `meshtrim.rs` already trims outputs the
    pixel program does not read;
  - depth/stencil, blend (incl. dual-source? D3D12 `DualSourceBlending` — `dxil.c` has that option),
    `OMSetBlendFactor/StencilRef/DepthBounds` via `VK_EXT_extended_dynamic_state3` dynamic state;
    viewport/scissor dynamic; topology (`IASetPrimitiveTopology`) as dynamic state
    (`VK_DYNAMIC_STATE_PRIMITIVE_TOPOLOGY` or per-pipeline static as today);
  - graphics pipelines with no vertex stage (full-screen triangle present passes use a VS) fine.
- Shader modules: DXIL → SPIR-V via dxil-spirv (option setup copied from vkd3d-proton's `dxil.c`
  + `dxil_srv_remap`; see §4); cache SPIR-V by (program hash, form, plan digest, dxil-spirv version).
  Forms 0/2/3/80–83 keep their meaning (`pack.rs`, `joined.rs`, `meshtrim.rs` untouched); forms 80/81
  (raw reflections/shadows) and 82 (engine's own programs) translate the same way.
- **PSO cache**: `VkPipelineCache` blob persisted to `pipelines/pc/vk/pipelines.bin` (+ a small
  per-pipeline key→offset list if a partial merge is wanted; the Vulkan cache is a single blob that
  can be merged with `vkMergePipelineCaches`). Key the blob by card UUID + driver version + pack
  identity + plan digest (what `compiled.rs` does with D3D12 blob + Direct3D build). `prepare.rs`'s
  two-process dance and the "Windows' half" (`D3DSCache`, `finished.rs`, `trial.rs`'s library
  experiments) **disappears** — one process, one blob. `ahead.rs`/`drawn.bin`/`often.bin` logic
  carries over to order compile work. `VK_EXT_pipeline_creation_cache_control` gives early-out for
  cached pipelines.
- Struct/ABI note: SPIR-V from dxil-spirv encodes the DXIL layout rules it already handles (CBV
  `LayoutRule`, structured buffers, `VSH5` bindings) — proven by vkd3d-proton. Trace pipeline creation
  cost on this driver before scaling to 50k (see V3).

### 5.5 Barriers and synchronization (`layouts.rs`, `waits.rs`, `submit.rs`)
- Images stay in one layout (D3D12 "COMMON"); in Vulkan use `VK_IMAGE_LAYOUT_GENERAL` for every
  renderer texture/buffer image and express D3D12 enhanced barriers as `vkCmdPipelineBarrier2`
  (`VkDependencyInfo`): global barriers → `VkMemoryBarrier2` with stage/access masks derived from
  the same usage sets `layouts.rs::uses` already computes; texture barriers → `VkImageMemoryBarrier2`
  with same layout old/new and stage/access from the use names. The "barriers_cost" lesson (2.6 µs
  "anything by anybody" vs 0.5 µs named uses) maps to precise stage/access masks (sync2 has the same
  granularity D3D12's SYNC/USAGE enums were designed around; they were 1:1).
- Queues/fences: timeline `VkSemaphore` per queue → D3D12 fence values (`Signal`/`Wait` 35/92 sites
  become `vkQueueSubmit2` signal/wait pairs + a host-side wait for the engine's word semantics:
  `GetCompletedValue` → `vkGetSemaphoreCounterValue`, `SetEventOnCompletion` → wait on the timeline
  on a small helper thread/poll, or `vkWaitSemaphores` if allowed to block; the engine's Word-write
  model `WriteBufferImmediate` → a 4-byte `vkCmdFillBuffer` write or a tiny marker shader; mixed with
  the engine's own CPU reads). `SetEventOnMultipleFenceCompletion` → wait several timelines.
- `Submission::go`'s batching (5 calls a frame) = `vkQueueSubmit2` with several `VkCommandBufferSubmitInfo`s.
- Command buffers: `VkCommandPool` per recorder (one per engine context, 11), `vkResetCommandPool`;
  secondary command buffers not needed (D3D12 lists are independent; we submit one primary per list).
  D3D12's implicit "list begins with what it needs" → we own state tracking (recorder.rs comparisons
  already exist; add dynamic state + descriptor-set binding state).

### 5.6 Transfers, queries, indirect (`transfer.rs`, `clock.rs`/`work.rs`, `recorder.rs`)
- Copies/clears: `vkCmdCopyBuffer2`/`vkCmdCopyBufferToImage2`/`vkCmdBlitImage`/`vkCmdFillBuffer`/
  `vkCmdClearColorImage` etc.; `CopyTextureRegion` with compressed formats/box → `VkBufferImageCopy2`;
  `GetCopyableFootprints` → our own footprint computation (Vulkan has no std layout helper: compute
  from `vkGetImageSubresourceLayout` for linear `VkImage` creation info or our format table
  `formats.rs`); `formats.rs` already has a format table.
- Queries: `vkCmdWriteTimestamp2`/`vkCmdWriteTimestamp`, `VK_QUERY_TYPE_TIMESTAMP` and
  `VK_QUERY_TYPE_PIPELINE_STATISTICS` pools (`vkGetQueryPoolResults`, `hostQueryReset`); D3D12
  `PIPELINE_STATISTICS1` has fields Vulkan lacks (IA/VS/GS/HS/DS/PS/CS/Mesh/AS invocations + CS
  primitives; Vulkan has `VK_QUERY_PIPELINE_STATISTIC_*` for VS/TS/GS/AS/…_INVOCATIONS and
  CLIPPING/…_PRIMITIVES — map what exists, zero the rest; `work.rs`/`listing.rs` consumers of exact
  fields must be checked); timestamp frequency = 1/`timestampPeriod` (ns) vs D3D12 ticks.
- Indirect: the 4 command signatures are single-argument, strides 16/20/12/12 = exactly Vulkan's
  `VkDrawIndirectCommand`, `VkDrawIndexedIndirectCommand`, `VkDispatchIndirectCommand`,
  `VkDrawMeshTasksIndirectCommandEXT` → `vkCmdDrawIndirect`/`vkCmdDrawIndexedIndirect`/
  `vkCmdDispatchIndirect`/`vkCmdDrawMeshTasksIndirectEXT` (with `VK_KHR_draw_indirect_count` if a
  count buffer appears — today `ExecuteIndirect(max)` only). No root-constant patching needed.
- `WriteBufferImmediate` probe in `layouts.rs`: a 4-byte `vkCmdFillBuffer` + `vkCmdWriteTimestamp`-like
  marker; the probe reads the word back. (Vulkan has no "write value at address" command; fill is the
  cheapest equivalent.)

### 5.7 Ray structures (`rays.rs`, `structures.rs`, `field.rs`, `shaders/rays.hlsl`)
- DXR 1.1 ray-query only → `VK_KHR_ray_query` + `VK_KHR_acceleration_structure`; shaders declare
  `rayQueryEXT` in SPIR-V via dxil-spirv; DXIL `RayQuery` operations map directly.
- BLAS/TLAS memory: `vkGetAccelerationStructureBuildSizesInfoKHR` (replaces
  `GetRaytracingAccelerationStructurePrebuildInfo`), memory from `Space` (sparse field for the 64 KiB
  tiled buffer), `vkCmdBuildAccelerationStructuresKHR` (replaces `BuildRaytracingAccelerationStructure`),
  compaction via `vkCmdCopyAccelerationStructureKHR` (or skip compaction first: `structures.rs` does a
  postbuild compacted-size pass; Vulkan supports it the same way with
  `VK_COPY_ACCELERATION_STRUCTURE_MODE_COMPACT_KHR`), device addresses via
  `vkGetAccelerationStructureDeviceAddressKHR`.
- Geometry input: our own `rays.hlsl` unpacks the console's packed geometry on the GPU (unchanged
  SPIR-V path); the built AS is attached as `VkAccelerationStructureKHR` in a descriptor
  (`VK_DESCRIPTOR_TYPE_ACCELERATION_STRUCTURE_KHR`) for ray query — the renderer's `t248..251`
  "structures for rays" root views become a small descriptor set/array indexed by a push constant
  (they are root views, not heap slots: a dedicated descriptor set slot per root AS param, updated
  per draw or via a per-draw descriptor ring, because Vulkan needs a handle not an address). One
  clean way: AS descriptors are added to the same 1M typed array (an "AS slot" = the structure's
  record slot; `Source::Address` programs keep the 64-bit device address for identity compares).
- Instances: `D3D12_RAYTRACING_INSTANCE_DESC` is 64 bytes; `VkAccelerationStructureInstanceKHR` is 64
  bytes with a different top word (sbt offsets / instanceCustomIndex packing). Our `rays.hlsl` writes
  instance records from the engine's data — compile it with the Vulkan field layout when building the
  pack for Vulkan (form/plan-keyed), or patch the top word in the cleanup compute it already runs
  (`instance list cleaning` exists in rays.rs). No SBT (ray query only) → sbt offets zero.
- Compaction/copies/build queue: `Submission`'s dedicated build queue → a Vulkan compute/graphics queue
  (AS builds can run on any queue supporting the op; builds during graphics list end (T4_P78) use a
  compute-family queue as now).

### 5.8 Present, swapchain, HDR (`screen.rs`, `screen_over.rs`, `present.rs`, `hdr.rs`, `canvas.rs`)
- `VkSwapchainKHR` from `VkSurfaceKHR` created on Wine's X11 window (winevulkan `VK_KHR_xlib_surface`
  on the `HWND`, or `VK_KHR_wayland_surface` if Wine's Wayland driver is active — decide in V4;
  gamescope can stay as the presentation shim/consumer or be dropped; `VK_EXT_swapchain_maintenance1`
  + `present_id/present_wait` replace DXGI's frame-latency waitable and `Present(interval,…)`;
  tearing → `VK_PRESENT_MODE_IMMEDIATE_KHR` with `VK_KHR_swapchain` + `VK_EXT_surface_maintenance1`
  present scaling / `VK_EXT_swapchain_colorspace` for HDR10 PQ; `VK_EXT_hdr_metadata` for luminance).
- The present triangle (`screen.hlsl` + panels overlay) becomes a Vulkan graphics pipeline with push
  constants; engine picture textures sampled into the swapchain image; three swapchain images
  (`LARP_SWAP_BUFFERS`), acquire/release semaphores, present-queue separation (`LARP_PRESENT_QUEUE`)
  stays as queue choice. `screen_over.rs`'s DirectComposition fallback disappears.
- Overlay panels: CPU bitmap painted by Win32 GDI (unchanged under Wine; B-L would paint via
  font rasteriser) uploaded to a `VkImage` per panel change (`VK_MEMORY_PROPERTY_HOST_VISIBLE` staging).

### 5.9 Upscalers / NVIDIA features
Dropped under Vulkan (they are D3D11/D3D12 command-list APIs): DLSS (`dlss.rs`), DLSS frame
generation (`dlssg.rs`), NGX Ray Reconstruction (`rr.rs`/`neural*.rs`), DLSS NR, Streamline
(`streamline.rs`), NVAPI hooks, `warp.rs`'s NGX backend (`warp/own.rs` is our HLSL — keep as an
optional screen-space warp), `xefg`/`fsrfg`/`xess`/`fsr` D3D12 wrappers. Replacements: engine native
scale (`LARP_PC_SCALE=1`, `upscaler=off`), engine own denoisers (`LARP_TITLE_DENOISERS`), and later
FSR/XeSS *Vulkan* SDK integrations if their Linux/Vulkan runtime exists (verify before promising;
on this PC FSR 3.1.6 via D3D12 DLLs is already proved only for the Wine/vkd3d route).
Reflex via `VK_NV_low_latency2` (already advertised by the Linux driver). The present/upscale HLSL
shaders of ours (`shaders/screen.hlsl`, `sharpen.hlsl`, `warp_own.hlsl`, `estimate.hlsl`, …) compile
with the same DXIL → dxil-spirv path.

---

## 6. Where the code goes

- New crate `native/crates/tequila-vk` (no_std-free, `ash` + `raw-window-handle` optional):
  instance/device/queue creation, capability report (`Can`), swapchain, `VkPipelineCache`,
  descriptor sets/pools, sparse memory helpers, command buffer wrapper, AS helpers, plus the
  `dxil-spirv` FFI module (small `cc` build of a C shim against `dxil_spirv_c.h`; the library can be
  linked statically as built by `cmake` in `~/scratch/dxil-spirv/build`, or vendored under
  `native/third-party/dxil-spirv` with its MIT license note; `ATTRIBUTION.md` update).
  **Started 2026-12-27 (see §10): `can` (the gate, 10 CPU tests), `card` (enumerate/naming/choose,
  `vk-card` binary), `dxil` (feature `dxil`, linked against a built `libdxil-spirv-c-shared`, `make-spv`
  binary).** `ash 0.38` (headers stop at Vulkan 1.3, cards report 1.4 fine), loaded at run time so Wine
  needs no import library. The crate has no Windows type in it on purpose: it builds and tests on Linux.
- `native/crates/tequila-pc/src/render/`: `vk/` submodule for backend glue; rewrite in place the
  modules in §5 (`card.rs` → gate; `views.rs`, `rootsig.rs`, `space.rs`, `mapper.rs`, `textures.rs`,
  `targets.rs`, `buffers.rs`, `kept.rs`, `cached.rs`, `field.rs`, `submit.rs`, `waits.rs`,
  `layouts.rs`, `recorder.rs`, `pipelines.rs`, `created.rs`, `compiled.rs`, `prepare.rs`, `ahead.rs`,
  `trial.rs`, `programs.rs`, `pack.rs`, `screen.rs`, `present.rs`, `hdr.rs`, `rays.rs`,
  `structures.rs`, `clock.rs`, `work.rs`, `listing.rs`); delete `cvv.rs`, `driver_profile.rs`,
  `driver.rs`, `unlock.rs`, `nvidia_files.rs`, `guard.rs` (or keep as no-ops), `screen_over.rs`,
  `libraries.rs` serialization fake, the NGX/DLSS/Streamline modules (feature-gate off).
  `testgpu.rs` → a Vulkan headless test device (create VkDevice + a dummy format set; tests run on
  the 5060 Ti under `gpu-run`; keep CPU tests pure).
- `native/apps/game`, `apps/larp/src/native/{card,parts,making}.rs`: drop Agility `D3D12Core.dll`
  1.620 and stock vkd3d-proton requirements (the parts staging still ships `tequila_native.dll`,
  `tequila-native.exe`, `render.pack`, `render.pipelines`); `native-card` prints the Vulkan `Can`.
- Launcher: `platform/linux/mod.rs::wrap` drops `WINEDLLOVERRIDES`, `DXVK_CONFIG`,
  `LARP_CVV`, `LARP_PC_RENDER_SHARED`; `check_d3d12`/`check_wine` become `check_vulkan`
  (loader, `vulkan-1.dll` through Wine, ICD, device name/version, extensions list);
  `install_linux_d3d`/`vkd3d` runtime no longer needed for the Vulkan engine (classic route still
  needs them).
- `linux/tequila-steam.sh`: same env minus the D3D12/vkd3d/DXVK overrides, keeps prefix/gamescope/
  `gpu-run`/cleanup.
- `docs/linux-port-plan.md` Phase 3/4 cross-reference this doc.

---

## 7. Milestones

Each milestone ends with a CPU-testable gate and, where marked ●, a GPU run under `gpu-run` only when
the user says go. Sizes are rough LOC of new/rewritten code.

- **V0 — Skeleton + shader path** (1.5–2k). `tequila-vk`: instance/device/enumerate (name, UUID,
  limits, extensions), capability `Can`; dxil-spirv FFI shim; **convert ALL 38,269 programs from
  `render.pack` — done on 2026-12-27 against dxil-spirv master `5544e408`: 38,269 ok, 0 fail, 197 s,
  memory-capped (§10)**;
  build a `VkPipelineLayout` from a VSH5 plan and one `VkGraphicsPipeline`/`VkComputePipeline` for a
  real game program ●. Done: `native-card` equivalent prints `Can { model:66, binding:3, tiles:4,
  mesh:true, rays:true, barriers:true, in_place:true }`; every program of the pack has a SPIR-V blob
  (the conversion half of this gate was met on 2026-12-27 — 38,269/38,269).
- **V1 — Memory + descriptors** (4–6k). `Space` over sparse buffers/heaps + `in_place` memory
  (type 4 / external host), `field` tiles; 1M-slot descriptor arrays (descriptor buffer or
  update-after-bind) with null slot and shifts; static samplers; test: allocate a 4 GiB window, bind
  granules to a 4 MiB heap, write from CPU, read in a compute shader by BDA, copy to a texture,
  read back ●.
- **V2 — Recording + submission** (4–5k). Recorders → `VkCommandBuffer`s, state diffing, dynamic
  state, `vkCmdPipelineBarrier2` from `layouts.rs`, copies/clears, queries, indirect, timeline
  semaphores replacing fences, `WriteBufferImmediate`, submission batching, `Ends`/word waits; port
  `hooks.rs` calls that hit the device; CPU tests + a synthetic frame ●.
- **V3 — Pipelines + prepare** (3–4k). PSO stream → `VkPipeline` (draws, mesh, compute, dynamic
  states), pipeline layout cache, SPIR-V cache, `VkPipelineCache` file, `prepare`/`ahead`/`compiled`
  rewritten (no two-process, no D3DSCache), `LARP_PC_RENDER_COMPILE` on the 50k list ●; measure
  wall time + cache hit rate on this NV driver (target: not worse than Path A's 0.5–8.5 min).
- **V4 — Present + rays + HDR** (4–6k). Swapchain on the Wine window, present passes, pacing, resize,
  tearing/VSync, HDR metadata; AS build/copy/compact, ray query descriptors, instance layout;
  **first full game boot under Wine with `LARP_ENGINE=native` and the Vulkan renderer** ● (with
  `LARP_PC_RENDER_RAYS=0` first, then 1). Done: reaches menu/account picker, plays, log shows
  `PC renderer: the card: … Can{…}` from the Vulkan gate, no D3D12/vkd3d DLLs in `native\`.
- **V5 — Parity + polish** (2–3k). Visual regression (`docs/visual-regression.md`, capture shots,
  target sheets), FPS/VRAM parity against the Path A baseline (60 fps, 16.7 ms, 11 draws/frame, 2705
  MiB + 4315 shared), long-frame tooling ported, `LARP_PC_RENDER_LOOK*` equivalents, launcher checks,
  drop D3D12 env from scripts, docs. Done: same scene, same settings, 60 fps, screenshots match within
  tolerance; Path A (vkd3d) kept as fallback engine (`LARP_ENGINE` selects).
- **V6 — optional: ELF host (Path C end state)**. PE mapper + Win32 shim (437 imports), `system/`
  port, input/sound/window; huge, separate plan; reuses `tequila-vk` unchanged.

---

## 8. Risks / spikes to retire first (all CPU except where ●)

1. ~~**dxil-spirv option parity**~~ — **retired 2026-12-27, wrong lever** (§10). 1,112/38,269 programs
   (2.9 %) fail, all inside the **CFG structurizer** (`ladder merging` 724, `common merge point` 371,
   unbounded allocation 15+6), which no `dxil_spv_converter_add_option` reaches. Upstream rewrote the
   structurizer after our pinned `8b48f0e0` (2026-10-26; master `5544e408` 2026-12-11, +133 commits,
   `3bc8276d Get rid of legacy structurizer`; vkd3d-proton 3.2 ships it; maintainer said the same on
   our own issue #395). **Do first: build the CLI at master and re-run the full pack**, keep our local
   patches only if they still apply to the new files.
2. **Sparse binding granularity** on NVIDIA for the 64 KiB tiles (vkd3d-proton has shipped this for
   years — copy its `adjust_sparse_buffer_size`/logical constraints), or fall back to per-window
   buffers.
3. **1M descriptor arrays / descriptor buffer** memory and update costs (1,048,576 × kind × 32 B
   if flat; descriptor buffer with sparse materialisation); `nullDescriptor` semantics for slot
   606,782 and missing entries; correctness under `VK_DESCRIPTOR_FEATURE_UPDATE_AFTER_BIND`.
4. **Short (<2 GiB) address mirror**: Vulkan BDA cannot be forced low. Decide: own low buffer range
   (allocate the short region early in a low VkDeviceMemory mapped range? BDA is driver-assigned —
   test whether an allocation made first lands below 2 GiB; else change `Space`'s short mirror to
   encode *offsets* into a fixed low buffer whose base is stored in a global and added by shaders —
   needs shader ABI change; or keep the renderer's `Source` padding path only). Retire in V1.
5. **In-place engine memory**: type 4 BAR heap is 15.93 GiB but Vulkan `DEVICE_LOCAL|HOST_VISIBLE`
   memory can be slower to allocate (0.35 ms/MiB in D3D12); `external_memory_host` alignment (4 KiB
   pages on Linux, `minImportedHostPointerAlignment`); test both, keep `SHARED` fallback.
6. **Swapchain on Wine**: winevulkan surface support under GE-Proton11-15 (X11 vs Wayland), whether
   gamescope is still needed, present wait/tearing/HDR10 format on Linux NVIDIA; `VK_LAYER_NV_present`.
7. **Queue families/counts**: need ≥5 graphics-capable queues + ≥4 compute; check with
   `vkGetPhysicalDeviceQueueFamilyProperties` (NV usually 1 family × 16+ queues).
8. **Pipeline compile throughput** for ~99k VkPipelines (VkPipelineCache from empty), and `VkPipelineCache`
   blob size/lifetime; D3D12's blob was 13 MB/51 MB created.bin; Vulkan may differ a lot.
9. **Mesh shader ABI**: match mesh-out to pixel-in locations/components from DXIL signatures; mesh
   stage with primitive shader state; no amplification.
10. **Ray instances/AS descriptor plumbing** (§5.7) and the 13 programs reading AS addresses.
11. **Queries**: `PIPELINE_STATISTICS1` fields missing in Vulkan (check `work.rs`/`listing.rs` use).
12. **Dropped features**: DLSS/RR/FG/NR/Streamline; confirm user accepts 1:1 + engine TAA (and check
    Vulkan FSR/XeSS SDK availability later).
13. **B-L only**: 437 imports + Win32 shim + system layer rewrite — not a `cfg` switch; do not start
    unless the user wants the end state.

---

## 9. Appendix — measurements taken this session

- `vulkaninfo` (this PC, 2026-12-26 22:2x): instance 1.4.363; devices: RTX 4070 ×2 (0x2786), RTX 5060 Ti
  (0x2d04, driver 621.73.4.0/621.73.04, API 1.4.368). Limits/extensions as quoted in §3; GPU0/2 memory
  heaps: heap0 device-local 15.93 GiB (type 1 device-local, type 4 device-local|host-visible|host-coherent
  0x7 usable for linear images), heap1 host 58.83 GiB.
- `render.pack` census: 38,269 programs; stages 2:12,165, 0:12,156, 4:8,918, 3:2,838, 1:2,192; forms
  0:37,773, 2:326, 82:149, 81:11, 80:5, 83:5; 1.065 GB code, 1.2 KB–476 KB; 56-byte entries at
  offset 16; data at 2,143,080.
- dxil-spirv sample (228): 213 ok / 15 fail (see §4), mean 12.96 ms, max 51.7 ms, SPIR-V mean 96.9 KB,
  20.6 MB total for the sample. Full pack pass (`python3 /tmp/teq_spv_all2.py` → `/tmp/teq_spv_all.out`,
  CLI defaults, 12 threads, **198 s**): **37,157 ok / 1,112 fail** (97.1 %), SPIR-V 2,466 MB, mean
  66.4 KB; per (stage, form) mesh 8,765+148+5 all ok, vertex 2,192 all ok, pixel/quad 11,911+75 of
  12,321 (form 0: 156, form 2: 14 each fail), compute 1,966/2,682 form 0 and 84/140 form 82. Reasons:
  724 `no candidate for ladder merging` (compute form 0), 357 `failed to find a common merge point`
  (56 compute form 82, the rest pixel/mesh form 2), 15 `rc=-11` no message + 3 header mismatch + 6
  spawn errors. All of it is the CFG structurizer — see §10.
- Path A latest run numbers (§1) from `tequila-native-20261226-182704.log` and
  `/run/media/hernan/Data/scarlett-run/data/7952987A/logs/tequila-native.log`; working launch script
  `/tmp/tequila-native-launch.sh` (ReBAR on → `LARP_PC_RENDER_SHARED=0`, `WINEDLLOVERRIDES=…;nvapi64=n`,
  `DXVK_ENABLE_NVAPI=1`, `VKD3D_FILTER_DEVICE_NAME=RTX 5060 Ti`, gamescope `--prefer-vk-device 10de:2d04`).
- vkd3d-proton reference source: `~/scratch/vkd3d-3.1.0` (va_map.c, resource.c sparse, memory.c
  import_host_memory, dxil.c option set, command.c 27.5k LOC D3D12→Vk command translation — the model
  for "how much a D3D12-shaped layer costs"; we skip most of it because the renderer is the only client).
- dxil-spirv source/build: `~/scratch/dxil-spirv` (build 2.76.0, `dxil_spirv_c.h`, `DESCRIPTORS.md`
  describes vkd3d's descriptor model; MIT). HEAD `8b48f0e0` (2026-10-26) **plus four uncommitted local
  patches** (Euler-interval dominance in `insert_phi`, `pdom` chain stamps, O(1)
  `find_incoming_value`, bounds guards; vault handoffs 2026-12-09 2103 / 2150 / 2238, issue #395).
  Upstream master is `5544e408` (2026-12-11), +133 commits, `3bc8276d Get rid of legacy structurizer`.
  The same four files are also patched in `~/scratch/vkd3d-3.1.0/subprojects/dxil-spirv`.
- `docs/linux-port-plan.md` — Path A done, Phase 4 (launcher) state; `native/docs/PC_RENDER.md` —
  the renderer's own design spec (the authoritative description of everything listed in §2.1);
  `native/docs/MAKING_THE_PACK.md` — pack/pipeline/bindings formats.

---

## 10. 2026-12-27 (Pi) — the full-pack failures are the old CFG structurizer

Work done CPU-only, no GPU. The blanks of §9 are filled; §4 and risk 1 are corrected.

**What the 1,112 failures are.** A rescan of two slices (`/tmp/teq-v0/scan.py`, 737 programs, 1.5 s) kept
the failing DXIL on disk and reproduced them exactly: 14 hashes × 2 stages for the joined-half forms
(form 2, 54–62 KB, `Failed to find a common merge point`) and 4 game compute programs of only 3.1–3.7 KB
(`rc=-11`, no message at all).

- **Not a stack overflow.** With `ulimit -s unlimited` the small compute programs stop crashing and run
  away instead: **28.6 GB RSS in ~18 s**, still climbing when the outer timeout killed them (`rc=143`).
  So it is unbounded allocation/looping in the structurizer on a *tiny* CFG. Practical rule for every
  conversion run from now on: `timeout` **and** `ulimit -v` (a bare run can OOM the box and take the
  local model server with it).
- **The failing programs are used, not dead.** Grepping the 8-byte little-endian hash in
  `native/render.pipelines` (99,168 forms): the 4 small compute hashes each appear once, and 4 of the 14
  form-2 hashes appear (1, 2, 4 and 6 forms).
- **Option parity is not the lever.** The 76 `DXIL_SPV_OPTION_*` values have nothing for control flow,
  and the CLI already exposes the structurizer-adjacent flags (`--force-flatten`, `--force-loop`,
  `--force-branch`, `--force-maximal-reconvergence`). The failures come from
  `cfg_structurizer.cpp:7389` (`There is no candidate for ladder merging`) — a structural limit of the
  legacy structurizer.
- **Upstream fixed exactly this.** `git fetch` in `~/scratch/dxil-spirv`: master `5544e408` (2026-12-11)
  is **+133 commits** over our `8b48f0e0` (2026-10-26), of which 20 touch the structurizer and one is
  literally `3bc8276d Get rid of legacy structurizer` (plus `e2bb7725` refactor out to its own files,
  `38fe2c99 Optimize CFGNode::dominates()`). vkd3d-proton **3.2** (2026-12-05) ships the rewritten
  structurizer and its notes call the old one "a major source of bugs in new games". mbriar answered our
  own issue #395 (2026-12-10, still open): *"try again with latest dxil-spirv master or vkd3d-proton
  3.2 because the CFG code basically completely changed since 3.1"*.

**Open question (now moot for the route).** The Path A run used the shipped vkd3d-proton 3.1.0 and its log
(`tequila-native-20261226-182704.log`) has **zero** shader-compile errors — only plugplay/openxr/
mountmgr noise. So the shipped 3.1.0 converted programs our local `8b48f0e0` + local patches cannot. Two
candidates: (a) 3.1.0 pins an *older* dxil-spirv that predates the regression, (b) our four uncommitted
patches introduced it — the vault handoff for the last one (`2026-12-09 2238`) says the final hardened
binary was **never re-verified**. A binary built from `8b48f0e0` without the patches would answer it.

**Next steps, in order**
1. ~~Rebuild the CLI at upstream master and re-run the full pack.~~ **Done 2026-12-27: 38,269 / 38,269
   convert, 0 failures, 196.7 s at 12 threads, mean SPIR-V 76.8 KB, 2,941 MB total, nothing slower than
   5 s** (`/tmp/teq-v0/pack_pass.py`, log `/tmp/teq-v0/pack-master.out`, binary
   `/tmp/teq-v0/dxil-spirv-master-5544e408`). All 32 previously failing programs convert in ~1 s. Master
   needs the `third_party/` submodules bumped (SPIRV-Headers f6f78c7, SPIRV-Tools ce1291d, SPIRV-Cross
   c8eacd0f) and the new `subprojects/dxbc-spirv` (`ffb2ce3d`) or cmake/the build fails. SPIR-V grew
   ~16 % per program (66.4 → 76.8 KB) and conversion time is unchanged.
2. **Decide the local patches:** `~/scratch/dxil-spirv` is now at master `5544e408` with our four
   8b48f0e0-era patches stashed (`stash@{0}`, diff also at `/tmp/teq-v0/dxil-local-patches.diff`). The
   rewrite replaces what they patched (Euler intervals for `insert_phi`, `find_incoming_value`, pdom
   stamps); they very likely do not apply and are not needed. Recommendation: leave them stashed, close
   issue #395 with the master result rather than re-opening it.
3. The Path A puzzle is now moot for the route (master works), but if it matters: the shipped 3.1.0
   probably pins an older dxil-spirv, i.e. our 8b48f0e0 + patches was the outlier. No need to chase.
4. Re-check the `form 2` half-precision halves against the new converter output
   (`MAKING_THE_PACK.md` §forms): 326 joined halves convert fine now, but confirm the renderer's pairing
   (both halves of a pair together) still round-trips through the new SPIR-V.
5. ~~Start V0 code with the master converter~~ — **started 2026-12-27** (`native/crates/tequila-vk`): the
   gate, the card enumeration and the FFI shim exist and pass CPU tests; `vk-card` on this PC prints
   `Can { model: 66, binding: 3, tiles: 2, mesh: 2, rays: b, barriers: true, in_place: true }` and
   `lacks nothing` for the 5060 Ti (16,311 MiB in place). A game compute program (one of the four that
   used to hang) converts in-process to 4,476 bytes of SPIR-V. Still to come in V0: one real
   `VkPipeline` on the card ●, and the Windows cross-build.
6. **Next real piece: the binding remappers.** SM 6.6 programs of the pack use the descriptor heap
   (`ResourceDescriptorHeap[i]`), and dxil-spirv refuses to convert them unless the SRV/UAV/CBV/sampler
   remapper callbacks answer with `vulkan_binding.bindless.use_heap = true`
   (`dxil_converter.cpp:3767`, "SM 6.6 bindless references must be bindless"). That is the renderer's
   slot mapping from §5.3, so it needs the `Views`/`Plan` numbers (slot == opt-in index, t252–255
   system views, the shifts at bits 28/29) — do it in `tequila-pc`'s binding plan and pass the results
   into the shim, not the other way round. Pixel half of a joined pair is the reproducer.

Scripts left behind: `/tmp/teq-v0/scan.py` (slice re-scan, keeps failing DXIL in `/tmp/teq-v0/fails/`),
`/tmp/teq-v0/pack_pass.py` (whole-pack pass, `python3 pack_pass.py BINARY WORKERS AS_GIB`, prints
per-stage/form and reasons), results in `/tmp/teq-v0/pack-master.out` (master) and
`/tmp/teq_spv_all.out` (old build), binaries + the stashed patch diff in `/tmp/teq-v0/`.
