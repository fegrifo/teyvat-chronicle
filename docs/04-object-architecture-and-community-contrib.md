# 04 — Object-Oriented Architecture, Spatial Prediction & Community Contributions

This document records design decisions and evolution ideas for **Teyvat Chronicle** aimed at simplifying maintenance, accelerating world/quest content implementation, and enabling community contributions.

---

## 1. Moving from Rigid Tables to Objects + Direct Files

### Motivation
- In a server focused on single-player/local Co-op, maintaining SQL schemas, migrations, and queries for every entity state creates unnecessary friction.
- The client expects a live model of the world, scene, party, and entities — naturally represented as typed in-memory objects/structs.

### Proposed Structure
1. **Object-Oriented Runtime (in memory):**
   - `World`, `Scene`, `Player`, `Avatar`, `SceneEntity` (mobs, fauna, gatherables, NPCs, gadgets, teleport points), `QuestState`, and `Inventory` as live objects in RAM with direct methods (`player.unlock_point()`, `scene.spawn_group()`, `avatar.heal()`, `player.consume_stamina()`).
2. **Static Data Directly from Files:**
   - Load `ExcelBinOutput`, `BinOutput`, and `Scripts/Scene/...` on demand directly from the user's local resources directory.
3. **Portable Saves:**
   - Persist campaigns via SQLite WAL + atomic `.dat` snapshots.

---

## 2. Coordinate-Based Interaction Prediction `(x, y, z)`

### Core Idea
Combine real-time player coordinates with objects defined in scene scripts (`Scripts/Scene/...` and `ExcelBinOutput`) to **predict, trigger, and map** interactions automatically.

### Technical Flow
1. **Live Position Telemetry:**
   - Continuously decode `(x, y, z)` and rotation from `UnionCmdNotify`.
   - Expose `/chronicle/state` on the local HTTP server (`127.0.0.1:8088`).
2. **Diagnostic HUD in the `Ctrl+K` Overlay (`Astrolabe.dll`):**
   - Display in real time:
     - `scene_id` and exact `(x, y, z)` coordinates;
     - Nearby Lua groups, `regions`, `triggers`, NPCs, and quests;
     - Recent unhandled `RX` packets sent by the client.
3. **Proximity Spatial Engine:**
   - Index active scene groups by coordinate/cell in memory.
   - When entering a group's radius:
     - **Dynamic spawning** of mobs, fauna, gatherables, chests, and NPCs via `SceneEntityAppearNotify`;
     - **Event/quest triggering** (`ENTER_REGION`, dialogues, cutscenes) when the player reaches the expected coordinate.
4. **Assisted Mapping of Missing Events:**
   - When a story event is missing or incomplete, the player walks to the exact spot where it should occur, reads `(x, y, z)` and nearby group/quest IDs in `Ctrl+K`, and logs a declarative marker.

---

## 3. AI-Assisted Community Contributions (`HOW_TO_EASY_CONTRIBUTE.md`)

Inspired by the `HOW_TO_EASY_CONTRIBUTE.md` workflow from `signcraft`:

### How It Works
1. **Standardized Multi-Language Prompt:**
   - A `HOW_TO_EASY_CONTRIBUTE.md` file with short instructions and a ready-to-paste prompt for contributors' AI tools connected to their GitHub fork.
   - **Part 0:** verifies clone/fork/permissions and guides beginners step-by-step in their language.
   - **Part 1:** enforces reading project rules (`docs/`, `02-legal-and-cleanroom.md`), clean-room/scope checks, codebase analysis, and scenario approval before editing.
   - **Part 2:** defines strict boundaries (protecting core networking/crypto/KCP/launcher and isolating contributions to declarative **events, quests, scene groups, NPCs, and interactions**), requires `cargo test --workspace` with zero panics, and opens a branch/PR.
   - **Part 3:** generates a manual test checklist (`docs/review-checklists/<topic>.md`) and a PR description.
2. **Synergy with `Ctrl+K`:**
   - Contributors simply play until hitting a broken point, copy the `Ctrl+K` telemetry (`scene_id`, `(x, y, z)`, nearby group/quest, `cmd_id`s) + expected behavior, and paste it into the prompt.
