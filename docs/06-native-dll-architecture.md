# 06 — Arquitetura da Ponte Nativa (`teyvat_native_bridge.dll`)

## 1. Descobertas Reais na Análise Estática (`CraftAnything` sobre `GenshinImpact.exe` 7.2.0)

Alvo inspecionado: `~/.local/share/teyvat-chronicle/client-runtime/GenshinImpact.exe` (`451.130.280` bytes, SHA-256 `b3001fc110b63e0e0ce24a77386e71d0eefaffaae244ea0c72645a659cb5ea6e`).

### 1.1 Estrutura PE e Ausência de `UserAssembly.dll` Separada
- Na build `7.2.0`, o runtime IL2CPP não fica em uma `UserAssembly.dll` separada no disco: o executável `GenshinImpact.exe` funde o player Unity (`WindowsPlayer.pdb` referenciado em `0x143ba0234` na `.rdata`, evidência `ev_84303bde`) com a seção `il2cpp`.
- Mapa real de seções observado (`ev_9584ce52`):
  - `.text`: `0x140001000 .. 0x1421c3096` (`35,4 MB`, entropia `6.54`, executável) — runtime nativo do UnityPlayer / engine.
  - `.rdata`: `0x1421c4000 .. 0x1455968c4` (`54,3 MB`, entropia `4.33`, somente leitura).
  - `.data`: `0x145597000 .. 0x145f65cd8` (`10,3 MB`, leitura/escrita).
  - `il2cpp`: `0x146d2b000 .. 0x15a3ffaf0` (`325,9 MB`, entropia `6.53`, executável) — código x86_64 compilado **não comprimido**.
  - `.upx0`: `0x15a400000 .. 0x15b2c5b80` (`15,5 MB`, entropia `7.57`, stub de proteção/anti-tamper).

### 1.2 Proteção de Metadados e Símbolos
- **`global-metadata.dat` (`80 MB`):** criptografado em disco com header `MHY\0` (`4d 48 59 00`), sendo descriptografado apenas em memória RAM durante a inicialização do cliente.
- **Símbolos IL2CPP:** buscas na `.rdata` (`ev_84303bde`, `ev_974d173c`) retornaram `0` ocorrências em texto claro para `EntityFightProp` e `il2cpp_*` (apenas o caminho do PDB em `0x143ba0234`).
- **Implicação Arquitetural:** RVAs fixos extraídos offline quebram entre patches e não resolvem nomes enquanto o `global-metadata.dat` está criptografado em disco. A abordagem resiliente é **resolução dinâmica em RAM pós-boot**:
  1. Localizar a base do módulo principal (`GetModuleHandleA(NULL)`) e suas seções (`.text`, `il2cpp`).
  2. Aguardar/localizar em páginas privadas (`MEM_PRIVATE`, `PAGE_READWRITE`) a assinatura da tabela IL2CPP descriptografada (`0xFAB11BAF`, magic padrão de `Il2CppGlobalMetadataHeader.sanity`).
  3. Combinar **Pattern Scanning (AOB com máscara)** sobre páginas executáveis (`PAGE_EXECUTE_READ`) com **Inline Detour x86_64** (`FF 25 00 00 00 00 <addr64>`) protegido por `VirtualProtect`.

---

## 2. Arquitetura do Crate `crates/native-bridge` (`cdylib`)

O crate `teyvat-native-bridge` compila para **`x86_64-pc-windows-gnu`** gerando `teyvat_native_bridge.dll` conectada diretamente ao `teyvat-core` (sem camada de serialização Protobuf/KCP):

