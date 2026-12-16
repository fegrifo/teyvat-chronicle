# Plano Mestre de Desenvolvimento (`plan.md`) — Teyvat Chronicle

Este documento é o guia definitivo de execução do projeto do início ao fim. Toda implementação deve seguir esta ordem para manter o escopo controlado, testável e livre de retrabalho.

---

## Regras Invioláveis do Projeto

1. **Zero distribuição de conteúdo proprietário:** Nenhum binário, asset, texto ou tabela (`ExcelBinOutput`, `BinOutput`, `TextMap`) do jogo entra no repositório Git. O usuário fornece sua própria cópia local compatível (`4.0.0` / `REL4.0.1`) e/ou gera o índice local a partir dos recursos.
2. **Zero modificação em disco da pasta do jogo:** A pasta original do cliente é tratada como **somente leitura**. Redirecionamento de rede e chaves de sessão ocorrem apenas em tempo de execução (proxy/injeção em memória).
3. **Fluxo em Dois Ambientes (Deep Analysis -> Relatórios Clean-Room -> Rust `Apache-2.0`):** A investigação profunda (*Craft Anything Deep mode*, *REA*, *Ghidra/IDA*, *Frida*, *Wireshark* e referência `AGPL-3.0` do *Grasscutter*) ocorre em ambiente separado (`teyvat-chronicle-refs/`) e só transfere conhecimento para `teyvat-chronicle/` via **relatórios de especificação clean-room** (sem copiar código-fonte `AGPL-3.0` nem código decompilado).
4. **Nada de Miliastra, nunca:** Zero arquivos necessários, zero handlers/pacotes em `crates/protocol`, zero regras em `crates/core` e nenhum ícone/ponto de entrada na tela, inclusive em adaptadores de versões futuras.
5. **Desacoplamento total:** `crates/core` nunca conhece `CmdIds`, Protobufs ou chaves de criptografia de nenhuma versão específica.

---

## Arquitetura do Workspace Cargo

```text
teyvat-chronicle/
├── Cargo.toml
├── docs/
│   ├── 01-architecture.md
│   ├── 02-legal-and-cleanroom.md
│   ├── 03-development-roadmap.md
│   └── plan.md                  <-- Este documento
└── crates/
    ├── core/                    <-- Motor de campanha, regras, SQLite WAL, .dat
    ├── protocol/                <-- HTTP dispatch, KCP/UDP, criptografia, Protobufs 4.0
    └── launcher/                <-- CLI/GUI, perfis, proxy/redirect, inicialização
```

---

## Fase 0 — Fundação, Persistência e Indexador Local

**Objetivo:** Ter toda a base de dados, schemas e indexação de recursos funcionando e testada antes de abrir qualquer socket de rede.

### Tarefas
- [x] Workspace Cargo criado (`crates/core`, `crates/protocol`, `crates/launcher`) e compilando (`cargo test --workspace`).
- [x] **Schema SQLite (WAL) completo em `crates/core/src/db.rs`:**
  - `campaigns` (`id`, `player_name`, `uid`, `timeline_major`, `timeline_minor`, `rules_json`, `world_seed`, `last_weekly_reset`, `created_at`)
  - `avatars` (`campaign_id`, `avatar_id`, `level`, `exp`, `ascension`, `constellation`, `hp`, `energy`, `skill_levels_json`)
  - `inventory_items` (`campaign_id`, `guid`, `item_id`, `item_type`, `count`, `level`, `refinement`, `equipped_avatar_guid`, `extra_json`)
  - `world_state` (`campaign_id`, `scene_id`, `group_id`, `config_id`, `state_kind` [chest/gadget/boss/teleport], `opened_at`, `respawn_at`)
  - `quests` (`campaign_id`, `quest_id`, `main_quest_id`, `state`, `progress_json`)
  - `gacha_history` (`id`, `campaign_id`, `banner_id`, `item_id`, `rarity`, `pity_4`, `pity_5`, `created_at`)
