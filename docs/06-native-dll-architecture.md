# 06 — Native Bridge Architecture (`teyvat_native_bridge.dll`)

## 1. Static Analysis Findings (`GenshinImpact.exe` 7.2.0)

Inspected target: `~/.local/share/teyvat-chronicle/client-runtime/GenshinImpact.exe` (`451,130,280` bytes, SHA-256 `b3001fc110b63e0e0ce24a77386e71d0eefaffaae244ea0c72645a659cb5ea6e`).

### 1.1 PE Layout and Absence of a Separate `UserAssembly.dll`
- In build `7.2.0`, the IL2CPP runtime is not in a separate `UserAssembly.dll` on disk: `GenshinImpact.exe` merges the Unity player (`WindowsPlayer.pdb` referenced at `0x143ba0234` in `.rdata`) with the `il2cpp` section.
- Observed section map:
  - `.text`: `0x140001000 .. 0x1421c3096` (`35.4 MB`, entropy `6.54`, executable) — native UnityPlayer / engine runtime.
  - `.rdata`: `0x1421c4000 .. 0x1455968c4` (`54.3 MB`, entropy `4.33`, read-only).
  - `.data`: `0x145597000 .. 0x145f65cd8` (`10.3 MB`, read/write).
  - `il2cpp`: `0x146d2b000 .. 0x15a3ffaf0` (`325.9 MB`, entropy `6.53`, executable) — **uncompressed** x86_64 compiled code.
  - `.upx0`: `0x15a400000 .. 0x15b2c5b80` (`15.5 MB`, entropy `7.57`, protection/anti-tamper stub).

### 1.2 Metadata & Symbol Protection
- **`global-metadata.dat` (`80 MB`):** encrypted on disk with header `MHY\0` (`4d 48 59 00`), decrypted only in RAM during client startup.
- **IL2CPP symbols:** searches in `.rdata` returned `0` plaintext hits for `EntityFightProp` and `il2cpp_*` (only the PDB path at `0x143ba0234`).
- **Architectural implication:** fixed offline RVAs break across patches and metadata cannot be parsed on disk. The resilient approach is **dynamic post-boot resolution in RAM**:
  1. Locate the main module base (`GetModuleHandleA(NULL)`) and sections (`.text`, `il2cpp`).
  2. Locate the decrypted IL2CPP metadata table in private/mapped pages (`MEM_PRIVATE`, `PAGE_READWRITE`).
  3. Combine **AOB Pattern Scanning** with **x86_64 inline detours / vtable hooks** protected by `VirtualProtect`.

---

## 2. `crates/native-bridge` (`cdylib`) Architecture

`teyvat-native-bridge` compiles for **`x86_64-pc-windows-gnu`** producing `teyvat_native_bridge.dll` connected directly to `teyvat-core`:

| Module | Responsibility |
|---|---|
| `pe_scanner.rs` | Safe in-memory PE header parsing (`DOS`/`NT`/`IMAGE_SECTION_HEADER`), `.text`/`il2cpp` discovery, masked AOB scanner (`scan_pattern`), and decrypted metadata / `CodeRegistration` v24 scanner via `VirtualQuery` + `ReadProcessMemory`. |
| `hook.rs` | x86_64 detour engine (`14`-byte absolute jump `FF 25 00 00 00 00 + u64`), `TrampolineHook::install_relocated` with SSE prologue support (`movaps`/`movups`/`movss`) and automatic IL2CPP guard relocation (`80 3d <disp32> 00`). |
| `bridge.rs` | In-process `NativeWorldBridge`: wraps `WorldSession`, `AvatarActor`, `MonsterActor`, `GadgetActor`, `MonsterDatabase`, `SceneLuaManager` (`mlua`), and `CampaignStore` (`rusqlite` WAL). |
| `lib.rs` | `DllMain` (`DLL_PROCESS_ATTACH` -> worker thread via `CreateThread`), `Astrolabe.dll` export forwarding, `global_asm!` probes preserving `rcx..r9` and `xmm0..xmm3`, and C exports. |

---

## 3. Wine/Linux Loading & Interception Flow

1. **Clean loading under Wine:** Staged as `GenshinImpact_Data/Plugins/Astrolabe.dll` forwarding 47 exports to `Astrolabe_chain.dll`.
2. **Worker thread:** `DllMain` calls `DisableThreadLibraryCalls` and spawns a separate thread so Wine's PE loader is never blocked.
3. **Target resolution:** `pe_scanner` maps `.text` and `il2cpp` of the main module, locates decrypted metadata in RAM (`0x50000001000`), resolves `MethodInfo*` / `methodPointer` entries, and installs managed hooks or relocated trampolines.
4. **Core integration:** intercepted events feed `NativeWorldBridge` / `teyvat-core` and log asynchronously via an MPSC channel to avoid Unity frame stutters.

---

## 4. Four-Layer Hybrid Architecture & `20 Hz` Time Model

| Layer | Responsibility | Boundary Rule |
|---|---|---|
| **1. Unity Client (`GenshinImpact.exe` 7.2.0)** | Rendering, PhysX physics, Animator, input, and `PlayerLoop`/`Update`. | Never mutated from background threads. |
| **2. Native Bridge (`teyvat-native-bridge` / `Astrolabe.dll`)** | Wine plugin proxy, x86_64 hooks, safe memory scanner (`ReadProcessMemory`), MPSC logger, and `Il2CppObject*` translation. | Accumulates Unity `delta_secs`, steps core on Main Thread, drains `MainThreadVisualCommand`. |
| **3. Deterministic Core (`teyvat-core`)** | `WorldSession`, `AvatarActor`, `MonsterActor`, `GadgetActor`, `SceneGrid`, `SceneLuaManager` (`mlua`), and `FixedTickClock`. | Operates **exclusively** on pure Rust IDs/structs (`FIXED_DT_MS = 50` / `20 Hz`), zero Unity/IL2CPP pointers. |
| **4. Persistence (`SQLite WAL` + `.dat`)** | `CampaignStore` (`rusqlite` WAL), append-only `event_log`, and `.dat` snapshots (`TCDS`). | Explicit schema versioning via `PRAGMA user_version` and `core_schema_version`. |

