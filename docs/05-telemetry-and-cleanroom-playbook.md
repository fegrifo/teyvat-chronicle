# Playbook: Telemetria ao Vivo, Objetos Espaciais e Implementação Clean-Room (v7.2.0)

Este documento registra o que foi validado na prática durante o desenvolvimento do fluxo orientado a objetos + telemetria em `teyvat-chronicle`, servindo de referência rápida para futuras funcionalidades e contribuições.

---

## 1. Motor Espacial Orientado a Objetos (`ObjectWorld` / `SceneGrid`)

- **Implementação:** [`crates/core/src/object_world.rs`](../../crates/core/src/object_world.rs)
- **O que funcionou:**
  - `SceneGrid::from_groups` indexa spawns de `Scripts/Scene/3` em uma grade 2D (`SPATIAL_CELL_SIZE = 128.0`) com busca de vizinhos em **`O(1)`** (`query_nearby` reutilizando buffer interno).
  - `ObjectWorld::tick_position` atualiza a posição do jogador, verifica objetos dentro do raio (`dist_sq_xz <= radius_sq`) e dispara cada trigger apenas uma vez (`fired_triggers`).
  - `PlayerRuntimeObject::save_to_file` grava o estado em JSON de forma atômica (`tmp` -> `rename`), sem depender de SQLite/MongoDB.
- **Lição crítica (Performance no Handshake KCP):**
  - `Scripts/Scene/3` possui **17.894 arquivos `.lua`**. Ler esses arquivos de forma síncrona dentro de `V72Session::new()` bloqueou a thread UDP do servidor e causou timeout repetido no `KCP_HANDSHAKE_CONNECT`.
  - **Solução validada:** carregar o `SceneGrid` em **background thread** uma única vez e armazená-lo em `OnceLock<SceneGrid>` ([`ensure_scene3_grid_async`](../../crates/protocol/src/v7_2.rs)), mantendo o handshake KCP em microssegundos.

---

## 2. Telemetria ao Vivo + Registrador de Quests (`.md`)

- **Implementação:** [`crates/protocol/src/v7_2.rs`](../../crates/protocol/src/v7_2.rs), [`crates/protocol/src/http.rs`](../../crates/protocol/src/http.rs) e overlay `Ctrl+K` (`Astrolabe.dll`).
- **O que funcionou:**
  - Decodificação contínua de posição `(X, Y, Z)` diretamente de `UnionCmdNotify (24007)` -> `CombatInvocationsNotify (5791)` -> `EntityMoveInfo` -> `MotionInfo.pos` (`wire_type = 5`, `f32` via `wire::read_f32_fields`).
  - **Lição crítica (Enum 7.2.0):** em `CombatTypeArgument.proto` da versão 7.2.0, `ENTITY_MOVE` é **`7`** (e `SYNC_ENTITY_POSITION` é `8`), não `11`.
  - Rota `GET /chronicle/state` expõe JSON ao vivo (`uid`, `scene_id`, `pos`, `nearby`, `recent_rx`) consumido em background pelo overlay `Ctrl+K`.
  - Rota `GET /chronicle/mark?quest=...&kind=...&note=...` grava marcações estruturadas em [`docs/markers/quests_scene_3.md`](markers/quests_scene_3.md), cruzando automaticamente a coordenada real com os `group_id`/`config_id` próximos no `SceneGrid` (validado in-game em `x=2740.35, y=194.51, z=-1720.01`).

---

## 3. Implementação Clean-Room de Objeto Interativo (Baú da Praia)

- **Objetivo validado:** posicionar um baú perto da praia contendo a **Espada Pútrida (*Festering Desire*)**, artefatos 4★ e minérios, usando apenas dados locais + ponte mínima no protocolo 7.2.0.
- **Consulta nos dados locais (`v7.2/resources/ExcelBinOutput/`):**
  - Arma: `11413` (*Espada Pútrida*, 4★, `UI_EquipIcon_Sword_Magnum`) em `WeaponExcelConfigData.json`.
  - Artefatos 4★: `51440` (Flor) e `51420` (Pena) em `ReliquaryExcelConfigData.json`.
  - Minérios: `104003`, `101003`, `101002` em `MaterialExcelConfigData.json`.
  - Gadget do baú: `70211121` em `GadgetExcelConfigData.json`.
