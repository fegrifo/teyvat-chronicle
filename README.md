# Teyvat Chronicle (WIP)

> **Status: Work In Progress (WIP)**  
> Este repositório é um projeto experimental em Rust de servidor local/offline, launcher e ponte nativa IL2CPP voltado para pesquisa de interoperabilidade com o cliente **7.2.0**. **Não está jogável de ponta a ponta ainda** — veja [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md) para o registro honesto do que funciona e do que ainda falha em runtime.

## O que é o projeto

`teyvat-chronicle` reúne quatro crates em um único workspace Cargo:

- **`crates/core` (`teyvat-core`)**: núcleo determinístico em tempo fixo (`20 Hz`, `FIXED_DT_MS = 50`), máquina de combate/EGT, atores (`AvatarActor`, `MonsterActor`, `GadgetActor`), runtime Lua (`mlua`), indexador de recursos e persistência em **SQLite WAL** (`event_log` append-only + snapshots `.dat` com CRC32).
- **`crates/protocol` (`teyvat-protocol`)**: servidor HTTP/HTTPS de dispatch, transporte KCP e codecs/handlers de pacotes para a build `7.2.0`.
- **`crates/launcher` (`teyvat-launcher`)**: preparação de ambiente isolado (`client-runtime`), redirecionamento de rede local e launch do cliente sob Wine/Proton.
- **`crates/native-bridge` (`teyvat-native-bridge`)**: `cdylib` (`x86_64-pc-windows-gnu`) carregada via proxy `Astrolabe.dll` para inspeção de memória IL2CPP em runtime, relocação AOT de trampolines e probes de pacotes.

---

## Por que Rust (Leveza e Ergonomia)

Durante o desenvolvimento na `7.2.0`, a arquitetura em Rust mostrou-se significativamente **mais leve e fácil de trabalhar** em comparação com stacks tradicionais baseados em JVM + banco externo:

- **Zero dependências externas de runtime**: sem JVM, sem MongoDB/Redis; um único workspace Cargo gera binários nativos e usa **SQLite embarcado (WAL)** para campanhas, `event_log` e saves `.dat`.
- **Iteração rápida e determinística**: compilação incremental rápida e suíte de testes unitários/integrados via `cargo test --workspace` executando em segundos sem subir banco ou servidor externo.
- **Controle direto de memória e FFI**: a mesma base de tipos (`teyvat-core`) conversa diretamente com o servidor KCP e com a DLL nativa `x86_64` injetada no processo do jogo sob Wine.

---

## Conquistas Técnicas na Build `7.2.0`

Mesmo em estado WIP, o projeto alcançou marcos de engenharia reversa e runtime na `7.2.0` documentados em [docs/06-native-dll-architecture.md](docs/06-native-dll-architecture.md) e [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md):

1. **Estabilidade além da barreira de ~83s do `mhypbase.dll` via proxy `Astrolabe.dll`**:
   - O uso de `version.dll` na raiz disparava encerramento pelo watchdog em ~83s; migrar para `GenshinImpact_Data/Plugins/Astrolabe.dll` (encadeando 47 exports para `Astrolabe_chain.dll`) manteve o cliente estável por **8–9+ minutos** em mundo aberto sob Wine.
2. **Scanner de RAM ao vivo da metadata descriptografada e tabela `MethodPointers` v24**:
   - Na `7.2.0`, `global-metadata.dat` fica criptografado em disco (`MHY\0`) e não há `UserAssembly.dll` separada (a seção `il2cpp` fica fundida ao `GenshinImpact.exe`).
   - O scanner localizou em RAM a metadata descriptografada (`0x50000001000`, `49.336.320` bytes) e a tabela `methodPointers` (`0x142ba8000`, `357.765` entradas) sem causar *crash*, exportando `il2cpp_7.2.0_manifest.json` (74 classes) e `metadata_decrypted_7.2.0.bin`.
3. **Hooks gerenciados (`MethodInfo->methodPointer` + vtable) e Trampoline com relocação do guard IL2CPP**:
   - Hook em `UnityEngine.UI.Text::set_text` substituindo ao vivo o banner `OSRELWin7.2.0_R...` na tela de login por `Teyvat_Chronicle_Build0.1.0_Patch7.2.0`.
   - `TrampolineHook::install_relocated` com suporte a prólogos SSE (`movaps`/`movups`/`movss`) e relocação automática do guard estático do IL2CPP (`80 3d <disp32> 00` — `cmp byte ptr [rip+disp32], 0`), preservando `rcx..r9` e `xmm0..xmm3` via `global_asm!`.
