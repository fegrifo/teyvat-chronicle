# Teyvat Chronicle (WIP)

> **Status: Work In Progress (WIP)**  
> This repository is an experimental Rust project comprising a local/offline server, launcher, and IL2CPP native bridge aimed at interoperability research with the **7.2.0** client. **It is not playable end-to-end yet** — see [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md) for an honest record of what currently works and what still fails at runtime.

## What This Project Is

`teyvat-chronicle` brings together four crates in a single Cargo workspace:

- **`crates/core` (`teyvat-core`)**: deterministic fixed-timestep simulation core (`20 Hz`, `FIXED_DT_MS = 50`), elemental gauge/combat state machine, actors (`AvatarActor`, `MonsterActor`, `GadgetActor`), Lua runtime (`mlua`), resource indexer, and **SQLite WAL** persistence (append-only `event_log` + CRC32 `.dat` snapshots).
- **`crates/protocol` (`teyvat-protocol`)**: local HTTP/HTTPS dispatch server, UDP/KCP transport, and packet codecs/handlers targeting build `7.2.0`.
- **`crates/launcher` (`teyvat-launcher`)**: isolated runtime staging (`client-runtime`), local dispatch redirection, and Wine/Proton launch orchestration.
- **`crates/native-bridge` (`teyvat-native-bridge`)**: `cdylib` (`x86_64-pc-windows-gnu`) loaded via an `Astrolabe.dll` plugin proxy for live IL2CPP memory inspection, AOT-relocated trampolines, and packet probes.

---

## Why Rust (Lighter & Easier to Iterate On)

During development on `7.2.0`, the Rust architecture proved significantly **lighter and easier to work with** than traditional JVM + external database stacks:

- **Zero external runtime dependencies**: no JVM, no MongoDB/Redis; a single Cargo workspace builds native binaries and uses **embedded SQLite (WAL)** for campaigns, `event_log`, and `.dat` saves.
- **Fast, deterministic iteration**: incremental builds and the unit/integration test suite (`cargo test --workspace`) run in seconds without booting external databases or services.
- **Direct memory & FFI control**: the same core types (`teyvat-core`) drive both the KCP protocol server and the `x86_64` native DLL running inside the game process under Wine.

---

## Technical Achievements on Build `7.2.0`

Even in WIP state, the project achieved concrete reverse-engineering and runtime milestones on `7.2.0` documented in [docs/06-native-dll-architecture.md](docs/06-native-dll-architecture.md) and [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md):

1. **Bypassing `mhypbase.dll`'s ~83s watchdog exit via `Astrolabe.dll` proxy**:
   - Placing `version.dll` in the game root triggered a ~83s watchdog exit; migrating to `GenshinImpact_Data/Plugins/Astrolabe.dll` (forwarding 47 exports to `Astrolabe_chain.dll`) kept the client stable for **8–9+ minutes** in the open world under Wine.
2. **Live RAM scanner for decrypted metadata and v24 `MethodPointers`**:
   - On `7.2.0`, `global-metadata.dat` is encrypted on disk (`MHY\0`) and there is no separate `UserAssembly.dll` (the `il2cpp` section is merged into `GenshinImpact.exe`).
   - The scanner located decrypted metadata in RAM (`0x50000001000`, `49,336,320` bytes) and the master `methodPointers` table (`0x142ba8000`, `357,765` entries) without crashing, exporting `il2cpp_7.2.0_manifest.json` (74 classes) and `metadata_decrypted_7.2.0.bin`.
3. **Managed hooks (`MethodInfo->methodPointer` + vtable) and IL2CPP-guard-relocated trampolines**:
   - Hooked `UnityEngine.UI.Text::set_text` to replace the `OSRELWin7.2.0_R...` login screen banner live with `Teyvat_Chronicle_Build0.1.0_Patch7.2.0`.
   - Implemented `TrampolineHook::install_relocated` supporting SSE prologues (`movaps`/`movups`/`movss`) and relocating IL2CPP's static init guard (`80 3d <disp32> 00` — `cmp byte ptr [rip+disp32], 0`) while preserving `rcx..r9` and `xmm0..xmm3` via `global_asm!`.