- **Lição crítica (Spawn de Gadgets no 7.2.0):**
  - Apenas `gadget_id` + `motion_info` não renderizou o baú no cliente.
  - **O que fez funcionar:** incluir `EntityAuthorityInfo` (`ability_info`, `renderer_changed_info`, `ai_info.is_ai_open = true`, `born_pos`), `PropPair` (`PROP_LEVEL = 4001`), `group_id`/`config_id` e `VisionType = VISION_MEET (1)` em `SCENE_ENTITY_APPEAR_NOTIFY (4469)` durante `POST_ENTER_SCENE_REQ`.
- **Fluxo de interação validado in-game:**
  - `GADGET_INTERACT_REQ (1891)` -> `GADGET_STATE_NOTIFY (4303)` (`gadget_state = 102`, `is_enable_interact = false`) + `STORE_ITEM_CHANGE_NOTIFY (7608)` + `ITEM_ADD_HINT_NOTIFY (5662)` + `GADGET_INTERACT_RSP (20297)`.

---

## 4. Motor Real de Quests Baseado em Dados (`BinOutput/Quest/*.json`)

- **Implementação:** [`RealQuestEngine`](../../crates/core/src/quest_orchestrator.rs) + ponte 7.2.0 em [`crates/protocol/src/v7_2.rs`](../../crates/protocol/src/v7_2.rs).
- **Métodos de consulta nos dados locais (`~/.local/share/teyvat-chronicle/v7.2/resources/`):**
  1. **Ordem e pré-requisitos:** consultar `BinOutput/Quest/{id}.json` (`subQuests[].order`, `acceptCond` com `QUEST_COND_STATE_EQUAL`, `finishCond`, `finishExec`, `gainItems`).
  2. **Diálogos e falas:** cruzar IDs de `QUEST_CONTENT_COMPLETE_TALK` com `ExcelBinOutput/TalkExcelConfigData.json` e `BinOutput/Talk/`.
  3. **Sequência real validada do Prólogo:** `350` (`35001`) -> `351` (`35104` -> `35100` -> `35107`/`35101` -> `35106` teleporte `[3, 6]` -> `35105`/`35103` -> `35102`) -> `352` (`35200..35205`, onde `35205` executa `QUEST_EXEC_UNLOCK_POINT [3, 7]`, `QUEST_EXEC_UNLOCK_AREA [3, 1]` e `QUEST_EXEC_CHANGE_AVATAR_ELEMET [7, 0]`) -> `353` (`35301..35311`) -> `355` (Dvalin/Venti) -> `354` (`35402` concede Amber `itemId 1021` -> `10000021`).
- **Lição crítica (Campos Proto 7.2.0):**
  - Em `ADD_QUEST_CONTENT_PROGRESS_REQ (6284)`, os campos reais são `add_progress = 1`, `content_type = 11` (fallback `9`), `param = 13`.
  - Os tipos despachados são `2 = CompleteTalk`, `4 = FinishPlot`, `6 = TriggerFire`, `23|116 = UnlockTransPoint`, `107 = SkillUsed`, além de `EVT_DO_SKILL_SUCC_NOTIFY (21893)` (`skill_id = 14`) e `NPC_TALK_REQ`.
- **Validação:** teste unitário `real_quest_engine_advances_in_exact_order` garantindo bloqueio de eventos fora de ordem, desbloqueio da Estátua/Anemo em `35205` e entrada da Amber em `35402`.
- **Restrição definitiva de `skill_depot_id` (Não testar outros depots):**
  - `700`/`500` não existem em `AvatarSkillDepotExcelConfigData.json`.
  - `701`/`501` ocultam `E`/`Q` no HUD, mas bloqueiam os ataques físicos básicos de espada no cliente 7.2.0.
  - `702`/`703` (Lumine) e `502`/`503` (Aether) pertencem a outros elementos (Pyro/Hydro).
  - **Padrão adotado:** manter `704`/`504` com apenas `&[100553]`/`&[100543]` no `skill_level_map` e bloqueio server-side de `10067`/`10068` em `EVT_DO_SKILL_SUCC_NOTIFY` até `35205`.
