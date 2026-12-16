# 02 — Diretrizes Legais, Segurança e Distribuição

Este documento define os limites práticos para manter o **Teyvat Chronicle** distribuível, auditável, seguro e livre de redistribuição de propriedade intelectual de terceiros.

## 1. O que NUNCA entra no repositório nem nos binários distribuídos

- Executáveis, DLLs, bibliotecas ou binários do cliente oficial.
- Assets extraídos do jogo (modelos 3D, texturas, áudios, vídeos, shaders, `AssetBundles`, arquivos `.blk` ou `.pck`).
- Dumps brutos de tabelas proprietárias (`ExcelBinOutput`, `BinOutput`, `TextMap`, diálogos oficiais).
- Injetores de DLL, patches binários ou rotinas de adulteração de memória contra executáveis protegidos de terceiros.

## 2. Licenciamento (`AGPL-3.0-or-later`) e Interoperabilidade Limpa

- O workspace Rust (`crates/core`, `crates/protocol`, `crates/launcher`) é licenciado sob **`AGPL-3.0-or-later`**, garantindo compatibilidade jurídica aberta no ecossistema de servidores locais/LAN enquanto permanece um **binário nativo único em Rust + SQLite WAL** (sem dependências externas de banco de dados).
- As chaves criptográficas locais do servidor (`SigningKey.der`, `dispatchKey.bin`, `dispatchSeed.bin`) são geradas e mantidas localmente no diretório de dados do usuário (`~/.local/share/teyvat-chronicle/keys/` ou `./keys/`), sem caminhos relativos acoplados a repositórios externos.
- O Launcher inicializa o executável configurado pelo usuário exclusivamente por variáveis padrão do sistema operacional (`HTTP_PROXY`, `HTTPS_PROXY`, `WINEPREFIX`, `STEAM_COMPAT_DATA_PATH`), exigindo um cliente de desenvolvimento/comunidade já compatível com proxy/dispatch customizado para conexões locais.

## 3. Identidade e Marca

- **Não usar marcas registradas** no nome do projeto, executáveis, domínios ou interfaces.
- Deixar explícito no `README.md` que o software é um servidor local/LAN e gerenciador de campanhas independente, sem vínculo com a desenvolvedora original e sem qualquer interação com servidores oficiais.

## 4. Limite da Estratégia de Eventos Antigos

- Eventos antigos cujas interfaces ainda existam ou dependam apenas de quests, spawns de mundo, domínios e lojas são reproduzidos diretamente pelo servidor.
- Eventos antigos cujas UIs exclusivas não existam na versão-alvo (`4.0.0`) são adaptados server-side (missões no mundo aberto + desafios + recompensas históricas), preservando a progressão sem distribuir assets antigos.