4. **Descoberta de divergências reais de protocolo da `7.2.0` contra o binário**:
   - Disassembly direto dos roteadores `cmd_id` na seção `il2cpp` combinado com *probes* ao vivo (`pkt:*_handler`) comprovou *field numbers* reais da `7.2.0` que divergem de referências públicas (como `LifeStateChangeNotify` `7450` usando field `4` = `entity_id` e field `10` = `life_state` em `0x150656640`, em vez de `10` e `13`; e `OFJJKLDK` `0x154204e60` usando bitmask `u16` `r15d - 0x5d16` + S-box em `2257`).

---

## Limitações Conhecidas (Estado Atual)

O projeto ainda possui lacunas críticas documentadas em [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md):

- Barra de HP visual dos monstros (`23211`), números de dano (`2257`), animação de morte (`7450`) e despawn (`1530`) ainda não refletem corretamente na tela em combate ao vivo.
- Baús/gadgets (`4469` / `4303`), liberação da Estátua dos Sete e sequência completa de quests do prólogo (`7876` / `9454` / `25666`) ainda precisam de validação dos *field numbers* contra os `MergeFrom` reais da `7.2.0`.

---

## Recursos Necessários e Onde Colocá-los

Este repositório **não inclui** arquivos proprietários do jogo (binários, Excels, scripts de cena, chaves ou saves). Para rodar o servidor, os testes integrados dependentes de dados e o launcher, forneça seus próprios arquivos da build **7.2.0** nos diretórios abaixo:

### 1. Recursos de Dados do Mundo (`v7.2/resources`)
Coloque os dados extraídos da build `7.2.0` em:

```text
~/.local/share/teyvat-chronicle/v7.2/resources/
├── ExcelBinOutput/      # JSONs de configuração (Avatar, Monster, Weapon, Reliquary, Gacha, ScenePoint, etc.)
├── BinOutput/           # Configs de Quest, Gadget, etc. (ex.: BinOutput/Quest/*.json)
└── Scripts/
    └── Scene/
        └── 3/           # Scripts Lua de cena (ex.: scene3_group*.lua, scene3_point.json)
```

> Nota: `teyvat-protocol` também aceita `./resources/Scripts/Scene/3` ou `~/.local/share/teyvat-chronicle/resources/Scripts/Scene/3` como fallback para scripts de cena, mas o padrão unificado do workspace é `~/.local/share/teyvat-chronicle/v7.2/resources/`.

### 2. Cliente 7.2.0 e Runtime Isolado (`client-runtime`)
O launcher prepara e isola a execução do cliente em:

```text
~/.local/share/teyvat-chronicle/client-runtime/
├── GenshinImpact.exe
├── GenshinImpact_Data/
│   └── Plugins/
│       ├── Astrolabe.dll        # Proxy gerado/copiado a partir de teyvat_native_bridge.dll
│       └── Astrolabe_chain.dll  # Astrolabe.dll original renomeada para encadeamento
└── ... (demais arquivos do cliente 7.2.0)
```

Opcionalmente, se utilizar o patch auxiliar em cache esperado por `redirect.rs`:
- `~/.local/share/teyvat-chronicle/v7.2/.patch_cache/astrolabe_v5.dll`

---

## Compilação e Testes

```bash
# Rodar a suíte de testes do workspace
cargo test --workspace

# Compilar a DLL nativa para Windows x86_64 (usada sob Wine)
cargo build -p teyvat-native-bridge --target x86_64-pc-windows-gnu --release
```

## Documentação

- [docs/04-object-architecture-and-community-contrib.md](docs/04-object-architecture-and-community-contrib.md)
- [docs/05-telemetry-and-cleanroom-playbook.md](docs/05-telemetry-and-cleanroom-playbook.md)
- [docs/06-native-dll-architecture.md](docs/06-native-dll-architecture.md)
- [docs/07-known-failures-and-ground-truth.md](docs/07-known-failures-and-ground-truth.md)

## Licença

Consulte os arquivos de licença e cabeçalhos do projeto (`AGPL-3.0-or-later`).