- **Combate Data-Driven + Fluxo `LunaGC_7.2.0` (`MonsterDatabase` + `COMBAT_EVT_BEING_HIT`):**
  - Atributos reais de monstros (`max_hp`, `atk`, `def`, `physical_res`) e *Motion Values* do ataque normal do Viajante (`ProudSkillExcelConfigData.json` grupo `731`) são carregados de `ExcelBinOutput/` via [`crates/core/src/combat.rs`](../../crates/core/src/combat.rs).
  - **Lição crítica (`UnionCmdNotify` + `AttackResult` na `7.2.0`):** em `capyb2222/LunaGC_7.2.0`, `UnionCmdNotify.cmd_list` é o **campo `12`** (não `10`), onde chegam os `CombatInvokeEntry` com `argument_type = 1` (`COMBAT_EVT_BEING_HIT`), trazendo `EvtBeingHitInfo.attack_result (12)` (`attacker_id = 1`, `defense_id = 4`, `damage = 14`).
  - **Opcodes S->C `7.2.0` verificados (`PacketOpcodes.java`):**
    - `ENTITY_FIGHT_PROP_UPDATE_NOTIFY = 23211` (`entity_id = 5`, `fight_prop_map = 7`) e `ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY = 2257` (`entity_id = 8`, `prop_delta = 10`, `prop_type = 15`, `change_hp_reason = 2`) atualizam a barra de HP do monstro (e do avatar quando atingido por monstro).
    - `LIFE_STATE_CHANGE_NOTIFY = 7450` (`source_entity_id = 7`, `entity_id = 10`, `life_state = 13` com `LIFE_DEAD = 2`) dispara a animação de morte antes do `SCENE_ENTITY_DISAPPEAR_NOTIFY (1530)` atrasado (`~1.8s`).
    - `25422` (`EvtAiSyncCombatThreatInfoNotify`) e `9308` (`EntityAiSyncNotify`) são sincronização de ameaça/IA, não pacotes de dano.
  - **Bloqueio de Auto-Dano / Fogo Amigo Zero (`is_valid_player_hit_target`):** qualquer hit em que `target_entity_id == attacker_entity_id`, ou direcionado a avatares (`0x01...`/`0x08...` ou avatares ativos), entidades mortas (`hp <= 0`), ou originado de `10067`/`10068` antes da Estátua `[3, 7]` (`!has_anemo`) é descartado imediatamente.
  - **Pacotes observados durante combate (`task-5035`/`task-5160`):** `20121` (`ABILITY_INVOCATIONS_NOTIFY` para `0x02001430`), `9194` (campo `6 = 0x02001430`), `4111`/`9775` (`10000007` = `avatar_id` da Lumine).
  - **Opcodes `7.2.0` mapeados via `LunaGC_7.2.0` (`PacketOpcodes.java` / `.proto`):**
    - `COMBAT_INVOCATIONS_NOTIFY = 5791` (`ForwardType` `1|4` ecoado em `collect_union_combat_forward_echoes` para números de dano flutuantes na tela).
    - `ENTITY_FIGHT_PROP_UPDATE_NOTIFY = 23211` (`entity_id = 5`, `fight_prop_map = 7`, `1010 = CUR_HP`).
    - `ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY = 2257` (`reason = 1`, `change_hp_reason = 2` [1=Avatar, 2=Monster, 5=Fall, 6=Drown], `entity_id = 8`, `prop_delta = 10`, `prop_type = 15`).
    - `LIFE_STATE_CHANGE_NOTIFY = 7450` (`source_entity_id = 7`, `die_type = 9`, `entity_id = 10`, `life_state = 13` [`2 = LIFE_DEAD`]; `SCENE_ENTITY_DISAPPEAR_NOTIFY = 1530` atrasado em `1800ms` para animação de morte).
    - `AVATAR_LIFE_STATE_CHANGE_NOTIFY = 21416` (`source_entity_id = 1`, `die_type = 3`, `life_state = 11`, `avatar_guid = 12`).
    - `WORLD_PLAYER_DIE_NOTIFY = 4889` (`gadget_id = 4`, `die_type = 5` [1=Monster, 3=Fall, 4=Drawn], `monster_id = 8`, `murderer_entity_id = 20002`), `WORLD_PLAYER_REVIVE_REQ = 21369`, `WORLD_PLAYER_REVIVE_RSP = 22826`.
  - **Calibração Slime Hydro (`ConfigAbility_Monster_Slime_Water.json`):** `Slime_Water_02_NormalAtk` possui `damagePercentage = 1.0` (`atk * 1.0` aplicado em `handle_being_hit_event` quando `client_damage == 0`).
  - **Queda & Afogamento (`apply_fall_and_drown_check`):** `MOTION_LAND_SPEED (38)` seguido de `MOTION_FALL_ON_GROUND (20)` em `<= 200ms` aplica dano de queda (`speed_y < -15.0`); natação (`14..=17`) com `stamina == 0` aplica dano fatal de afogamento (`die_type = 4`).
  - **Evidência em Teste Ao Vivo (`task-5644`):**
    - Golpes na praia contra `0x02001430` bateram exatamente com o cálculo do cliente (`dmg=8.1 client_dmg=8.1 hp=66.0/74.1` até `hp=8.7/74.1`).
    - Ataque do Slime Hydro aplicou `AvatarHit dmg=15.8 hp=0.0` -> `4889` (`WORLD_PLAYER_DIE_NOTIFY`) -> `21369` (`WORLD_PLAYER_REVIVE_REQ`) -> revive na praia.
    - Afogamento aplicou `EnvDmg die_type=4 dmg=911.8 hp=0.0/911.8` -> `4889` -> `21369` -> revive.
  - **Evidência em Teste Ao Vivo (`task-5785` — Pós-Port Modular):**
    - `SceneGrid` populou o mundo sem quebrar o prólogo (`35104 -> 35200`, 8 hits no Slime Hydro `0x02001430` até `0.0/74.1`).
    - **`cmd_id=20121`** confirmado como `ClientAbilityInitFinishNotify` (não `AbilityInvocationsNotify`).
    - **`cmd_id=1724` (`SceneEntityDrownReq`)**: cliente `7.2.0` envia `entity_id` no campo `4` (`20 ba 83 80 10`) quando entidades caem na água; respondido com `SceneEntityDrownRsp` + `LIFE_STATE_CHANGE_NOTIFY (7450)` + `1530` (`1.8s`).
    - **`cmd_id=28691` (`SetUpAvatarTeamReq`)**: capturado com `team_id = 6`, `cur_avatar_guid = 13`, `avatar_team_guid_list = 15`; respondido com `SCENE_TEAM_UPDATE_NOTIFY (1144)` completo + `SET_UP_AVATAR_TEAM_RSP`, e removido o unlock prematuro da Amber no `QuestOrchestrator` legado (agora exclusivo do `RealQuestEngine` ao fim da floresta).
  - **Evidência em Teste Ao Vivo (`task-5839` — Otimização de Streaming & Combate):**
    - `stream_scene_grid_spawns_with_grid` passou a aplicar throttle espacial de `8m`, filtrar apenas monstros (baús continuam via `sync_nearby_world_chests_at`) e agrupar spawns em um único `SCENE_ENTITY_APPEAR_NOTIFY (4469)` por lote (eliminando o flood de 4.727 pacotes que causava travamentos).
    - Multiplicador de `DEF` do avatar aplicado em `handle_being_hit_event` quando `client_damage == 0`, timestamps `(7, now)` em `23211`/`2257`, e roteamento silencioso de `3489` (`EvtAiSyncSkillCdNotify`), `3100` (`EvtCreateGadgetNotify`), `23557` (`EvtDestroyGadgetNotify`) e `25928` (`HitClientTrivialNotify`).
