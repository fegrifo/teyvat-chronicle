# 05 — Playbook: Live Telemetry, Spatial Objects, and Clean-Room Implementation (v7.2.0)

This document records what was validated in practice during the development of the object-oriented + telemetry workflow in `teyvat-chronicle`, serving as a quick reference for future features and contributions.

---

## 1. Object-Oriented Spatial Engine (`ObjectWorld` / `SceneGrid`)

- **Implementation:** [`crates/core/src/object_world.rs`](../../crates/core/src/object_world.rs)
- **What worked:**
  - `SceneGrid::from_groups` indexes spawns from `Scripts/Scene/3` into a 2D grid (`SPATIAL_CELL_SIZE = 128.0`) with **`O(1)`** neighbor lookup (`query_nearby` reusing an internal buffer).
  - `ObjectWorld::tick_position` updates the player's position, checks objects within radius (`dist_sq_xz <= radius_sq`), and fires each trigger only once (`fired_triggers`).
  - `PlayerRuntimeObject::save_to_file` writes JSON atomically (`tmp` -> `rename`).
- **Critical lesson (KCP Handshake Performance):**
  - `Scripts/Scene/3` contains **17,894 `.lua` files**. Reading them synchronously inside `V72Session::new()` blocked the server UDP thread and caused repeated `KCP_HANDSHAKE_CONNECT` timeouts.
  - **Validated fix:** load `SceneGrid` once in a **background thread** and store it in `OnceLock<SceneGrid>` ([`ensure_scene3_grid_async`](../../crates/protocol/src/v7_2.rs)), keeping the KCP handshake in microseconds.

---

## 2. Live Telemetry + Quest Marker Logger (`.md`)

- **Implementation:** [`crates/protocol/src/v7_2.rs`](../../crates/protocol/src/v7_2.rs), [`crates/protocol/src/http.rs`](../../crates/protocol/src/http.rs), and the `Ctrl+K` overlay (`Astrolabe.dll`).
- **What worked:**
  - Continuous decoding of `(X, Y, Z)` directly from `UnionCmdNotify (24007)` -> `CombatInvocationsNotify (5791)` -> `EntityMoveInfo` -> `MotionInfo.pos` (`wire_type = 5`, `f32` via `wire::read_f32_fields`).
  - **Critical lesson (7.2.0 Enum):** in `7.2.0` `CombatTypeArgument.proto`, `ENTITY_MOVE` is **`7`** (and `SYNC_ENTITY_POSITION` is `8`), not `11`.
  - Route `GET /chronicle/state` exposes live JSON (`uid`, `scene_id`, `pos`, `nearby`, `recent_rx`) consumed by the `Ctrl+K` overlay.
  - Route `GET /chronicle/mark?quest=...&kind=...&note=...` appends structured markers to [`docs/markers/quests_scene_3.md`](markers/quests_scene_3.md), cross-referencing the real coordinate with nearby `group_id`/`config_id` entries in `SceneGrid` (validated in-game at `x=2740.35, y=194.51, z=-1720.01`).

---

## 3. Clean-Room Interactive Object (Beach Chest)

- **Validated target:** place a chest near the beach containing **Festering Desire**, 4★ artifacts, and ores using only local resource data + minimal `7.2.0` protocol bridge.
- **Local data lookup (`v7.2/resources/ExcelBinOutput/`):**
  - Weapon: `11413` (*Festering Desire*, 4★, `UI_EquipIcon_Sword_Magnum`) in `WeaponExcelConfigData.json`.
  - 4★ Artifacts: `51440` (Flower) and `51420` (Plume) in `ReliquaryExcelConfigData.json`.
  - Ores: `104003`, `101003`, `101002` in `MaterialExcelConfigData.json`.
  - Chest gadget: `70211121` in `GadgetExcelConfigData.json`.
