# 07 — Observed Failures & Ground Truth (`7.2.0`)

An objective record of everything that **does not work yet** in the current state of the project, separating on-screen behavior, live runtime telemetry (`native_bridge.log` + server KCP logs), and static evidence extracted from `GenshinImpact.exe` (`7.2.0`).

---

## 1. Visual Combat, Monster HP Bars, and Monster Death (Beach Slime `0x02001430`)

### What fails on screen
- The Slime attacks the player (`CombatInvoke arg_type=9` and `arg_type=19` arrive at the server), but:
  1. The **Slime's HP bar does not decrease** when hit.
  2. **Floating damage numbers do not appear**.
  3. The **death animation does not play** and the **Slime does not disappear** from the screen.
  4. After 2 hits, the server zeros HP (`hp=0.0/74.1`), marks the Slime dead, and ignores subsequent client hits — leaving the Slime visually **immortal** on screen and still attacking.

### Evidence from logs and the `7.2.0` binary
- **`23211` (`EntityFightPropUpdateNotify`):**
  - `pkt:23211_handler @ 0x14aa4d8c0` received `eid(0x20)=0x02001430` and `map(0x18)=0x70008c07c80`.
  - Tested in [`build_entity_fight_prop_pair_notify`](../crates/protocol/src/v7_2.rs#L2299-L2309) with `fight_prop_map` on both field `7` and field `10` (candidate `0x14a2bf380`). **Neither updated the Slime's HP bar on screen.**
  - Why `0x14aa4d8c0` → `0x1490f5da0` does not reflect `CUR_HP` on the monster's HP bar remains open.
- **`2257` (`EntityFightPropChangeReasonNotify`):**
  - `pkt:2257_handler @ 0x14aa4e670` received `eid(0x40)=0x02001430`, `inner(0x28)=0x0`, `f10=0x20000000001`.
  - Class `OFJJKLDK` (`0x500029bd060`, `TypeInfo` `0x1458b9d70` mapped in the `cmd_id=0x8d1` table) has `MergeFrom` at `0x154204e60` using a `u16` bitmask (`r15d - 0x5d16`) + `EncUint`/`EncFloat` + S-box (`0x14aefcdf0`), though that hook fired only once at boot (`pos=0 bytes=[]`), not on incoming KCP packets.
  - The current `prop_delta` and `reason` fields in [`build_entity_fight_prop_change_reason_notify`](../crates/protocol/src/v7_2.rs#L2352-L2370) do not produce damage numbers or visual HP changes.
- **`7450` (`LifeStateChangeNotify`):**
  - Initially had swapped tags (`entity_id` on field `10` landed at `+0x3c` and `+0x4c` stayed `0`).
  - After updating [`build_life_state_change_notify`](../crates/protocol/src/v7_2.rs#L2372-L2398) to the layout extracted from `0x150656640` (`entity_id` = field `4`, `source_entity_id` = field `7`, `die_type` = field `9`, `life_state` = field `10`), `pkt:7450_handler @ 0x14aa4df00` confirmed `life_state(0x3c)=2 eid(0x4c)=0x02001430 flag=33559600`.
  - **Even with `+0x3c = 2` and `+0x4c = 0x02001430`, the Slime did not die on screen** (indicating dependency on another field such as `die_type`/client-side zero HP, or internal rejection inside `0x154cc22c0` → `0x149d29a70`).
- **`1530` (`SceneEntityDisappearNotify`):**
  - `pkt:1530_handler @ 0x14aa4de60` logged `cnt=1 first_eid=0x02001430`, but **`type(0x28)=1`**, even though the server sent `disappear_type = 6` (`VISION_DIE`) on field `4` in [`build_entity_disappear_notify`](../crates/protocol/src/v7_2.rs#L1362-L1374).
  - This proves field `4` does not map to `+0x28` (`disappear_type`) in `1530` on `7.2.0` and/or `1530_handler` is not executing despawn in `0x154cbfef0`.

---

## 2. World Chests and Gadgets (`4469` / `4303`)

- **What fails on screen:** No chests are populated/interactable in the open world.
- **Evidence:** `pkt:4303_handler @ 0x14b32f180` (`GADGET_STATE_NOTIFY`) never fired during tests (`0` hits).
- **Open cause:** [`build_gadget_appear_notify`](../crates/protocol/src/v7_2.rs#L938-L995) and `SceneGadgetInfo` were built using reference tags and have not been validated against `7.2.0` `MergeFrom` for `SceneGadgetInfo` / `GadgetStateNotify`, and `GadgetSpawns.json` / `SCENE_3_GRID` streaming is not yet producing valid interactable gadgets on the client.

---

## 3. Statue of the Seven, Quests, and Progression (`7876` / `9454` / `25666`)

- **What fails on screen:** The Statue of the Seven does not unlock interaction/resonance; the expected prologue quest event sequence does not execute end-to-end.
- **Known gaps:**
  - `QUEST_LIST_NOTIFY` (`7876`, hits at `0x153484d58`)
  - `SCENE_POINT_UNLOCK_NOTIFY` (`9454`, hit at `0x153a4ca36`)
  - `AVATAR_SKILL_DEPOT_CHANGE_NOTIFY` (`25666`, hits at `0x150809db0`)
  - None of these packets have had their field numbers and required fields validated against `7.2.0` `MergeFrom` implementations, nor has the full quest state sequence that unlocks the Statue been reproduced faithfully.

---

## 4. Current Artifacts & Workspace State

- **Decrypted metadata dump on disk (not in repo):** `~/.local/share/teyvat-chronicle/client-runtime/metadata_decrypted_7.2.0.bin` (`49,336,320` bytes, base `0x50000001000`).
- **Active packet probes in [crates/native-bridge/src/lib.rs](../crates/native-bridge/src/lib.rs):** `2257_MergeFrom`, `2257_handler`, `23211_handler`, `7450_handler`, `4303_handler`, `1530_handler`.
- **Modifications in [crates/protocol/src/v7_2.rs](../crates/protocol/src/v7_2.rs):** `7450` adjusted to fields `4, 7, 9, 10` and `23211` switched to field `10` (both insufficient on their own to update HP or kill the Slime on screen).
