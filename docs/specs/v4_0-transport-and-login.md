# Relatório Clean-Room: Transporte KCP, Cifra XOR e Fluxo de Login (`4.0.0`)

> **Origem:** Especificação funcional gerada a partir do Ambiente A (pesquisa isolada), sem cópia de código-fonte de terceiros.

## 1. Handshake UDP (Pré-KCP)

O cliente envia um datagrama UDP de **20 bytes** em big-endian:
* `[0..4]` `magic_head`: `0x000000FF` (Connect), `0x00000145` (Accept), `0x00000194` (Disconnect)
* `[4..8]` `conv`: ID de conversa KCP (0 na requisição inicial; atribuído pelo servidor no Accept)
* `[8..12]` `token`: Token de sessão KCP
* `[12..16]` `data`: Identificador/enet enviado pelo cliente e ecoado pelo servidor
* `[16..20]` `magic_tail`: `0xFFFFFFFF` no Connect, `0x14514545` no Accept

## 2. Segmentos KCP (24 bytes de cabeçalho, little-endian)

Após o handshake, todos os datagramas carregam um ou mais segmentos KCP:
* `conv` (`u32`), `cmd` (`u8`: `81`=PUSH, `82`=ACK, `83`=WASK, `84`=WINS), `frg` (`u8`: fragmentos restantes), `wnd` (`u16`), `ts` (`u32`), `sn` (`u32`), `una` (`u32`), `len` (`u32`), seguidos por `len` bytes de payload.
* Quando `frg > 0`, os fragmentos consecutivos de `PUSH` devem ser remontados até `frg == 0` antes de entregar o frame completo ao decodificador de pacotes.

## 3. Enquadramento de Pacotes e Cifra XOR

* Todo frame remontado é cifrado por XOR byte a byte (`buf[i] ^= key[i % key.len()]`).
* **Transição de chave:**
  * Estado inicial (`WAITING_FOR_TOKEN`): usa a **chave de dispatch** para decodificar `GetPlayerTokenReq` e cifrar `GetPlayerTokenRsp`.
  * Após `GetPlayerTokenRsp` (que envia o `secret_key_seed: u64`), a sessão deriva uma chave XOR de **4096 bytes** via MT19937-64:
    1. `mt.seed(seed)`
    2. `mt.seed(mt.next_u64())`
    3. Descartar 1 `mt.next_u64()`
    4. Preencher 512 × `u64` em big-endian (`4096` bytes).
  * Pacotes subsequentes usam essa chave de sessão (exceto respostas marcadas explicitamente com flag de dispatch).
* **Layout do frame descriptografado (big-endian):**
  * `0x4567` (`u16`), `cmd_id` (`u16`), `header_len` (`u16`), `body_len` (`u32`), `header`, `body`, `0x89AB` (`u16`).

## 4. Sequência de Login e Entrada em Cena (`4.0.0`)

1. `GetPlayerTokenReq (21228)` → `GetPlayerTokenRsp (2407)`
2. `PlayerLoginReq (25842)` → `PlayerLoginRsp (29665)` + `PlayerDataNotify (2051)` + `StoreWeightLimitNotify (22706)` + `PlayerStoreNotify (4667)` + `AvatarDataNotify (29811)` + `OpenStateUpdateNotify (9279)` + `PlayerEnterSceneNotify (2783)`
3. `EnterSceneReadyReq (5011)` → `EnterSceneReadyRsp (4744)`
4. `SceneInitFinishReq (6923)` → `SceneInitFinishRsp (3805)`
5. `EnterSceneDoneReq (28690)` → `EnterSceneDoneRsp (24814)`
6. `PostEnterSceneReq (5606)` → `PostEnterSceneRsp (7880)`

## 5. Mapeamento de Campos Protobuf Verificados (`4.0.0`)

