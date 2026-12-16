# 07 — Estado Real das Falhas Observadas & Ground Truth (`7.2.0`)

Registro objetivo de tudo o que **não está funcionando** no estado atual do projeto, separando comportamento observado na tela, telemetria real em runtime (`native_bridge.log` + logs KCP do servidor) e evidências estáticas extraídas de `GenshinImpact.exe` (`7.2.0`).

---

## 1. Combate Visual, Barra de HP e Morte de Monstros (Slime da Praia `0x02001430`)

### O que falha na tela
- O Slime ataca o jogador (`CombatInvoke arg_type=9` e `arg_type=19` chegam ao servidor), mas:
  1. A **barra de HP do Slime não diminui** ao receber golpes.
  2. **Números flutuantes de dano não aparecem**.
  3. A **animação de morte não toca** e o **Slime não desaparece** da tela.
  4. Após 2 hits, o servidor zera o HP (`hp=0.0/74.1`), marca o Slime como morto e passa a ignorar todos os golpes seguintes do cliente — deixando o Slime aparentemente **imortal** na tela e continuando a atacar.

### Evidência observada nos logs e no binário `7.2.0`
- **`23211` (`EntityFightPropUpdateNotify`):**
  - `pkt:23211_handler @ 0x14aa4d8c0` recebeu `eid(0x20)=0x02001430` e `map(0x18)=0x70008c07c80`.
  - Testado em [`build_entity_fight_prop_pair_notify`](../crates/protocol/src/v7_2.rs#L2299-L2309) tanto com `fight_prop_map` no field `7` quanto no field `10` (candidato `0x14a2bf380`). **Nenhum dos dois atualizou a barra de HP do Slime na tela.**
  - O motivo exato pelo qual `0x14aa4d8c0` → `0x1490f5da0` não reflete `CUR_HP` na barra do monstro permanece aberto (o `MapField` ou o `EntityManager` interno não está aplicando a alteração).
- **`2257` (`EntityFightPropChangeReasonNotify`):**
  - `pkt:2257_handler @ 0x14aa4e670` recebeu `eid(0x40)=0x02001430`, `inner(0x28)=0x0`, `f10=0x20000000001`.
  - A classe `OFJJKLDK` (`0x500029bd060`, `TypeInfo` `0x1458b9d70` mapeado na tabela de `cmd_id=0x8d1`) possui `MergeFrom` em `0x154204e60` usando bitmask `u16` (`r15d - 0x5d16`) + `EncUint`/`EncFloat` + S-box (`0x14aefcdf0`), mas esse hook disparou apenas uma vez no boot (`pos=0 bytes=[]`), não nos pacotes KCP recebidos.
  - Os valores/campos de `prop_delta` e `reason` em [`build_entity_fight_prop_change_reason_notify`](../crates/protocol/src/v7_2.rs#L2352-L2370) não estão gerando números de dano nem alteração visual de HP.
- **`7450` (`LifeStateChangeNotify`):**
  - Inicialmente estava com tags invertidas (`entity_id` no field `10` caía em `+0x3c` e `+0x4c` ficava `0`).
  - Após ajustar [`build_life_state_change_notify`](../crates/protocol/src/v7_2.rs#L2372-L2398) para o layout extraído de `0x150656640` (`entity_id` = field `4`, `source_entity_id` = field `7`, `die_type` = field `9`, `life_state` = field `10`), `pkt:7450_handler @ 0x14aa4df00` confirmou `life_state(0x3c)=2 eid(0x4c)=0x02001430 flag=33559600`.
  - **Mesmo com `+0x3c = 2` e `+0x4c = 0x02001430`, o Slime não morreu na tela** (indicando dependência de outro campo, como `die_type`/HP zerado no cliente, ou rejeição interna em `0x154cc22c0` → `0x149d29a70`).
- **`1530` (`SceneEntityDisappearNotify`):**
  - `pkt:1530_handler @ 0x14aa4de60` registrou `cnt=1 first_eid=0x02001430`, mas **`type(0x28)=1`**, mesmo o servidor enviando `disappear_type = 6` (`VISION_DIE`) no field `4` em [`build_entity_disappear_notify`](../crates/protocol/src/v7_2.rs#L1362-L1374).
  - Isso prova que o field `4` não está mapeando para `+0x28` (`disappear_type`) em `1530` na `7.2.0` e/ou que `1530_handler` não está executando o despawn efetivo em `0x154cbfef0`.

---

## 2. Baús e Gadgets no Mundo (`4469` / `4303`)

- **O que falha na tela:** Não existem baús populados/interagíveis no mundo aberto.
- **Evidência:** `pkt:4303_handler @ 0x14b32f180` (`GADGET_STATE_NOTIFY`) nunca disparou nos testes (`0` hits).
- **Causa em aberto:** [`build_gadget_appear_notify`](../crates/protocol/src/v7_2.rs#L938-L995) e `SceneGadgetInfo` foram montados com tags de referência (`lunagc`) e não foram validados contra o `MergeFrom` real de `SceneGadgetInfo` / `GadgetStateNotify` na `7.2.0`, além do fluxo de streaming via `GadgetSpawns.json` / `SCENE_3_GRID` não estar produzindo gadgets interagíveis válidos no cliente.

---

## 3. Estátua dos Sete, Quests e Progressão (`7876` / `9454` / `25666`)

- **O que falha na tela:** A Estátua dos Sete não libera interação/ressonância; a sequência esperada de eventos da quest inicial do prólogo não está acontecendo de ponta a ponta.
- **Lacunas conhecidas:**
  - `QUEST_LIST_NOTIFY` (`7876`, hits em `0x153484d58`)
  - `SCENE_POINT_UNLOCK_NOTIFY` (`9454`, hit em `0x153a4ca36`)
  - `AVATAR_SKILL_DEPOT_CHANGE_NOTIFY` (`25666`, hits em `0x150809db0`)
  - Nenhum desses pacotes teve seus *field numbers* e campos obrigatórios validados contra os `MergeFrom` reais da `7.2.0`, nem a sequência completa de estados de quest que destrava a Estátua foi reproduzida fielmente.

---

## 4. Artefatos & Estado Atual no Workspace

- **Dump da metadata descriptografada em disco:** `~/.local/share/teyvat-chronicle/client-runtime/metadata_decrypted_7.2.0.bin` (`49.336.320` bytes, base `0x50000001000`).
- **Probes de pacote atualmente ativos em [crates/native-bridge/src/lib.rs](../crates/native-bridge/src/lib.rs):** `2257_MergeFrom`, `2257_handler`, `23211_handler`, `7450_handler`, `4303_handler`, `1530_handler`.
- **Modificações em [crates/protocol/src/v7_2.rs](../crates/protocol/src/v7_2.rs):** `7450` ajustado para fields `4, 7, 9, 10` e `23211` alterado para field `10` (ambos insuficientes sozinhos para fazer o Slime morrer/atualizar HP na tela).