| Módulo | Responsabilidade |
|---|---|
| `pe_scanner.rs` | Leitura segura de headers PE em memória (`DOS`/`NT`/`IMAGE_SECTION_HEADER`), descoberta das seções `.text` e `il2cpp`, scanner AOB com máscara (`scan_pattern`) e localizador do `global-metadata.dat` descriptografado (`0xFAB11BAF`) via `VirtualQuery`. |
| `hook.rs` | Engine de *detour* x86_64 (`14` bytes absoluto `FF 25 00 00 00 00 + u64`), preservação dos bytes originais em `HookSlot`, aplicação/remoção segura com `VirtualProtect`. |
| `bridge.rs` | `NativeWorldBridge` em processo: encapsula `WorldSession`, `AvatarActor`, `MonsterActor`, `GadgetActor`, `MonsterDatabase`, `SceneLuaManager` (`mlua`) e `CampaignStore` (`rusqlite` WAL) para processar hits, HP visual, morte animada, dano de queda e coleta diretamente dos hooks. |
| `lib.rs` | Ponto de entrada `DllMain` (`DLL_PROCESS_ATTACH` -> worker thread via `CreateThread`, sem travar o loader do Wine) e exports C (`teyvat_bridge_version`, `teyvat_bridge_init`, `teyvat_bridge_spawn_monster`, `teyvat_bridge_apply_hit`, `teyvat_bridge_check_fall`, `teyvat_bridge_shutdown`). |

---

## 3. Fluxo de Interceptação de Ponteiros no Wine/Linux

1. **Injeção limpa no Wine:** `WINEDLLOVERRIDES` carrega a DLL junto ao processo `GenshinImpact.exe`.
2. **Thread de Inicialização:** `DllMain` chama `DisableThreadLibraryCalls` e sobe uma thread separada para não bloquear o loader PE do Wine.
3. **Resolução de Alvos:** `pe_scanner` mapeia `.text` e `il2cpp` do módulo principal; assim que a metadata descriptografada (`0xFAB11BAF`) aparece em memória, os ponteiros de `FightProp` (`CUR_HP` / `MAX_HP`), `LifeState` (`DEAD`) e máquina de estados de queda são resolvidos e hookados via `HookSlot::install`.
4. **Mutação Direta no `teyvat-core`:** cada evento interceptado chama diretamente os métodos dos atores (`MonsterActor::apply_damage`, `AvatarActor::apply_damage`, `WorldSession::on_monster_die`, `SceneLuaManager`) e persiste no SQLite WAL.

---

## 4. Arquitetura Híbrida em 4 Camadas & Modelo de Tempo (`20 Hz`)

O runtime nativo adota uma separação estrita em **4 camadas** para isolar estado determinístico de ponteiros e threads do Unity:

| Camada | Responsabilidade | Regra de Fronteira |
|---|---|---|
| **1. Cliente Unity (`GenshinImpact.exe` 7.2.0)** | Renderização, física PhysX, Animator, input e loop `PlayerLoop`/`Update`. | Nunca recebe mutações de threads de background. |
| **2. Ponte Nativa (`teyvat-native-bridge` / `Astrolabe.dll`)** | Proxy DLL no Wine (`GenshinImpact_Data/Plugins/Astrolabe.dll` -> `Astrolabe_chain.dll`), hooks x86_64, scanner seguro (`ReadProcessMemory`), logger assíncrono MPSC e tradução de ponteiros `Il2CppObject*`. | Acumula `delta_secs` do Unity, chama o core na Main Thread e aplica `MainThreadVisualCommand`. |
| **3. Núcleo Determinístico (`teyvat-core`)** | `WorldSession`, `AvatarActor`, `MonsterActor`, `GadgetActor`, `SceneGrid`, `SceneLuaManager` (`mlua`) e `FixedTickClock`. | Opera **exclusivamente** com IDs e structs Rust puras (`FIXED_DT_MS = 50` / `20 Hz`), sem ponteiros Unity/IL2CPP. |
| **4. Persistência (`SQLite WAL` + `.dat`)** | `CampaignStore` (`rusqlite` WAL), `event_log` append-only e snapshots `.dat` (`TCDS`). | Versionamento transacional explícito via `PRAGMA user_version` e `core_schema_version`. |

