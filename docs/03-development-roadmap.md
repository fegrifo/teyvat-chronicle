# 03 — Development Roadmap (Honest Plan)

The biggest risk in projects of this size is **scope creep before achieving a playable loop**. This plan prioritizes getting a minimal playable loop running quickly and scaling in layers.

---

## Phase 0 — Target Definition & Skeleton
**Goal:** Lock the initial target and set up the Rust workspace.

- [x] Define initial target baseline (`4.0.0` / `REL4.0.1`, later extended to `7.2.0` research).
- [x] Structure the Cargo workspace (`crates/core`, `crates/protocol`, `crates/launcher`, `crates/native-bridge`).
- [x] Define the initial **SQLite (WAL)** schema for local accounts/campaigns.
- [x] Set up unit tests (`cargo test --workspace`).

---

## Phase 1 — Minimal Playable Loop ("Enter Mondstadt")
**Goal:** Launch the user's client, log into a local account, and walk around the world.

- [x] Local HTTP/HTTPS dispatch and login server.
- [x] UDP/KCP server + session encryption + initial handshake.
- [x] Minimal packet subset in `crates/protocol`:
  - Local login and account selection
  - Basic player data loading (`PlayerDataNotify`, starter avatar)
  - Scene entry (`EnterScene`, `SceneEntityAppear`, basic movement)
- [x] Launcher pointing to the game folder with runtime redirection.

---

## Phase 2 — RPG Loop & Portable Save
**Goal:** Make the game function as a persistent local RPG.

- [x] Full SQLite WAL persistence: position, characters, weapons, artifacts, inventory, and progression.
- [ ] Live combat loop working end-to-end on `7.2.0` (currently blocked on visual HP bars, damage numbers, death animation, and despawn — see `docs/07-known-failures-and-ground-truth.md`).
- [ ] Open-world chest & gadget interaction working reliably on `7.2.0`.
- [x] **Business rule:** Zero resin cost.
- [x] Campaign export/import to portable `.dat` file.

---

## Phase 3 — Chronological Campaign Engine
**Goal:** Turn the server into a playable time machine.

- [x] `TimelinePhase` (Era/Patch) in `crates/core` (`1.0`, `1.1`, `1.2`, ...).
- [x] **Chronological Gacha:** Banners, pity, and wish history filtered by `TimelinePhase`.
- [x] **Progressive region & quest gating** in `crates/core`.
- [x] **Periodic Reset:** Chests, weekly bosses, and endgame timers.
- [x] Desktop GUI launcher in Rust (`eframe`/`egui`).

---

## Phase 4 — Historical Events & LAN Co-op
**Goal:** Restore post-launch events and enable local multiplayer.

- [x] Server-side event engine (`crates/core/src/events.rs`).
- [ ] Full event world spawns, domains, and exchange shops wired to `7.2.0`.
- [x] **Host LAN / Join LAN** support in launcher and `crates/core`.

---

## Phase 5 — Protocol Expansion & Native Bridge (`7.2.0`)
**Goal:** Close protocol gaps on newer clients (`7.2.0`) using binary-verified ground truth.

- [x] `Astrolabe.dll` proxy bypassing `mhypbase.dll` ~83s exit.
- [x] Live RAM metadata scanner + `MethodPointers` v24 discovery + AOT-relocated `TrampolineHook`.
- [ ] Validate remaining `7.2.0` `MergeFrom` field numbers for combat HP/death (`23211`, `2257`, `7450`, `1530`), gadgets (`4469`, `4303`), and quests/statues (`7876`, `9454`, `25666`).