- **Critical lesson (Gadget Spawns in 7.2.0):**
  - Sending only `gadget_id` + `motion_info` did not render the chest on the client.
  - Including `EntityAuthorityInfo` (`ability_info`, `renderer_changed_info`, `ai_info.is_ai_open = true`, `born_pos`), `PropPair` (`PROP_LEVEL = 4001`), `group_id`/`config_id`, and `VisionType = VISION_MEET (1)` in `SCENE_ENTITY_APPEAR_NOTIFY (4469)` during `POST_ENTER_SCENE_REQ` was required.
- **Observed interaction flow:**
  - `GADGET_INTERACT_REQ (1891)` -> `GADGET_STATE_NOTIFY (4303)` (`gadget_state = 102`, `is_enable_interact = false`) + `STORE_ITEM_CHANGE_NOTIFY (7608)` + `ITEM_ADD_HINT_NOTIFY (5662)` + `GADGET_INTERACT_RSP (20297)`.

---

## 4. Data-Driven Quest Engine (`BinOutput/Quest/*.json`)

- **Implementation:** [`RealQuestEngine`](../../crates/core/src/quest_orchestrator.rs) + `7.2.0` bridge in [`crates/protocol/src/v7_2.rs`](../../crates/protocol/src/v7_2.rs).
- **Local data lookup (`~/.local/share/teyvat-chronicle/v7.2/resources/`):**
  1. **Order and prerequisites:** read `BinOutput/Quest/{id}.json` (`subQuests[].order`, `acceptCond` with `QUEST_COND_STATE_EQUAL`, `finishCond`, `finishExec`, `gainItems`).
  2. **Dialogues & talks:** cross-reference `QUEST_CONTENT_COMPLETE_TALK` IDs with `ExcelBinOutput/TalkExcelConfigData.json` and `BinOutput/Talk/`.
  3. **Prologue sequence:** `350` (`35001`) -> `351` (`35104` -> `35100` -> `35107`/`35101` -> `35106` teleport `[3, 6]` -> `35105`/`35103` -> `35102`) -> `352` (`35200..35205`, where `35205` executes `QUEST_EXEC_UNLOCK_POINT [3, 7]`, `QUEST_EXEC_UNLOCK_AREA [3, 1]`, and `QUEST_EXEC_CHANGE_AVATAR_ELEMET [7, 0]`) -> `353` (`35301..35311`) -> `355` (Dvalin/Venti) -> `354` (`35402` grants Amber `itemId 1021` -> `10000021`).
- **Critical lesson (7.2.0 Proto Fields):**
  - In `ADD_QUEST_CONTENT_PROGRESS_REQ (6284)`, the observed fields are `add_progress = 1`, `content_type = 11` (fallback `9`), `param = 13`.
  - Dispatched types: `2 = CompleteTalk`, `4 = FinishPlot`, `6 = TriggerFire`, `23|116 = UnlockTransPoint`, `107 = SkillUsed`, plus `EVT_DO_SKILL_SUCC_NOTIFY (21893)` (`skill_id = 14`) and `NPC_TALK_REQ`.
- **Definitive `skill_depot_id` constraint:**
  - `700`/`500` do not exist in `AvatarSkillDepotExcelConfigData.json`.
  - `701`/`501` hide `E`/`Q` on the HUD, but block basic physical sword attacks in the `7.2.0` client.
  - `702`/`703` (Lumine) and `502`/`503` (Aether) belong to other elements.
  - **Adopted pattern:** keep `704`/`504` with only `&[100553]`/`&[100543]` in `skill_level_map` and block `10067`/`10068` server-side in `EVT_DO_SKILL_SUCC_NOTIFY` until `35205`.