- [x] **Exportação / Importação `.dat` em `crates/core/src/save_dat.rs`:**
  - Formato portátil versionado (`magic + version + JSON/MessagePack/CBOR + checksum CRC32`) que serializa uma campanha inteira para backup/edição opcional e restaura para SQLite WAL.
- [x] **Indexador de Recursos Locais em `crates/core/src/resources.rs`:**
  - Leitura local (fora do Git, a partir de uma pasta apontada pelo usuário, ex: `resources/`) de tabelas essenciais: `AvatarExcelConfigData`, `WeaponExcelConfigData`, `MaterialExcelConfigData`, `ReliquaryExcelConfigData`, `SceneExcelConfigData`, `QuestExcelConfigData`, `MonsterExcelConfigData`, `GadgetExcelConfigData`.
  - Gerar cache binário/SQLite local de leitura rápida para o servidor não carregar dezenas de megabytes de JSON toda vez que abrir.

**Critério de conclusão:** `cargo test` cria campanha, salva personagens/itens/baús em SQLite WAL, exporta `.dat`, apaga o `.db`, reimporta o `.dat` e valida integridade 100%, além de indexar os JSONs locais de `resources/`.

---

## Fase 1 — Camada de Rede e Handshake (`crates/protocol` — Alvo `4.0.0`)

**Objetivo:** Fazer o `GenshinImpact.exe` (4.0.0 / 4.0.1) conectar ao servidor local e concluir o handshake até a tela de carregamento da porta.

### Tarefas
- [x] **Servidor HTTP Dispatch & Login (`crates/protocol/src/http.rs`):**
  - Endpoints de versão/região (`query_cur_region`, `query_region_list`) retornando região local (`127.0.0.1` ou IP da LAN).
  - Endpoints de conta (`mdk/shield/api/login`, `mdk/shield/api/verify`, `combo/granter/login/v2/login`, `risky/api/check`) aceitando login local sem internet.
- [x] **Transporte UDP / KCP base (`crates/protocol/src/kcp.rs`):**
  - Listener UDP sobre `tokio::net::UdpSocket` com handshake (`0xFF` -> `0x145` / `0x194`) e cifra XOR em `crates/protocol/src/packet.rs`.
  - [ ] Máquina de estado KCP completa (ARQ/segmentação) + troca de chave RSA em `GetPlayerTokenReq/Rsp`.
- [x] **Pipeline Protobuf base (`crates/protocol/src/v4_0.rs`):**
  - Mapeamento dos `CmdIds` da `4.0.0` (`PacketOpcodes` verificados).
  - Codec de pacote (`0x4567` magic + `cmd_id` + `header_len` + `body_len` + `header` + `body` + `0x89AB` tail) + encoder wire clean-room.
  - [ ] Schemas Protobuf completos para os pacotes de cena/inventário/combate.
- [x] **Redirecionamento em Memória no Launcher (`crates/launcher`):**
  - [x] Validação somente leitura da pasta do cliente (`validate-client`).
  - [x] Proxy HTTP/CONNECT local (`crates/launcher/src/proxy.rs`) redirecionando domínios de dispatch.
  - [x] Builder de inicialização multiplataforma (Windows nativo + Linux via `gamemoderun` + Proton/`umu-run` com `STEAM_COMPAT_DATA_PATH`/`WINEPREFIX`) em `crates/launcher/src/redirect.rs`.

**Critério de conclusão:** Abrir o cliente original `4.0`, logar com qualquer usuário local, clicar na porta e o cliente enviar `GetPlayerTokenReq` e `PlayerLoginReq` decodificados corretamente no console do servidor Rust.

---

## Fase 2 — Minimal Playable Loop ("Andar e Lutar em Mondstadt")

**Objetivo:** Entrar no mundo 3D com o personagem inicial, andar, abrir baús, lutar e salvar tudo no SQLite WAL.

