# 01 — Arquitetura Técnica

## Visão Geral

O projeto utiliza o **cliente original compatível** fornecido pelo usuário apenas como motor de renderização, física, combate e áudio. Toda a inteligência de campanha, persistência, rede e regras de jogo roda localmente em um binário **Rust** dividido em três camadas desacopladas.

```text
+---------------------------------------------------------------+
|                         LAUNCHER (Rust)                       |
|  - Seleção da pasta do jogo (somente leitura)                 |
|  - Gerenciador de perfis / campanhas (.db / .dat)             |
|  - Inicialização do servidor local + redirecionamento em RAM  |
+-------------------------------+-------------------------------+
                                |
                                v
+---------------------------------------------------------------+
|                    PROTOCOL ADAPTER (crates/protocol)         |
|  - HTTP Dispatch / Login local                                |
|  - Servidor UDP / KCP + Criptografia de sessão (XOR / RSA)    |
|  - Serialização / Desserialização Protobuf (por versão-alvo)  |
|  - Traduz pacotes do cliente <-> eventos internos do Core     |
+-------------------------------+-------------------------------+
                                |
                                v
+---------------------------------------------------------------+
|                      GAME CORE (crates/core)                  |
|  - 100% agnóstico à versão do cliente                         |
|  - Linha do tempo de patches (1.0 -> 1.1 -> 1.2 -> ...)       |
|  - Regras: Resina livre, Reset semanal, Gacha cronológico     |
|  - Estado de mundo, Quests, Inventário, Co-op LAN             |
|  - Persistência: SQLite (WAL) + Export/Import portátil (.dat) |
+---------------------------------------------------------------+
```

## Por que essa separação é obrigatória

1. **Independência de versão:** O protocolo de rede (`CmdIds`, layout de Protobufs e criptografia) muda entre versões do cliente. Isolar isso em `crates/protocol` garante que, ao suportar uma versão mais nova no futuro, toda a lógica de campanha, regras e saves do `crates/core` permaneça intacta.
2. **Cliente fixo como estratégia inicial:** Em vez de tentar acompanhar todas as versões simultaneamente, o projeto escolhe **uma única versão-alvo consolidada (`4.0.0` / `REL4.0.1`)** e simula a progressão histórica (1.0 em diante) **no servidor**, liberando regiões, personagens, banners e quests gradualmente.
3. **Exclusão permanente de Miliastra:** Nenhuma camada (`launcher`, `crates/protocol` ou `crates/core`) deve exigir arquivos, implementar pacotes ou exibir ícones/entradas de interface relacionados a Miliastra — mesmo ao adicionar adaptadores para versões futuras do cliente.

## Estratégia de Persistência (SQLite WAL + `.dat`)

- **Durante o jogo:** Cada campanha/conta local usa um banco **SQLite em modo WAL** (*Write-Ahead Logging*). Isso garante leituras/escritas concorrentes sem travamentos, integridade contra quedas de energia e latência de sub-milissegundo.
- **Portabilidade (`.dat`):** O launcher oferece exportação/importação da campanha para um formato de arquivo único `.dat` (estruturado e versionado) para facilitar backups, compartilhamento de saves ou edição avançada opcional pelo usuário.

## Como lidar com dados estáticos sem distribuir assets

O servidor precisa saber quais IDs de itens, personagens, monstros e quests existem. Como não distribuímos `ExcelBinOutput` nem `BinOutput` no repositório:

- O projeto mantém apenas **schemas de leitura** e **definições próprias de campanha** (ex: quais IDs pertencem a qual "Era/Patch" da campanha, tabelas de peso de gacha cronológico e regras de reset semanal).
- Na primeira configuração da pasta do jogo, um **extrator/indexador local** (parte do launcher) lê os metadados necessários diretamente da cópia do usuário (ou de um pacote de dados gerado localmente por ele) e popula o índice local do servidor.

## Modo Co-op / LAN

- Por padrão, o servidor escuta apenas em `127.0.0.1` (single-player offline).
- Ao ativar o modo **Host LAN**, o servidor passa a aceitar conexões na rede local (`0.0.0.0:<porta>`) para que outros jogadores com a mesma versão do cliente e apontando para o IP do host entrem na sessão de mundo (`World`/`Scene`).