### 4.1 Fixed-Timestep Hybrid Loop (`FixedTickClock`)
- `teyvat-core` defines `FIXED_DT_MS = 50` (`FIXED_DT_SECS = 0.05`, `20 Hz`) in `crates/core/src/actors.rs`.
- `FixedTickClock::accumulate_and_step(delta_secs)` accumulates variable Unity frame `delta_time` (capped at `250 ms` against spiral of death) and advances `WorldSession::step_fixed_tick(tick)` in deterministic steps.
- `NativeWorldBridge::tick_from_unity_main_thread(delta_secs)` runs accumulated ticks, persists generated events to SQLite `event_log`, and drains `Vec<MainThreadVisualCommand>` exclusively on Unity's Main Thread.

---

## 5. Append-Only Event Log & SQLite Versioning

- **`event_log` table (`crates/core/src/db.rs`):** append-only log indexed by `(campaign_id, tick)` (`idx_event_log_campaign_tick`) storing `CoreEventKind`:
  - `EntitySpawned { entity_id, entity_kind, config_id }`
  - `DamageApplied { attacker_id, target_id, damage, new_hp }`
  - `ItemCollected { item_id, count }`
  - `QuestUpdated { quest_id, state }`
  - `SceneChanged { scene_id, pos }`
- **Explicit versioning (`CORE_SCHEMA_VERSION = 2`):** `CampaignStore::init_schema()` checks `PRAGMA user_version`, runs incremental migrations, and updates `PRAGMA user_version = 2`.

---

## 6. Identity, 9-Digit UID & Live Banner Patch

- **9-Digit UID Generator (`crates/core/src/db.rs`):** `generate_unique_uid(timestamp_secs_since_2026, salt)` produces deterministic UIDs in `100_000_000..=999_999_999` persisted in SQLite (`CampaignStore::create_campaign`).
- **UTF-16LE Login Banner Patch (`crates/native-bridge/src/pe_scanner.rs`):** `patch_osrelwin_utf16_in_heap` scans `MEM_PRIVATE` (`PAGE_READWRITE`) pages for `Il2CppString` UTF-16LE entries starting with `"OSRELWin7.2.0_R"` and replaces them live with **`Teyvat_Chronicle_Build0.1.0_Patch7.2.0`**, updating both UTF-16LE characters and `Il2CppString.length` (`6–36 hit(s)` observed without crash).

---

## 7. Consolidated RAM & Offline Analysis Findings (Build `7.2.0`)

- **Stable Proxy (`Astrolabe.dll`):** `version.dll` in the root triggered `mhypbase.dll`'s ~83s watchdog exit; migrating to `GenshinImpact_Data/Plugins/Astrolabe.dll` (47 forwarded exports to `Astrolabe_chain.dll`) remained stable for **8–9+ minutes** in the open world.
- **PE Base & Sections:** `module_base=0x140000000` (13 sections), `.text` (`0x140001000..0x1421c3096`), `.rdata` (`0x1421c4000..0x1455968c4`), `.data` (`0x145597000..0x145f65cd8`), `il2cpp` (`0x146d2b000..0x15a3ffaf0`, `325.9 MB` uncompressed), `.upx0` (`0x15a400000..0x15b2c5b80`, `15.5 MB`).
- **`20 Hz` Main Thread Loop & UI:** `step_main_thread_tick` running on Main Thread (`tid=320`) with `FixedTickClock`; `UnityEngine.UI.Text::set_text` hooked via `MethodInfo + vtable` (`MethodInfo=0x500011175b0`, `fn=0x15a33fe60`).
- **IL2CPP Manifest on Disk (`il2cpp_7.2.0_manifest.json`):** **74 classes** and their `MethodInfo*` / `method_pointer` entries saved to `~/.local/share/teyvat-chronicle/client-runtime/il2cpp_7.2.0_manifest.json` (including `MonoCombatBars` with 64 methods, `MonoCombatBillboard` with 64 methods, `VCAvatarModel` with 28 methods, `CombatSyncTask` with 7 methods, `SceneManager` with 20 methods, and `PlayerHelper` with 12 methods).
- **AOT Prologue Discovery (`MonoCombatBars` & `MonoCombatBillboard`):** offline inspection of `il2cpp` bytes showed 26/31 methods of `MonoCombatBars` start with `sub rsp, 0x28; mov r8d, edx; mov rdx, rcx` (10 bytes) followed by IL2CPP's guard `cmp byte ptr [rip + disp32], 0` (`80 3d <disp32> 00`, 7 bytes) or SSE `movaps` (`0f 29 74 24 20` / `0f 28 f1`), such as `MonoCombatBars[45]` (`0x153f03700`) and `MonoCombatBillboard[17]` (`0x14b7e4240`) receiving `float` args in `xmm1`/`xmm3`.
- **Bridge & Core Status:** `hook.rs` (`build_relocated_trampoline` / `TrampolineHook::install_relocated`) relocates IL2CPP's static guard (`80 3D <disp32> <imm8>`) and handles SSE prologues; `probe_common_dispatch` in `lib.rs` preserves `rcx..r9` and `xmm0..xmm3` via `global_asm!` (validated crash-free with 18 active probes).