### Tarefas
- [x] **Sequência base de Login & Entrada em Cena (`crates/protocol/src/v4_0.rs`):**
  - `GetPlayerTokenReq/Rsp`, `PlayerLoginReq/Rsp`, `PlayerDataNotify`, `StoreWeightLimitNotify`, `PlayerStoreNotify`, `AvatarDataNotify`, `PlayerEnterSceneNotify`, `EnterSceneReadyReq/Rsp`, `SceneInitFinishReq/Rsp`, `SceneEntityAppearNotify` (avatar ativo + monstros/baús de `group_spawns`), `EnterSceneDoneReq/Rsp`, `PostEnterSceneReq/Rsp`.
  - [x] Leitor de scripts de grupo (`crates/core/src/scene_scripts.rs`) aplicando `compute_group_danger_level` em monstros/baús.
- [ ] **Movimento e Entidades:**
  - `CombatInvocationsNotify` / `UnionCmdNotify` (movimento, stamina, ataque básico, dano).
- [x] **Interação de Mundo & Resina Livre (Lógica Core em `crates/core/src/world.rs`):**
  - `open_chest` gravando em `world_state` e concedendo recompensa em `inventory_items`.
  - `claim_farm_reward` aplicando `GameRules::free_resin` (`resin_spent = 0`).
  - [x] Ligar handlers de rede `GadgetInteractReq/Rsp` e `SceneTransToPointReq/Rsp` (com bloqueio por `TimelinePhase`) em `crates/protocol/src/v4_0.rs`.

**Critério de conclusão:** Jogador entra em Mondstadt, corre, escala, plana, mata Hilichurls, abre baús, teleporta e, ao reiniciar o jogo, itens e baús abertos permanecem salvos no SQLite WAL.

---

## Fase 3 — Motor de Campanha Cronológica (O Coração do Projeto)

**Objetivo:** Entregar a experiência única do projeto: progressão por eras desde a `1.0`, gacha fiel por banner histórico e reset semanal.

### Tarefas
- [x] **Sistema `TimelinePhase` (`crates/core/src/timeline.rs`):**
  - Catálogo cronológico (`1.0` a `4.0`) e controle de regiões/cenas desbloqueadas (`Mondstadt`, `Liyue`, `Dragonspine`, `Inazuma`, `Enkanomiya`, `Chasm`, `Sumeru`, `Fontaine`).
- [x] **Motor de Gacha Cronológico (`crates/core/src/gacha.rs`):**
  - Catálogo de banners por era, soft/hard pity 4★ e 5★, 50/50 + garantido e gravação em `gacha_history`.
  - [x] Handlers `GetGachaInfoReq/Rsp` e `DoGachaReq/Rsp` em `crates/protocol/src/v4_0.rs`.
- [x] **Reset Periódico Automático (`crates/core/src/weekly_reset.rs`):**
  - `RespawnTier`: baús simples (`48h` / 2 dias), baús avançados (`120h` / 5 dias), bosses semanais (`48h` / 2 dias, ou reset imediato por `60` Primogems via `instant_reset_boss_with_primogems`) e endgame (`168h` / 7 dias).
  - `run_weekly_reset` reabrindo `chest`, `boss` e `endgame` em `world_state`.
- [x] **Nível de Mundo Dinâmico por Zona (`crates/core/src/zone_danger.rs`):**
  - Heurística por distância de cidades seguras + densidade de baús/elites + `ZoneOverride` manual para ruínas/domínios dizimados (nível 100+).
- [x] **Progressão de Avatars e Armas (`crates/core/src/progression.rs`):**
  - `upgrade_avatar` e `upgrade_weapon` (nível, ascensão e refino) persistidos no SQLite WAL.
- [ ] **Atalho de Skip Global + GUI do Launcher:**
  - Interface gráfica desktop (`egui`/`iced`) + atalho global (`F9` / `/skip`) para pular apenas o diálogo/sub-quest ativo sob demanda (preservando cutscenes que o jogador quiser reassistir).

