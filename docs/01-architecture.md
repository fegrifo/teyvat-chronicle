# 01 — Technical Architecture

## Overview

The project uses the **user-supplied compatible client** strictly as a rendering, physics, combat, and audio engine. All campaign logic, persistence, networking, and game rules run locally in a **Rust** workspace split into decoupled layers.

```text
+---------------------------------------------------------------+
|                         LAUNCHER (Rust)                       |
|  - Game folder selection (read-only)                          |
|  - Profile / campaign manager (.db / .dat)                    |
|  - Local server startup + runtime redirection                 |
+-------------------------------+-------------------------------+
                                |
                                v
+---------------------------------------------------------------+
|                    PROTOCOL ADAPTER (crates/protocol)         |
|  - Local HTTP Dispatch / Login                                |
|  - UDP / KCP server + session encryption (XOR / RSA)          |
|  - Protobuf serialization / deserialization (per target ver)  |
|  - Translates client packets <-> Core internal events         |
+-------------------------------+-------------------------------+
                                |
                                v
+---------------------------------------------------------------+
|                      GAME CORE (crates/core)                  |
|  - 100% client-version agnostic                               |
|  - Patch timeline (1.0 -> 1.1 -> 1.2 -> ...)                  |
|  - Rules: free resin, weekly reset, chronological gacha       |
|  - World state, quests, inventory, LAN Co-op                  |
|  - Persistence: SQLite (WAL) + portable export/import (.dat)  |
+---------------------------------------------------------------+
```

## Why This Separation Is Mandatory

1. **Version independence:** Network protocols (`CmdIds`, Protobuf layouts, and encryption) change across client versions. Isolating them in `crates/protocol` ensures `crates/core` campaign logic, rules, and saves remain intact across client upgrades.
2. **Version-agnostic progression:** Instead of tracking every client version simultaneously, the server simulates historical progression (`1.0` onward) via `TimelinePhase`, unlocking regions, characters, banners, and quests gradually.
3. **Permanent Miliastra exclusion:** No layer (`launcher`, `crates/protocol`, or `crates/core`) should ever require files, implement packets, or expose UI entries related to Miliastra.

## Persistence Strategy (SQLite WAL + `.dat`)

- **During gameplay:** Each local campaign/account uses an **SQLite database in WAL mode** (*Write-Ahead Logging*), providing concurrent reads/writes without stalls, crash safety, and sub-millisecond latency.
- **Portability (`.dat`):** The launcher supports exporting/importing campaigns to a single versioned `.dat` file for backups, sharing saves, or optional advanced editing.

## Handling Static Data Without Distributing Assets

The server needs to know which item, character, monster, and quest IDs exist. Since `ExcelBinOutput` and `BinOutput` are never redistributed in this repository:

- The project stores only **read schemas** and **campaign definitions** (e.g., which IDs belong to which era/patch, chronological gacha weight tables, and weekly reset rules).
- On first setup, a **local extractor/indexer** reads the required metadata directly from the user's local resources directory and populates the local index.

## Co-op / LAN Mode

- By default, the server binds to `127.0.0.1` (single-player offline).
- When **Host LAN** is enabled, the server binds to `0.0.0.0:<port>` so other players on the same LAN with a matching client version can join the host's world session (`World`/`Scene`).
