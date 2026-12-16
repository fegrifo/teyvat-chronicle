# Master Development Plan (`plan.md`) — Teyvat Chronicle

This document serves as the baseline execution guide for the project, keeping scope controlled, testable, and modular.

---

## Inviolable Project Rules

1. **Zero proprietary content distribution:** No game binaries, assets, dialogue text, or proprietary tables (`ExcelBinOutput`, `BinOutput`, `TextMap`) are committed to Git. Users supply their own local compatible resources.
2. **Zero on-disk modification of the user's original client folder:** The original client directory is treated as **read-only**. Network redirection and runtime staging happen in isolated runtime directories/memory.
3. **Two-environment clean-room workflow:** Deep binary analysis happens in an isolated environment and transfers only functional specifications into the Rust codebase without copying third-party source code.
4. **No Miliastra, ever:** Zero required files, zero handlers/packets in `crates/protocol`, zero rules in `crates/core`, and no UI entries.
5. **Strict decoupling:** `crates/core` never knows version-specific `CmdIds`, Protobuf layouts, or encryption keys.

---

## Cargo Workspace Layout

```text
teyvat-chronicle/
├── Cargo.toml
├── docs/
│   ├── 01-architecture.md
│   ├── 02-legal-and-cleanroom.md
│   ├── 03-development-roadmap.md
│   └── plan.md                  <-- This document
└── crates/
    ├── core/                    <-- Campaign engine, rules, SQLite WAL, .dat
    ├── protocol/                <-- HTTP dispatch, KCP/UDP, crypto, protocol codecs
    ├── launcher/                <-- CLI/GUI, profiles, proxy/redirect, launch
    └── native-bridge/           <-- x86_64 Wine/IL2CPP bridge & probes
```

---

## Phase 0 — Foundation, Persistence & Local Indexer

**Goal:** Get the database schemas, `.dat` snapshots, and local resource indexer working and tested before opening network sockets.

### Tasks
- [x] Cargo workspace created (`crates/core`, `crates/protocol`, `crates/launcher`) and tested (`cargo test --workspace`).
- [x] **SQLite (WAL) schema in `crates/core/src/db.rs`:**
  - `campaigns`, `avatars`, `inventory_items`, `world_state`, `quests`, `gacha_history`, `event_log`.
- [x] **`.dat` export/import in `crates/core/src/save_dat.rs`:**
  - Versioned portable snapshot (`magic + version + payload + CRC32 checksum`).
- [x] **Local resource indexer in `crates/core/src/resources.rs`:**
  - Reads local `ExcelBinOutput` tables from the user's resources directory.

---

## Phase 1 — Network Layer & Handshake (`crates/protocol`)

**Goal:** Connect the local client to the local server and complete login through scene loading.

### Tasks
- [x] **HTTP/HTTPS Dispatch & Login (`crates/protocol/src/http.rs`, `tls.rs`):**
  - Region endpoints (`query_cur_region`, `query_region_list`) returning localhost or LAN IP.
  - Local account endpoints (`mdk/shield/api/login`, `mdk/shield/api/verify`, `combo/granter/login/v2/login`, `risky/api/check`).
- [x] **UDP / KCP Transport (`crates/protocol/src/kcp.rs`):**
  - UDP listener over `tokio::net::UdpSocket` with handshake (`0xFF` -> `0x145` / `0x194`) and XOR cipher (`crates/protocol/src/packet.rs`).
- [x] **Protocol Framing & Codecs (`crates/protocol/src/v4_0.rs`, `v7_2.rs`):**
  - Wire encoder/decoder (`0x4567` magic + `cmd_id` + `header_len` + `body_len` + `header` + `body` + `0x89AB` tail).
- [x] **Launcher Redirection (`crates/launcher`):**
  - Read-only client validation (`validate-client`), local HTTP/CONNECT proxy (`proxy.rs`), and cross-platform launch builder (`redirect.rs`).

---

## Phase 2 — Minimal Playable Loop

**Goal:** Enter the 3D world with the starter character, move, interact, fight, and persist state to SQLite WAL.

### Tasks
- [x] Login & Scene Entry sequence (`GetPlayerToken`, `PlayerLogin`, `PlayerDataNotify`, `AvatarDataNotify`, `PlayerEnterSceneNotify`, `EnterSceneReady/InitFinish/Done/PostEnterScene`).
- [x] Lua scene script parser (`crates/core/src/scene_scripts.rs`).
- [x] Core world & free-resin logic (`crates/core/src/world.rs`).
- [ ] End-to-end live `7.2.0` combat visuals, world chests, and Statue/quest progression (see `docs/07-known-failures-and-ground-truth.md`).

---

## Phase 3 — Chronological Campaign Engine

**Goal:** Era-based progression (`1.0` onward), chronological gacha banners, and periodic resets.

### Tasks
- [x] `TimelinePhase` (`crates/core/src/timeline.rs`).
- [x] Chronological Gacha (`crates/core/src/gacha.rs`).
- [x] Periodic Reset (`crates/core/src/weekly_reset.rs`).
- [x] Dynamic Zone Danger (`crates/core/src/zone_danger.rs`).
- [x] Avatar & Weapon Progression (`crates/core/src/progression.rs`).

---

## Phase 4 — Historical Events & LAN Co-op

**Goal:** Server-side historical events and local multiplayer.

### Tasks
- [x] Server-side event engine (`crates/core/src/events.rs`).
- [x] LAN Co-op (`crates/core/src/coop.rs` + `crates/protocol/src/kcp.rs` with `--lan`).

---

## Phase 5 — Launcher GUI & Future Scale

**Goal:** Package everything into a single desktop launcher and expand protocol/native research.

### Tasks
- [x] Launcher state, config, and updater (`crates/launcher`).
- [x] Desktop GUI (`crates/launcher/src/gui.rs` with `eframe`/`egui` + `rfd`).
- [ ] Complete `7.2.0` `MergeFrom` field validation via `crates/native-bridge` and `crates/protocol`.
