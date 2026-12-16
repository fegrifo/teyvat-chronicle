# 00 — Objetivos e Visão do Projeto

Este documento consolida os objetivos de produto, design de gameplay e estratégia técnica do **Teyvat Chronicle**.

---

## 1. Objetivo Central

Transformar uma cópia local do cliente em uma **campanha RPG cronológica (offline ou Co-op LAN)**, leve e fluida localmente, resgatando a atmosfera de lançamento (`1.0`) e pós-lançamento sem as travas de *Game-as-a-Service* (GaaS).

---

## 2. Estratégia de Patches e Compatibilidade

* **Base principal testável (`4.0.0` / `REL4.0.1`):**
  Permite jogar toda a jornada cronológica da **`1.0` até a `4.0`** com um único cliente, liberando regiões, banners, personagens e quests gradualmente pelo servidor (`TimelinePhase`).
* **Eventos históricos:**
  * Quando o cliente daquela era não estiver disponível no Ambiente A para validação ao vivo, os eventos temporários antigos são **reconstruídos server-side** (quests, spawns, domínios e recompensas como *Festering Desire* / *Espada Pútrida* na `1.2`) a partir de dados históricos arquivados.
* **Evolução "Patch-by-Patch" (troca de cliente sem perder o save):**
  * Como todo o progresso fica em `crates/core` (SQLite WAL + `.dat` portátil, agnóstico de versão), o usuário pode jogar uma era, descartar a pasta daquele cliente e apontar outro cliente no Launcher mantendo exatamente a mesma conta, personagens e inventário.
  * Adaptadores para patches antigos (`1.x`–`3.x`) ou futuros (`5.x+`) são adicionados em `crates/protocol` sob demanda quando o respectivo cliente estiver disponível no Ambiente A para validação.

---

## 3. Regras de Gameplay e Balanceamento

* **Resina (Custo Zero):** Flores de linha ley, domínios e bosses custam **`0` de resina** no servidor (`free_resin: true`), mantendo o desafio focado no combate e sem quebrar a UI do cliente.
* **Respawn Periódico:**
  * Baús simples: **2 dias (`48h`)**
  * Baús avançados (Sofisticado/Precioso/Luxuoso): **5 dias (`120h`)**
  * Bosses semanais: **2 dias (`48h`)**, com opção de **reset imediato por `60` Primogems**
  * Endgame (ex: Abismo Espiral): **7 dias (`168h`)**
* **Nível de Mundo Dinâmico por Zona:**
  * Áreas próximas a cidades seguras têm níveis baixos a médios;
  * Áreas distantes, ruínas e locais próximos a domínios dizimados sobem dinamicamente (podendo chegar a **nível `100+`**), combinando heurística espacial (distância + densidade de baús/elites) e overrides manuais.
* **Gacha Cronológico:** Mantém o sistema de desejos (pity 4★/5★ e 50/50), filtrando banners e pools pela `TimelinePhase` da campanha.
* **Co-op LAN sem travas:** Até 4 jogadores na rede local com `coop_shared_progression` habilitado (permitindo estátuas, baús compartilhados, domínios e eventos em grupo).
* **Skip sob demanda (`F9` / `/skip`):** Atalho para pular o diálogo/sub-quest ativo quando desejado, sem auto-skip forçado para não impedir o jogador de reassistir cutscenes.

---

## 4. Requisitos Técnicos, Legais e Multiplataforma

* **Legalidade e Clean-Room:** Zero distribuição de executáveis, assets ou tabelas proprietárias; zero modificação em disco da pasta do jogo; fluxo em dois ambientes (**Ambiente A** de análise profunda isolada → **Relatórios Clean-Room** → **Ambiente B** em Rust `Apache-2.0`).
* **Nada de Miliastra, nunca:** Zero arquivos necessários, zero pacotes e nenhum ícone ou entrada na tela.
* **Persistência:** **SQLite com WAL** por perfil/campanha + exportação/importação em **`.dat`** portátil com CRC32.
* **Launcher Multiplataforma (Windows & Linux):**
  * GUI desktop leve em Rust (`eframe`/`egui`), seletor nativo da pasta do jogo e atualizador rápido do próprio launcher via GitHub (ou repositório configurável).
  * No **Linux**, execução simplificada via **`gamemoderun` + Proton (`umu-run`)** para máxima compatibilidade sem instalações manuais complexas de dependências do Windows.

---

## 5. Modularidade e Download Sob Demanda por Era/Nação (Objetivo Futuro)

* **Motivação:** Evitar que o jogador precise baixar ou manter todo o volume do cliente completo de uma só vez quando desejar jogar apenas uma era ou nação específica.
* **Estratégia em duas etapas:**
  * **Curto prazo (pragmática):** Gerenciamento seletivo de cutscenes (`.usm` em `VideoAssets/` por era/quest/gênero) e pacotes de áudio (`.pck` por idioma único), reduzindo dezenas de gigabytes sem alterar o empacotamento dos blocos `.blk`.
  * **Longo prazo (quando houver uma versão final congelada sem novos patches):** Mapear uma única vez o grafo estático de dependências de *AssetBundles*/`.blk` por nação, personagem e era, permitindo montar/baixar pacotes modulares apenas com o conteúdo necessário para a `TimelinePhase` ativa.