- **Telemetria de Combate Capturada (v7.2.0 — Golpes no Slime Hydro `133003429`):**
  - Ao golpear o Slime Hydro (`entity_id = 0x02001430 = 33559600`) com a Lumine (`STARTER_AVATAR_ENTITY_ID = 0x08000003`), o cliente `7.2.0` enviou pares **`cmd_id=25422`** (`len=19`, `7a 11 08 b0 a8 80 10 12 0a 72 08 08 83 80 80 40 10 <varint>`) e **`cmd_id=9308`** (`len=6`, `12 04 b0 a8 80 10`), em vez de `CombatInvokeEntry` dentro de `UNION_CMD_NOTIFY (24007)`.
  - Dentro de `25422`, o campo `15.1` traz o `entity_id` do alvo (`0x02001430`) e `15.2.14.1` traz o `entity_id` do atacante (`0x08000003`).
- **Lição crítica (Skip Intro + Sequência da Paimon na Praia):**
  - No `BinOutput/Quest/350.json`, a subquest `35001` conclui com `CompleteTalk(30902)` e `CompleteTalk(30904)` (não `FinishPlot(35001)`).
  - No `BinOutput/Quest/351.json`, a subquest `35100` exige **ambas** `FinishPlot(35100)` e `TriggerFire(1053)`. Disparar apenas `TriggerFire(1053)` em `tick_prologue_spatial_triggers` travava `35100` em `Active` e impedia a ativação de `35107` (Slime `133003429`), `35101` (Paimon) e `35106` (Teleporte `[3, 6]`).
