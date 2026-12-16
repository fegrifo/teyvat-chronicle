# 02 — Legal, Security, and Distribution Guidelines

This document defines the practical boundaries that keep **Teyvat Chronicle** distributable, auditable, safe, and free of third-party intellectual property redistribution.

## 1. What NEVER Enters the Repository or Distributed Binaries

- Official client executables, DLLs, libraries, or binaries.
- Extracted game assets (3D models, textures, audio, video, shaders, `AssetBundles`, `.blk` or `.pck` files).
- Raw dumps of proprietary tables (`ExcelBinOutput`, `BinOutput`, `TextMap`, official dialogues).
- Keys, saves, or personal local paths.

## 2. Licensing (`AGPL-3.0-or-later`) and Clean Interoperability

- The Rust workspace is licensed under **`AGPL-3.0-or-later`**, ensuring open legal compatibility in the local/LAN server ecosystem while remaining a **native Rust + SQLite WAL** stack with no external database dependencies.
- Local server cryptographic keys (`SigningKey.der`, `dispatchKey.bin`, `dispatchSeed.bin`) are generated and stored locally in the user's data directory (`~/.local/share/teyvat-chronicle/keys/` or `./keys/`).
- The Launcher starts the user-configured executable using standard OS environment variables (`HTTP_PROXY`, `HTTPS_PROXY`, `WINEPREFIX`, `STEAM_COMPAT_DATA_PATH`).

## 3. Identity and Trademarks

- **Do not use trademarks** in project names, executables, domains, or UIs.
- State clearly in `README.md` that the software is an independent local/LAN server and campaign manager with no affiliation with the original developer and no interaction with official servers.

## 4. Scope of Legacy Event Reconstruction

- Legacy events whose UIs still exist or that rely on quests, world spawns, domains, and shops are reproduced directly by the server.
- Legacy events whose exclusive UIs do not exist in the target client are adapted server-side (open-world quests + challenges + historical rewards), preserving progression without distributing legacy assets.