* **`PacketHead`**: `packet_id=1`, `client_sequence_id=3`, `enet_channel_id=4`, `enet_is_reliable=5`, `sent_ms=6`, `user_id=11`, `user_session_id=13`.
* **`GetPlayerTokenRsp (2407)`**: `is_guest=2`, `account_uid=3`, `retcode=4`, `platform_type=5`, `uid=7`, `secret_key_seed=13`, `security_cmd_buffer=15`, `channel_id=259`, `client_version_random_key=678`, `reg_platform=1241`.
* **`PlayerLoginRsp (29665)`**: `game_biz=4`, `ability_hash_code=5`, `retcode=8`, `client_data_version=12`, `is_use_ability_hash=14`, `total_tick_time=262`.
* **`PlayerEnterSceneNotify (2783)`**: `target_uid=1`, `world_level=4`, `scene_begin_time=5`, `type=6`, `enter_scene_token=7`, `prev_scene_id=9`, `scene_id=10`, `prev_pos=12`, `pos=14` (`Vector { x=1, y=2, z=3 }`), `is_first_login_enter_scene=164`, `enter_reason=670`, `world_type=1327`, `scene_transaction=1319`.
* **`AvatarDataNotify (29811)`**: `cur_avatar_team_id=2`, `avatar_list=3`, `owned_costume_list=5`, `backup_avatar_team_order_list=7`, `avatar_team_map=13`, `owned_flycloak_list=14`, `choose_avatar_guid=15`.
  * `AvatarInfo`: `avatar_id=1`, `guid=2`, `life_state=4`, `equip_guid_list=5`, `talent_id_list=6`, `skill_depot_id=11`.
  * `AvatarTeam`: `team_name=1`, `avatar_guid_list=4`.
* **`StoreWeightLimitNotify (22706)`**: `furniture_count_limit=1`, `weight_limit=2`, `store_type=4`, `weapon_count_limit=10`, `reliquary_count_limit=11`, `material_count_limit=14`.
* **`PlayerStoreNotify (4667)`**: `weight_limit=5`, `item_list=6`, `store_type=8`.
* **`SceneEntityAppearNotify (24016)`**: `appear_type=5`, `entity_list=7`, `param=15`.
  * `SceneEntityInfo`: `entity_type=1` (`1`=Avatar, `2`=Monster, `4`=Gadget), `entity_id=2`, `name=3`, `motion_info=4`, `life_state=7`, `avatar=10`, `monster=11`, `gadget=13`.
  * `SceneAvatarInfo`: `uid=1`, `avatar_id=2`, `guid=3`, `peer_id=4`, `wearing_flycloak_id=17`.
  * `SceneMonsterInfo`: `monster_id=1`, `group_id=2`, `config_id=3`, `authority_peer_id=5`, `is_elite=7`.
  * `SceneGadgetInfo`: `gadget_id=1`, `group_id=2`, `config_id=3`, `is_enable_interact=10`.
  * `MotionInfo`: `pos=1`, `rot=2`, `speed=3`, `state=4`.
* **`GetGachaInfoRsp (23881)`**: `retcode=2`, `gacha_info_list=3`, `is_under_minors_restrict=5`, `is_under_general_restrict=7`, `dailyGachaTimes=9`, `gachaRandom=12`.
  * `GachaInfo`: `gachaType=1`, `begin_time=3`, `schedule_id=5`, `tenCostItemId=6`, `end_time=7`, `tenCostItemNum=8`, `costItemId=13`, `leftGachaTimes=15`.
* **`SceneTransToPointReq (26498)` / `Rsp (28443)`**: Req (`scene_id=4`, `point_id=12`) → Rsp (`retcode=2`, `point_id=5`, `scene_id=14`).
* **`GadgetInteractReq (9254)` / `Rsp (29895)`**: Req (`resin_cost_type=5`, `gadget_id=6`, `ui_interact_id=7`, `gadget_entity_id=11`, `op_type=13`) → Rsp (`op_type=5`, `gadget_id=8`, `retcode=10`, `interact_type=11`, `gadget_entity_id=12`).
* **`DoGachaReq (6499)` / `Rsp (25647)`**: Req (`gacha_type=3`, `gacha_schedule_id=5`, `gacha_random=6`, `gacha_times=8`, `gacha_tag=15`) → Rsp (`retcode=2`, `gacha_times=5`, `gacha_item_list=6`, `gacha_schedule_id=13`, `gacha_type=14`).
  * `GachaItem`: `is_flash_card=2`, `gacha_item=4` (`ItemParam { item_id=1, count=2 }`), `is_gacha_item_new=6`.
* **`PlayerSetPauseReq (4448)` / `Rsp (1771)`**: Req (`is_paused=11`) → Rsp (`retcode=3`).
* **`PlayerApplyEnterMpNotify (5296)`**: `src_app_id=5`, `src_thread_index=8`, `src_player_info=14`.