### 4.1 Loop Híbrido de Tempo Fixo (`FixedTickClock`)
- `teyvat-core` define `FIXED_DT_MS = 50` (`FIXED_DT_SECS = 0.05`, `20 Hz`) em `crates/core/src/actors.rs`.
- `FixedTickClock::accumulate_and_step(delta_secs)` acumula o `delta_time` variável de cada frame do Unity (com teto de `250 ms` contra *spiral of death*) e avança `WorldSession::step_fixed_tick(tick)` em passos fixos determinísticos.
- `NativeWorldBridge::tick_from_unity_main_thread(delta_secs)` executa os ticks acumulados, persiste os eventos gerados no `event_log` do SQLite e drena `Vec<MainThreadVisualCommand>` exclusivamente na *Main Thread* do Unity.

---

## 5. Event Log Append-Only & Versionamento SQLite

- **Tabela `event_log` (`crates/core/src/db.rs`):** registro append-only indexado por `(campaign_id, tick)` (`idx_event_log_campaign_tick`) armazenando eventos `CoreEventKind`:
  - `EntitySpawned { entity_id, entity_kind, config_id }`
  - `DamageApplied { attacker_id, target_id, damage, new_hp }`
  - `ItemCollected { item_id, count }`
  - `QuestUpdated { quest_id, state }`
  - `SceneChanged { scene_id, pos }`
- **Versionamento Explícito (`CORE_SCHEMA_VERSION = 2`):**
  - `CampaignStore::init_schema()` lê `PRAGMA user_version`, aplica migrações incrementais (`if current_version < 2` cria `event_log` + índice) e atualiza `PRAGMA user_version = 2`.
  - `CampaignSnapshot` (`crates/core/src/save_dat.rs`) grava `core_schema_version` nos snapshots `.dat` (com `#[serde(default)]` para retrocompatibilidade).

---

## 6. Identidade, UID de 9 Dígitos & Personalização Visual

- **Gerador de UID de 9 Dígitos (`crates/core/src/db.rs`):**
  - `generate_unique_uid(timestamp_secs_since_2026, salt)` gera UIDs determinísticos na faixa `100_000_000..=999_999_999` via `100_000_000 + (((t ^ salt).wrapping_mul(2_654_435_761)) % 900_000_000)`.
  - `generate_local_uid` combina segundos desde `2026-01-01T00:00:00Z` com entropia local (`pid ^ subsec_nanos ^ id * 0x9E3779B9`), persiste em SQLite (`CampaignStore::create_campaign`) e é reutilizado por `V72Session::from_campaign`.
- **Patch UTF-16LE do Banner na Tela de Login (`crates/native-bridge/src/pe_scanner.rs`):**
  - `patch_osrelwin_utf16_in_heap` (`patch_utf16le_il2cpp_string_in_slice`) varre páginas `MEM_PRIVATE` (`PAGE_READWRITE`) buscando `Il2CppString` em UTF-16LE iniciando com `"OSRELWin7.2.0_R"` e substitui ao vivo por **`Teyvat_Chronicle_Build0.1.0_Patch7.2.0`** (`format_client_version_banner("7.2.0")`), atualizando caracteres UTF-16LE e `Il2CppString.length` sem alterar arquivos de validação em disco (`6–36 hit(s)` observados sem *crash*).

---

## 7. Achados Consolidados em RAM & Análise Offline (Build `7.2.0`)

Estado validado em runtime e análise offline sobre `GenshinImpact.exe` + `il2cpp_7.2.0_manifest.json`:

- **Proxy Estável (`Astrolabe.dll`):**
  - `version.dll` na raiz disparava o watchdog de ~83s do `mhypbase.dll`; a migração para `GenshinImpact_Data/Plugins/Astrolabe.dll` (encaminhando 47 exports para `Astrolabe_chain.dll`) superou a barreira com estabilidade contínua de **8–9+ minutos** em mundo aberto.