- **Lição crítica (Dispatch HTTPS / Erro `4201` no CLI `teyvat-launcher`):**
  - O subcomando `serve` em `crates/launcher/src/main.rs` precisa iniciar `serve_http_dispatch_with_tls` na porta `44300` (usando `build_local_tls_context()`), além de `serve_http_dispatch` na porta `8088` (telemetria HTTP), `serve_local_proxy` na porta `8888` e `serve_kcp_udp` na porta `22102`. Sem TLS na `44300` (ou sem `ca_cert_pem` no `launch`), o cliente `7.2.0` falha no dispatch com erro `4201`.

---

## 5. Conversor `Spawns.json` / `GadgetSpawns.json` e Respawn de Baús

- **Implementação:** [`SceneGrid::from_spawn_json_files`](../../crates/core/src/object_world.rs), [`classify_chest_gadget`](../../crates/core/src/object_world.rs) e sincronização por proximidade em [`V72Session::sync_nearby_world_chests_at`](../../crates/protocol/src/v7_2.rs).
- **Regras aplicadas:**
  - `Spawns.json` e `GadgetSpawns.json` (em `v7.2/resources/Spawns/`) são carregados em background para `SCENE_3_GRID` (`O(1)` por célula espacial).
  - **Abolição de baús de 2 gemas:** `70211101..=70211119` passam a conceder no mínimo **5 gemas** (`201`) e respawnam em **2 dias** (`172_800s`), assim como baús de **10 gemas** (`70211121..=70211129`).
  - **Baús de 20+ gemas e baús verdes (Remarkable / decoração):** nunca respawnam (`respawn_secs = None`).
  - **Cálculo pelo relógio local:** ao abrir um baú, o timestamp Unix (`SystemTime::now()`) é salvo em `opened_chests` no arquivo `.dat`; ao se aproximar novamente, `is_chest_available` recalcula se já se passaram 2 dias.

---

## 6. Checklist Padrão para Novas Funcionalidades por Descrição

1. **Marcar ou localizar coordenada** via overlay `Ctrl+K` (`/chronicle/mark`) -> conferir em `docs/markers/quests_scene_<id>.md`.
2. **Consultar IDs locais** nos JSONs de `ExcelBinOutput/` e grupos em `Scripts/Scene/`.
3. **Modelar a regra clean-room** em `teyvat-core` (estado, posição, raio, recompensa/efeito, persistência em arquivo).
4. **Conectar a ponte mínima** em `v7_2.rs` (`SceneEntityAppearNotify` / interação / notificação) e validar com `cargo test --workspace`.