4. **Binary-verified protocol divergences on `7.2.0`**:
   - Direct offline disassembly of `il2cpp` `cmd_id` routers combined with live `pkt:*_handler` probes proved real `7.2.0` field numbers that differ from public reference implementations (e.g., `LifeStateChangeNotify` `7450` uses field `4` = `entity_id` and field `10` = `life_state` in `0x150656640`, rather than `10` and `13`; and `OFJJKLDK` `0x154204e60` uses a `u16` bitmask `r15d - 0x5d16` + S-box in `2257`).

---

## Known Limitations (Current State)

Critical gaps remain and are tracked in [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md):

- Monster visual HP bars (`23211`), floating damage numbers (`2257`), death animations (`7450`), and entity despawn (`1530`) do not yet update properly on screen during live combat.
- World chests/gadgets (`4469` / `4303`), Statue of the Seven activation, and the full prologue quest chain (`7876` / `9454` / `25666`) still require field-number validation against `7.2.0` `MergeFrom` implementations.

---

## Required Resources & Where to Place Them

This repository **does not include** any proprietary game files (binaries, Excels, scene scripts, keys, or saves). To run the server, data-dependent integration tests, and launcher, supply your own **7.2.0** files in the directories below:

### 1. World Data Resources (`v7.2/resources`)
Place the extracted `7.2.0` data files at:

```text
~/.local/share/teyvat-chronicle/v7.2/resources/
├── ExcelBinOutput/      # Config JSONs (Avatar, Monster, Weapon, Reliquary, Gacha, ScenePoint, etc.)
├── BinOutput/           # Quest/Gadget configs (e.g. BinOutput/Quest/*.json)
└── Scripts/
    └── Scene/
        └── 3/           # Scene Lua scripts (e.g. scene3_group*.lua, scene3_point.json)
```

> Note: `teyvat-protocol` also checks `./resources/Scripts/Scene/3` and `~/.local/share/teyvat-chronicle/resources/Scripts/Scene/3` as fallbacks for scene scripts, but the unified default path across the workspace is `~/.local/share/teyvat-chronicle/v7.2/resources/`.

### 2. 7.2.0 Client & Isolated Runtime (`client-runtime`)
The launcher stages and isolates client execution in:

```text
~/.local/share/teyvat-chronicle/client-runtime/
├── GenshinImpact.exe
├── GenshinImpact_Data/
│   └── Plugins/
│       ├── Astrolabe.dll        # Proxy built/copied from teyvat_native_bridge.dll
│       └── Astrolabe_chain.dll  # Original Astrolabe.dll renamed for export forwarding
└── ... (remaining 7.2.0 client files)
```

Optionally, if using the cached auxiliary patch expected by `redirect.rs`:
- `~/.local/share/teyvat-chronicle/v7.2/.patch_cache/astrolabe_v5.dll`

---

## Building and Testing

```bash
# Run the workspace test suite
cargo test --workspace

# Build the Windows x86_64 native bridge DLL (used under Wine)
cargo build -p teyvat-native-bridge --target x86_64-pc-windows-gnu --release
```

## Documentation

- [docs/00-objectives.md](docs/00-objectives.md)
- [docs/01-architecture.md](docs/01-architecture.md)
- [docs/02-legal-and-cleanroom.md](docs/02-legal-and-cleanroom.md)
- [docs/03-development-roadmap.md](docs/03-development-roadmap.md)
- [docs/04-object-architecture-and-community-contrib.md](docs/04-object-architecture-and-community-contrib.md)
- [docs/05-telemetry-and-cleanroom-playbook.md](docs/05-telemetry-and-cleanroom-playbook.md)
- [docs/06-native-dll-architecture.md](docs/06-native-dll-architecture.md)
- [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md)

## License

See the project license headers (`AGPL-3.0-or-later`).
