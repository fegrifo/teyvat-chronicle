# Arquitetura Orientada a Objetos, Previsão Espacial e Contribuição Comunitária

Este documento registra as decisões e ideias de evolução discutidas para o **Teyvat Chronicle**, visando simplificar a manutenção, acelerar a implementação de conteúdo do mundo/missões e permitir contribuições fáceis da comunidade.

---

## 1. Migração de Banco de Dados (SQLite) para Objetos + Arquivos Diretos

### Motivação
- Em um servidor focado em single-player/co-op local, manter schema SQL, migrations e queries para cada estado de entidade gera atrito desnecessário.
- O cliente espera um modelo vivo de mundo, cena, equipe e entidades — muito mais natural de representar como objetos/structs tipados em memória.

### Estrutura Proposta
1. **Runtime Orientado a Objetos (em memória):**
   - `World`, `Scene`, `Player`, `Avatar`, `SceneEntity` (mobs, animais, coletáveis, NPCs, gadgets, pontos de teleporte), `QuestState` e `Inventory` como objetos vivos em RAM com métodos próprios (`player.unlock_point()`, `scene.spawn_group()`, `avatar.heal()`, `player.consume_stamina()`).
2. **Dados Estáticos Direto de Arquivos:**
   - Ler `ExcelBinOutput`, `BinOutput` e `Scripts/Scene/...` sob demanda diretamente dos arquivos locais da versão (apenas os grupos da cena/área ativa), eliminando a necessidade de empacotar `resources.db`.
3. **Saves em Arquivos (sem SQLite):**
   - Persistir cada campanha em arquivo/pasta própria (ex.: JSON ou binário versionado) usando escrita atômica (`.tmp` → rename) ao deslogar e em marcos críticos (teleporte, missão, gacha, desbloqueio).
   - Benefícios: zero migrations, saves portáveis e legíveis, edição e depuração triviais.

---

## 2. Previsão de Interações Baseada em Objetos e Coordenadas `(x, y, z)`

### Ideia Central
Usar a posição em tempo real do jogador combinada aos objetos já existentes nos scripts (`Scripts/Scene/...` e `ExcelBinOutput`) para **prever, disparar e mapear** interações automaticamente — inclusive eventos/missões que nem projetos de referência como o `LunaGC` implementam completamente.

### Fluxo Técnico
1. **Telemetria de Posição ao Vivo:**
   - Decodificar continuamente `(x, y, z)` e rotação do jogador a partir de `UnionCmdNotify (24007)`.
   - Expor `/chronicle/state` no servidor HTTP local (`127.0.0.1:8088`).
2. **HUD Diagnóstico no Overlay `Ctrl+K` (`Astrolabe.dll`):**
   - Exibir na tela em tempo real:
     - `scene_id` e coordenadas exatas `(x, y, z)` do personagem;
     - Os grupos Lua, `regions`, `triggers`, NPCs e missões mais próximos daquele ponto;
     - Últimos pacotes `RX` não tratados enviados pelo cliente.
3. **Motor Espacial por Proximidade:**
   - Indexar os grupos da cena ativa por coordenada/bloco em memória.
   - Ao entrar no raio de um grupo:
     - **Spawn dinâmico** de mobs, animais, coletáveis, baús e NPCs via `SceneEntityAppearNotify`;
     - **Disparo de eventos/missões** (`ENTER_REGION`, diálogos, cutscenes) quando o jogador alcança a coordenada esperada.
4. **Mapeamento Assistido de Missões Faltantes:**
   - Quando um evento de história não existir nos scripts ou estiver incompleto, o jogador anda até o local exato onde o evento deveria acontecer (conferindo em vídeos de referência da missão se necessário), lê a coordenada `(x, y, z)` e o grupo/quest no `Ctrl+K`, e registra um objeto declarativo de evento (`{ scene_id, pos, radius, quest_id, actions }`).

---

## 3. Contribuição Comunitária Assistida por IA (`HOW_TO_EASY_CONTRIBUTE.md`)

Inspirado diretamente no modelo do [HOW_TO_EASY_CONTRIBUTE.md](`HOW_TO_EASY_CONTRIBUTE.md`) do projeto `signcraft`:

### Como Funciona
1. **Prompt Padronizado Multi-idioma:**
   - Um arquivo `HOW_TO_EASY_CONTRIBUTE.md` na raiz do repositório com instruções curtas e um prompt pronto para copiar/colar em IAs de ponta conectadas ao fork GitHub do contribuidor.
   - **Parte 0:** verifica automaticamente clone/fork/permissões e guia iniciantes passo a passo no idioma deles.
   - **Parte 1:** exige leitura das regras (`docs/`, `02-legal-and-cleanroom.md`), gate de clean-room/escopo, análise no código real e aprovação de 2–3 cenários antes de editar código.
   - **Parte 2:** define fronteiras claras (protegendo o core de rede/crypto/KCP/launcher e isolando contribuições em módulos declarativos de **eventos, missões, grupos de cena, NPCs e interações**), exige zero-panic/testes (`cargo test --workspace`) e abre branch/PR no fork.
   - **Parte 3:** gera um checklist manual de teste (`docs/review-checklists/<topico>.md`) e uma descrição pronta de PR.
2. **Sinergia com o `Ctrl+K`:**
   - O contribuidor só precisa jogar até encontrar o ponto quebrado (um diálogo travado, evento de missão que não dispara, mob/coletável ausente), copiar os dados do `Ctrl+K` (`scene_id`, `(x, y, z)`, grupo/quest próximo, `cmd_id`s) + o comportamento esperado e colar no prompt.
   - Como cada evento/missão fica em arquivos/objetos isolados, dezenas de contribuidores podem mapear missões e regiões em paralelo sem conflitos no core.
