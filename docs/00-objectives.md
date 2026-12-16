# 00 — Project Objectives and Vision

This document consolidates the product goals, gameplay design, and technical strategy of **Teyvat Chronicle**.

---

## 1. Core Objective

Turn a user-provided local client copy into a lightweight, smooth **chronological RPG campaign (offline or LAN Co-op)**, restoring the launch (`1.0`) and post-launch experience without Game-as-a-Service (GaaS) gates.

---

## 2. Patch & Compatibility Strategy

* **Primary testable baseline (`4.0.0` / `REL4.0.1`, later extended to `7.2.0` research):**
  Allows playing the chronological journey from **`1.0` onward** using a single client, unlocking regions, banners, characters, and quests progressively via the server (`TimelinePhase`).
* **Historical events:**
  * When an era-specific client is not available for live validation, older temporary events are **reconstructed server-side** (quests, spawns, domains, and rewards such as *Festering Desire* in `1.2`) from archived historical definitions.
* **Patch-by-patch evolution (upgrading clients without losing saves):**
  * Because progression lives in `crates/core` (SQLite WAL + portable `.dat`, version-agnostic), players can complete an era, swap the client folder in the launcher, and keep the same account, characters, and inventory.
  * Protocol adapters for other versions are added in `crates/protocol` on demand.

---

## 3. Gameplay & Balance Rules

* **Resin (Zero Cost):** Ley Line Blossoms, domains, and bosses cost **`0` resin** on the server (`free_resin: true`), keeping the focus on combat without breaking client UI expectations.
* **Periodic Respawn:**
  * Common chests: **2 days (`48h`)**
  * Higher-tier chests (Exquisite/Precious/Luxurious): **5 days (`120h`)**
  * Weekly bosses: **2 days (`48h`)**, with an optional **instant reset for `60` Primogems**
  * Endgame (e.g., Spiral Abyss): **7 days (`168h`)**
* **Dynamic Zone World Level:**
  * Areas near safe cities have low-to-medium enemy levels;
  * Remote areas, ruins, and locations near domains scale up dynamically (up to **level `100+`**), combining spatial heuristics (distance + chest/elite density) and manual overrides.
* **Chronological Gacha:** Preserves the wish system (4★/5★ pity and 50/50), filtering banners and pools by the campaign's active `TimelinePhase`.
* **Unrestricted LAN Co-op:** Up to 4 players on the local network with `coop_shared_progression` enabled (shared statues, chests, domains, and group events).
* **On-demand Skip (`F9` / `/skip`):** Shortcut to skip the active dialogue/sub-quest when desired, without forcing auto-skip so players can still watch cutscenes.

---

## 4. Technical, Legal & Cross-Platform Requirements

* **Legal & Clean-Room:** Zero redistribution of proprietary executables, assets, or tables; zero on-disk modification of the game folder; two-environment workflow (**Environment A** isolated analysis → **Clean-Room Reports** → **Environment B** in Rust).
* **No Miliastra, ever:** Zero required files, zero packets, and no UI icons or entries.
* **Persistence:** **SQLite with WAL** per profile/campaign + portable **`.dat`** export/import with CRC32.
* **Cross-Platform Launcher (Windows & Linux):**
  * Lightweight Rust desktop GUI (`eframe`/`egui`), native game folder picker, and self-updater via GitHub (or configurable repository).
  * On **Linux**, streamlined execution via **`gamemoderun` + Proton (`umu-run`)** for compatibility without manual Windows dependency setup.

---

## 5. Modularity & On-Demand Era/Nation Downloads (Future Goal)

* **Motivation:** Avoid requiring players to download or keep the entire client volume at once when playing a specific era or nation.
* **Two-stage strategy:**
  * **Short-term (pragmatic):** Selective management of cutscenes (`.usm` in `VideoAssets/` by era/quest/gender) and audio packs (`.pck` for a single language), saving tens of gigabytes without altering `.blk` packaging.
  * **Long-term (once targeting a frozen final version):** Map the static dependency graph of *AssetBundles*/`.blk` files per nation, character, and era so only content required for the active `TimelinePhase` is needed.