- **Base e Seções PE:** `module_base=0x140000000` (13 seções), `.text` (`0x140001000..0x1421c3096`), `.rdata` (`0x1421c4000..0x1455968c4`), `.data` (`0x145597000..0x145f65cd8`), `il2cpp` (`0x146d2b000..0x15a3ffaf0`, `325,9 MB` **não comprimido** em disco), `.upx0` (`0x15a400000..0x15b2c5b80`, `15,5 MB`).
- **Loop Principal `20 Hz` na *Main Thread* & UI:**
  - `step_main_thread_tick` rodando na *Main Thread* (`tid=320`) com `FixedTickClock` (`50 ms / 20 Hz`).
  - `UnityEngine.UI.Text::set_text` hookado via `MethodInfo + vtable` (`MethodInfo=0x500011175b0`, `fn=0x15a33fe60`), substituindo ao vivo `OSRELWin7.2.0_R...` por **`Teyvat_Chronicle_Build0.1.0_Patch7.2.0`**.
- **Manifesto IL2CPP em Disco (`il2cpp_7.2.0_manifest.json`):**
  - **74 classes** e seus `MethodInfo*` / `method_pointer` reais salvos em `~/.local/share/teyvat-chronicle/client-runtime/il2cpp_7.2.0_manifest.json` (carregamento direto no boot sem re-escanear a RAM), incluindo `MonoCombatBars` (64 métodos), `MonoCombatBillboard` (64 métodos), `VCAvatarModel` (28 métodos), `CombatSyncTask` (7 métodos), `SceneManager` (20 métodos) e `PlayerHelper` (12 métodos).
- **Combate Ativo & Probes Validados:**
  - Loop de combate no servidor sincronizando HP real (`Hit target=0x020005bc dmg=50.6`, `hp=0.0/74.1`, `EntityFightPropUpdateNotify`).
  - `VCAvatarModel[17]` (`0x14a0571d0`) e `VCAvatarModel[24]` (`0x14a057c30`) disparando em runtime via `MethodInfo + vtable`.
- **Descoberta Offline nos Prólogos AOT (`MonoCombatBars` & `MonoCombatBillboard`):**
  - Inspeção direta dos bytes da seção `il2cpp` em `GenshinImpact.exe` revelou por que 26/31 métodos de `MonoCombatBars` foram rejeitados por `compute_safe_steal_len`: a maioria usa `sub rsp, 0x28; mov r8d, edx; mov rdx, rcx` (10 bytes) seguido do guard IL2CPP `cmp byte ptr [rip + disp32], 0` (`80 3d <disp32> 00`, 7 bytes) ou instruções SSE `movaps` (`0f 29 74 24 20` / `0f 28 f1`), como `MonoCombatBars[45]` (`0x153f03700`) e `MonoCombatBillboard[17]` (`0x14b7e4240`) que recebem `float` em `xmm1`/`xmm3`.
- **Fechamento da Ponte Nativa (Passos 1–2) & Transição para o Motor (`Passo 3`):**
  - `hook.rs` (`build_relocated_trampoline` / `TrampolineHook::install_relocated`) reloca o guard estático do IL2CPP (`80 3D <disp32> <imm8>`) e suporta prólogos SSE (`movaps`/`movups`/`movss`).
  - `probe_common_dispatch` em `lib.rs` preserva `rcx, rdx, r8, r9` e `xmm0..xmm3` via `global_asm!`, validado sem *crash* com 18 probes ativos (`VCAvatarModel`, `MonoCombatBars`, `MonoCombatBillboard[16]` disparando).
  - Motor offline (`teyvat-core` + `v7_2.rs`): `MonsterActor::can_counter_attack` + `WorldSession::step_monster_ai` / `tick_monster_counter_attacks` (aggro e contra-ataques periódicos gravados em `event_log`), `apply_fall_and_drown_check` corrigido (`drop_h >= 6.0 m`), `AVATAR_DIE_ANIMATION_END_REQ (28357)` tratado e `CampaignStore::create_campaign` semeando a cadeia inicial de quests desde a praia (`35001` -> `35104`).
