# 03 — Plano de Desenvolvimento (Roadmap Honesto)

O maior risco de projetos desse tamanho é o **excesso de escopo antes de ter algo jogável**. Este plano prioriza colocar um ciclo mínimo jogável de pé o mais rápido possível e escalar em camadas.

---

## Fase 0 — Definição de Alvo e Esqueleto (1–2 semanas)
**Objetivo:** Travar a versão-alvo e montar o workspace Rust.

- [x] Definir **uma única versão-alvo**: **`4.0.0` / `REL4.0.1`** (Introdução a Fontaine — teto oficial mapeado no Grasscutter).
- [ ] Estruturar o workspace Cargo:
  - `crates/core`
  - `crates/protocol`
  - `crates/launcher`
- [ ] Definir o schema inicial do banco **SQLite (WAL)** para contas/campanhas locais.
- [ ] Configurar testes unitários e CI básico (`cargo test`, `cargo clippy`).

**Critério de saída:** Projeto compila, cria um banco SQLite WAL local e passa nos testes de estrutura.

---

## Fase 1 — Minimal Playable Loop ("Entrar em Mondstadt")
**Objetivo:** Abrir o cliente original do usuário, logar na conta local e andar pelo mundo.

- [ ] Subir servidor HTTP local (dispatch/login) respondendo ao cliente.
- [ ] Implementar servidor UDP/KCP + criptografia de sessão + handshake inicial.
- [ ] Implementar o subconjunto mínimo de pacotes em `crates/protocol`:
  - Login e seleção de conta local
  - Carregamento básico de dados do jogador (`PlayerDataNotify`, avatar inicial)
  - Entrada na cena (`EnterScene`, `SceneEntityAppear`, movimentação básica)
- [ ] Launcher mínimo (CLI inicialmente, GUI depois) que aponta para a pasta do jogo e inicia o cliente com redirecionamento em memória sem alterar arquivos em disco.

**Critério de saída:** O jogador cria uma conta local, entra em Mondstadt com o personagem inicial e consegue andar/correr pelo mapa.

---

## Fase 2 — Loop de RPG e Save Portátil
**Objetivo:** Tornar o jogo funcional como RPG local persistente.

- [ ] Persistência completa no SQLite WAL: posição, personagens, armas, artefatos, inventário e progresso básico.
- [ ] Combate básico funcional (dano, morte de entidades, spawn/despawn de monstros).
- [ ] Interação com baús e coleta de itens salvos no banco local.
- [ ] **Regra de negócio:** Remoção de custo de resina (ou regeneração instantânea).
- [ ] Sistema de exportação/importação da campanha para arquivo portátil `.dat`.

**Critério de saída:** Você abre baús, derrota inimigos, ganha itens/EXP, fecha o jogo, reabre e tudo está salvo no SQLite/`.dat`.

---

## Fase 3 — Motor de Campanha Cronológica (O Diferencial)
**Objetivo:** Transformar o servidor em uma máquina do tempo jogável.

- [ ] Implementar o conceito de **`TimelinePhase` (Era/Patch)** no `crates/core` (ex: `1.0`, `1.1`, `1.2`, ...).
- [ ] **Gacha Cronológico:** Sistema de banners, pity e histórico filtrados pela `TimelinePhase` atual da campanha.
- [ ] **Bloqueio progressivo de regiões e quests:** Manter regiões/missões futuras travadas no servidor até o jogador avançar para a era correspondente.
- [ ] **Reset Semanal:** Scheduler baseado no relógio da campanha/sistema para resetar baús marcados, bosses semanais/de mundo e endgame.
- [ ] Interface gráfica (GUI) do Launcher em Rust (ex: `egui` / `iced` / `tauri`) para gerenciar múltiplas campanhas, escolher era e fazer backup `.dat`.

**Critério de saída:** Campanha completa jogável na era 1.0 com gacha da 1.0, sem resina, e reset semanal funcionando.

---

## Fase 4 — Eventos Históricos e Co-op LAN
**Objetivo:** Resgatar a atmosfera pós-lançamento e habilitar multiplayer local.

- [ ] Motor de eventos server-side alimentado por definições cronológicas (quests de evento, spawns especiais, domínios e lojas de recompensa).
- [ ] Adaptação dos primeiros grandes eventos históricos (ex: era 1.1 / 1.2) dentro das capacidades do cliente-alvo.
- [ ] Suporte a **Host LAN / Join LAN** no launcher e no `crates/core` para sessões Co-op locais.

**Critério de saída:** Campanha 1.0 → 1.x jogável com eventos adaptados e suporte a amigos entrando via LAN.

---

## Fase 5 — Expansão de Protocolo (Escala Futura)
**Objetivo:** Atualizar o cliente-alvo quando versões mais novas estiverem maduras.

- [ ] Adicionar novos adaptadores dentro de `crates/protocol` sem alterar `crates/core`.
- [ ] Garantir que novos adaptadores mantenham **Miliastra totalmente excluído** (0 arquivos, 0 pacotes e 0 ícones/entradas na tela).
- [ ] Utilizar ferramentas de RE (Craft Anything / REA / Frida / Wireshark) apenas pontualmente para fechar lacunas do novo protocolo.