**Critério de conclusão:** Uma campanha nova começa travada na era `1.0` (apenas Mondstadt/Liyue e banner Venti/Klee), avança para `1.1` destravando conteúdo novo e reseta baús/bosses na virada semanal.

---

## Fase 4 — Eventos Históricos e Co-op LAN

**Objetivo:** Recriar os grandes eventos temporários e permitir jogar com amigos na rede local.

### Tarefas
- [x] **Motor base de Eventos Server-Side (`crates/core/src/events.rs`):**
  - Catálogo inicial de eventos históricos (`1.1` *Unreconciled Stars*, `1.2` *The Chalk Prince and the Dragon*, `1.3` *Lantern Rite*) com adaptação server-side.
  - [ ] Spawns de mundo, domínios de evento e lojas de troca integrados ao protocolo.
- [x] **Co-op / LAN (`crates/core/src/coop.rs` + `crates/protocol/src/kcp.rs`):**
  - [x] Flag `--lan` no `teyvat-launcher serve --lan` fazendo bind em `0.0.0.0`.
  - [x] Sala `CoopSession` (até 4 jogadores) e regra `coop_shared_progression` em `GameRules` para liberar estátuas, baús compartilhados, domínios e eventos em Co-op.
  - [x] Controle de pausa Co-op (`PlayerSetPauseReq/Rsp`) integrado ao `SessionV40`.
  - [x] Broadcast multi-socket em `serve_kcp_udp` para encaminhar pacotes de movimento/combate (`COMBAT_INVOCATIONS_NOTIFY` / `UNION_CMD_NOTIFY`) entre peers da mesma sala LAN.

**Critério de conclusão:** Dois PCs na mesma rede local entram no mesmo mundo, fazem um domínio/evento adaptado juntos sem custo de resina e salvam seus respectivos progressos localmente.

---

## Fase 5 — Launcher GUI, Polimento e Escala Futura

**Objetivo:** Empacotar tudo em uma experiência polida de aplicativo desktop único e preparar o terreno para versões futuras.

### Tarefas
- [x] **Controlador de Estado, Config e Atualizador do Launcher (`crates/launcher`):**
  - `LauncherAppState` (`app.rs`), seletor persistente de pasta do jogo (`config.rs`) e verificador de atualização rápida do `teyvat-chronicle` (`updater.rs`).
- [x] **Launcher GUI Desktop (`crates/launcher/src/gui.rs` com `eframe`/`egui` + `rfd`):**
  - Interface visual (`teyvat-launcher gui`) com seletor nativo de pasta do jogo, atualizador GitHub/repositório, múltiplas campanhas, avanço de Era (`1.0 → 4.0`), export/import `.dat`, toggle Co-op LAN, toggle GameMode + Proton (`umu-run`) e atalho `F9` para skip de diálogo/quest.
  - Seletor da pasta do cliente `4.0` (validação somente leitura + cache de índice).
  - Gerenciador visual de múltiplas campanhas (criar conta, escolher nome, ver era atual, botão de exportar/importar `.dat`, toggle de Host LAN e configurações de Reset Semanal).
  - Log integrado e status do servidor local.
- [ ] **Expansão de Protocolo e Modularidade de Assets (Futuro):**
  - Quando a comunidade mapear completamente versões posteriores (ou uma versão final congelada sem novos patches), implementar novo módulo em `crates/protocol` mantendo **Miliastra permanentemente desativado** (0 arquivos, 0 pacotes, 0 ícones).
  - Construir ferramenta de análise/mapeamento modular de conteúdo por era/nação (curto prazo: filtro de `.usm`/`.pck`; longo prazo em versão congelada: grafo estático de dependências de `.blk` por região/personagem para reduzir o tamanho exigido em disco).
  - Usar ferramentas de análise apenas pontualmente para fechar lacunas do protocolo alvo.