- **Data-Driven Combat + Reference Telemetry (`MonsterDatabase` + `COMBAT_EVT_BEING_HIT`):**
  - Real monster stats (`max_hp`, `atk`, `def`, `physical_res`) and Traveler normal-attack Motion Values (`ProudSkillExcelConfigData.json` group `731`) are loaded from `ExcelBinOutput/` via [`crates/core/src/combat.rs`](../../crates/core/src/combat.rs).
  - **Critical lesson (`UnionCmdNotify` + `AttackResult` in `7.2.0`):** `UnionCmdNotify.cmd_list` is **field `12`** (not `10`), carrying `CombatInvokeEntry` with `argument_type = 1` (`COMBAT_EVT_BEING_HIT`), containing `EvtBeingHitInfo.attack_result (12)` (`attacker_id = 1`, `defense_id = 4`, `damage = 14`).
  - **Reference S->C `7.2.0` opcodes (see `docs/07-known-failures-and-ground-truth.md` for live discrepancies):**
    - `COMBAT_INVOCATIONS_NOTIFY = 5791`
    - `ENTITY_FIGHT_PROP_UPDATE_NOTIFY = 23211`
    - `ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY = 2257`
    - `LIFE_STATE_CHANGE_NOTIFY = 7450` / `SCENE_ENTITY_DISAPPEAR_NOTIFY = 1530`
    - `AVATAR_LIFE_STATE_CHANGE_NOTIFY = 21416`
    - `WORLD_PLAYER_DIE_NOTIFY = 4889` / `WORLD_PLAYER_REVIVE_REQ = 21369` / `WORLD_PLAYER_REVIVE_RSP = 22826`
  - **Zero friendly-fire / self-damage filter (`is_valid_player_hit_target`):** hits where `target_entity_id == attacker_entity_id`, targeting active avatars, dead entities (`hp <= 0`), or originating from `10067`/`10068` before Statue `[3, 7]` (`!has_anemo`) are discarded.
  - **Live observations:**
    - `cmd_id=20121` confirmed as `ClientAbilityInitFinishNotify`.
    - `cmd_id=1724` (`SceneEntityDrownReq`): `7.2.0` client sends `entity_id` in field `4`.
    - `cmd_id=28691` (`SetUpAvatarTeamReq`): captured with `team_id = 6`, `cur_avatar_guid = 13`, `avatar_team_guid_list = 15`; answered with `SCENE_TEAM_UPDATE_NOTIFY (1144)` + `SET_UP_AVATAR_TEAM_RSP`.
    - **HTTPS Dispatch / Error `4201` in `teyvat-launcher`:** `serve` in `crates/launcher/src/main.rs` must start `serve_http_dispatch_with_tls` on port `44300` (using `build_local_tls_context()`), alongside HTTP on `8088`, proxy on `8888`, and KCP UDP on `22102`.

---

## 5. `Spawns.json` / `GadgetSpawns.json` & Chest Respawn Rules

- **Implementation:** [`SceneGrid::from_spawn_json_files`](../../crates/core/src/object_world.rs), [`classify_chest_gadget`](../../crates/core/src/object_world.rs), and proximity sync in [`V72Session::sync_nearby_world_chests_at`](../../crates/protocol/src/v7_2.rs).
- **Rules applied:**
  - `Spawns.json` and `GadgetSpawns.json` (in `v7.2/resources/Spawns/`) load in the background into `SCENE_3_GRID`.
  - Chests `70211101..=70211119` grant at least **5 Primogems** (`201`) and respawn in **2 days** (`172_800s`), same as `70211121..=70211129`.
  - 20+ Primogem chests and Remarkable (green) chests never respawn (`respawn_secs = None`).

---

## 6. Standard Checklist for Adding Features

1. **Mark or locate coordinates** via the `Ctrl+K` overlay (`/chronicle/mark`) -> check `docs/markers/quests_scene_<id>.md`.
2. **Inspect local IDs** in `ExcelBinOutput/` JSONs and groups in `Scripts/Scene/`.
3. **Model the clean-room rule** in `teyvat-core` (state, position, radius, reward/effect, persistence).
4. **Wire the minimal protocol bridge** in `v7_2.rs` and validate with `cargo test --workspace`.
