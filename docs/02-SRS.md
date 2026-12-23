# 02. Especificação de requisitos de software (SRS) e arquitetura

| Campo | Valor |
|---|---|
| Status | Proposto (fase 1, para revisão do GPM e do Jean) |
| Versão | 0.2, 2026-12-16 (resultados dos spikes do M0, seção 15); 0.1, 2026-12-03 |
| Autor | Principal Systems Architect |
| Entrada | `01-PRD.md` v0.3 (inclui a revisão 0.2 do Jean e o bloqueio do WhatsApp confirmado por ele em 2026-12-03), `05-PARECER-POLITICAS.md`, `00-ANALISE-OPENBOT.md` |
| Documentos ligados | `03-MAPA-DE-FLUXO.md` (diagramas), `04-ROADMAP-MVP.md` (GPM) |

Convenções:
- **Meta** = alvo a medir, não medição. **Spike** = protótipo curto que decide uma escolha antes de construir em cima (lista na seção 15).
- IDs de requisito do PRD entre parênteses: (WF-02), (RNF-SEG-02).
- "Instância" = um núcleo Optimuslyss rodando: no desktop ou na VPS (modo servidor).
- **Sala limpa (RNF-OSS-02).** Este documento foi escrito só a partir da `00`, do PRD e do parecer. O autor não leu o código do OpenBot. Cada ideia aproveitada da `00` está citada com a seção de origem na seção 14. Nomes, parâmetros, textos e esquemas abaixo são próprios.

---

## 1. Escopo e premissas

O SRS cobre o MVP do PRD (seção 6, itens "MVP") e deixa ganchos para o pós-MVP (HUB-04 OAuth, BIB-05 sincronização, CUS-04, interface na Cloudflare). SRV-04 (WhatsApp) está bloqueado por política (decisão do Jean, PRD §10.5) e não tem desenho aqui além de "não fazer". O único canal do MVP é o Telegram.

### 1.1 Premissas e o que muda se elas mudarem

| Premissa (estado em 2026-12-03) | Se mudar |
|---|---|
| **Licença Apache-2.0** (PRD §10.1, decidida) | MIT/MPL-2.0: nada muda no desenho. GPL/AGPL: o modo servidor vira "distribuição por rede" (AGPL) e as dependências precisam ser recompatibilizadas (`cargo-deny` com outra lista). Qualquer licença não OSI quebra a SignPath (RNF-OSS-01). |
| **CLIs do MVP: Claude Code, Codex, OpenCode, Antigravity** (PRD §10.3). O pedido do GPM citava só Claude Code e Codex como premissa; sigo o PRD 0.3, que é posterior. | Só Claude Code e Codex: o adaptador ACP sai do MVP (economiza cerca de 1,5 semana), e OpenCode/Antigravity entram depois pelo mesmo adaptador genérico. Nenhuma tabela muda. |
| **VPS autohospedada pelo usuário, sem serviço do projeto** (PRD §2, §10.2) | Um serviço hospedado pelo projeto mudaria quase tudo: multiusuário com isolamento por inquilino (contêiner por usuário), Postgres, cobrança, e os termos do caso (b) do parecer deixariam de ser "o usuário roda na máquina dele". Fora do desenho atual. |
| **Termos dos provedores** conforme o parecer (`05` §2) | Mudança de estado (ex.: Anthropic proíbe o caso (a)) se aplica pelo catálogo assinado (seção 8.4), sem nova versão do app. Mudança de mecanismo (ex.: Codex remove o app-server) exige novo adaptador. |
| **Sem servidor central** (PRD 7.4) | Telemetria e KPIs ficam sem destino (pergunta aberta Q1). |

### 1.2 Fora deste SRS
Código, dependências instaladas, CI rodando, repositório remoto. O roadmap (`04`) é do GPM, em cima das seções 15 e 16.

---

## 2. Visão da arquitetura

### 2.1 Ideia central: um núcleo, dois hospedeiros, uma interface

O mesmo núcleo Rust (`oly-core`) roda em dois hospedeiros:
- **Desktop:** dentro do processo Tauri v2, com a interface na webview do sistema (WebView2 no Windows, WebKitGTK no Linux).
- **Servidor:** num binário `oly-server` sem janela (axum), dentro de Docker na VPS do usuário, que serve a mesma interface web pelo navegador.

A interface (React) é uma só e fala com o núcleo por um **catálogo único de comandos e eventos** (seção 7) com dois transportes: IPC do Tauri no desktop e WebSocket na VPS. O desktop também abre a instância da VPS (SRV-02): nesse caso o núcleo local repassa os comandos à VPS, e a webview nunca vê o token do dispositivo.

```mermaid
flowchart LR
  subgraph Desktop["Desktop (Tauri v2)"]
    UI1["Interface React<br/>(webview, não confiável)"]
    IPC["Ponte IPC<br/>comandos tipados + capabilities"]
    CORE1["oly-core<br/>políticas, agentes, workflows, rotinas"]
    DB1[("SQLite local<br/>+ FTS5 + sqlite-vec")]
    VAULT1["Cofre do SO<br/>(chave mestra)"]
    CLI1["CLIs oficiais<br/>(processos filhos em sandbox)"]
    UI1 --> IPC --> CORE1
    CORE1 --> DB1
    CORE1 --> VAULT1
    CORE1 --> CLI1
  end
  subgraph VPS["VPS do usuário (Docker)"]
    PROXY["Caddy (HTTPS)<br/>ou Cloudflare Tunnel"]
    SRV["oly-server (axum)<br/>REST + WebSocket + UI estática"]
    CORE2["oly-core (o mesmo)"]
    DB2[("SQLite<br/>(mesmo esquema + tabelas de servidor)")]
    KEY2["Chave mestra<br/>(Docker secret, fora do banco)"]
    CLI2["CLIs instalados pelo usuário"]
    PROXY --> SRV --> CORE2
    CORE2 --> DB2
    CORE2 --> KEY2
    CORE2 --> CLI2
  end
  BROWSER["Navegador do usuário"] --> PROXY
  CORE1 -- "WSS + token de dispositivo (SRV-02)" --> PROXY
  TG["Telegram Bot API"] <-->|"long polling"| CORE2
  PROV["Provedores de modelo<br/>(Anthropic, OpenAI, Gemini, OpenRouter, Ollama...)"]
  CORE1 --> PROV
  CORE2 --> PROV
  CFP["Cloudflare Pages<br/>(pós-MVP, UI estática opcional)"] -.-> BROWSER
```

### 2.2 O que roda onde

| Camada | Responsabilidade | Não faz |
|---|---|---|
| **Núcleo Rust (`oly-core`)**, em qualquer instância | Toda regra de negócio e toda checagem de segurança: permissões de arquivo, comando, rede e MCP (EST-04, RNF-SEG-02); regras de termos dos provedores (seção 8); fila durável de tarefas; execução de agentes, equipes, workflows e rotinas; validação, layout e histórico do canvas (WF-02); registro de uso e custo; cofre e redação de segredos; auditoria; índice da biblioteca. | Nunca confia em dado vindo da interface sem validar. Nunca lê credenciais dos CLIs. |
| **Hospedeiro desktop (`apps/desktop`, Tauri)** | Janela, bandeja, notificações do SO, atualizador assinado, registro de comandos IPC com capabilities, ponte de eventos, cofre do SO, cliente WSS para a VPS (SRV-02), webhook local em loopback (ROT-03). | Lógica de negócio. |
| **Hospedeiro servidor (`apps/server`, axum)** | HTTPS atrás do proxy, login com senha + TOTP, sessões, dispositivos pareados, WebSocket do catálogo, webhooks assinados, UI estática embutida, canal do Telegram. | Multiusuário (fora do MVP, PRD §8). |
| **Interface (`web/`, React)** | Telas, canvas, estado de exibição, réplica local do documento do canvas para resposta imediata, validação otimista com o mesmo código Rust compilado para WASM. | Nenhuma decisão de permissão. Nenhum segredo (nem o token do dispositivo). |
| **Cloudflare** (pós-MVP, opcional) | Pages: hospedar a mesma UI estática, apontando para a VPS do usuário. Tunnel/Access: alternativa ao Caddy para expor a VPS sem abrir portas. | Workers e banco não são usados: não existe servidor do projeto (PRD 7.4). |

### 2.3 Modos de execução

| Modo | Onde | Quem aciona | Particularidades |
|---|---|---|---|
| `desktop` | Windows 10+/Linux | O dono, pela janela; rotinas locais; webhook local; Telegram enquanto o app está aberto | Cofre do SO; sandbox Landlock (Linux) ou Job Object (Windows) |
| `server` | Docker na VPS | O dono pelo navegador ou pelo desktop pareado; rotinas 24/7; webhooks; Telegram | Chave mestra em arquivo; **API key por padrão** (ROT-04, SRV-01); sem cofre do SO |
| `desktop → server` | Desktop apontado para a VPS | O dono | O núcleo local é só cliente: comandos repassados por WSS |

---

## 3. Stack e decisões de arquitetura (ADRs)

Formato curto: contexto, decisão, alternativas, consequência.

### ADR-01. Núcleo em Rust, independente do Tauri
- **Contexto:** o mesmo núcleo precisa rodar com janela e sem janela (SRV-01).
- **Decisão:** workspace Cargo com crates de domínio que não dependem do Tauri. O Tauri e o axum são só hospedeiros. Runtime `tokio`; erros com `thiserror`; logs com `tracing`.
- **Alternativas:** núcleo dentro do app Tauri (impede o modo servidor); núcleo em Node (perde memória, desempenho e o sandbox por `pre_exec`).
- **Consequência:** a mesma suíte de testes do núcleo vale para as duas instâncias.
- **MSRV:** Rust **1.93** para o workspace inteiro (`rust-version` no `Cargo.toml` raiz, herdado pelos hospedeiros), verificado no job `msrv` do CI. Motivo: o `specta` RC usa `fmt::from_fn`, estável só no 1.93; o `rusqlite` ≥ 0.41 pede 1.89 e o Tauri 2.13 pede 1.92 ([S-05](spikes/S-05-sqlite.md), [S-06](spikes/S-06-bindings.md)).

### ADR-02. Interface em React 19 + TypeScript + Vite, canvas com `@xyflow/react`
- **Contexto:** canvas pesado (WF-01: 300 nós e 400 conexões a 60 fps), WebKitGTK no Linux, shadcn pedido, contribuidores externos (P4).
- **Decisão:** React 19 com React Compiler, TypeScript estrito, Vite, Tailwind CSS 4, shadcn/ui (Radix, MIT), ícones Lucide (ISC), `@xyflow/react` 12 (MIT) para o canvas. Estado: TanStack Query para comandos, Zustand para o canvas e os fluxos ao vivo, TanStack Router, i18next (pt-BR e en).
- **Por que não SolidJS:** o SolidJS reage mais fino, mas não tem xyflow nem shadcn oficiais; o gargalo de um canvas com 300 nós é layout, pintura e composição do DOM na webview, não o diff do framework, desde que os nós sejam memoizados e o arrasto não re-renderize o grafo inteiro.
- **Mitigação WebKitGTK (risco da `00` §7.1 e do PRD §9):** escada de recuo, na ordem: (1) nível de detalhe por zoom (abaixo de 50%, nós viram caixas sem rótulo nem alças); (2) `onlyRenderVisibleElements`; (3) arestas desenhadas numa camada `<canvas>` única; (4) trocar o renderizador por um próprio em Canvas 2D/WebGL. O modelo do documento e o protocolo (seção 9) não mudam em nenhum degrau, porque vivem no núcleo.
- **Resultado do S-01 ([relatório](spikes/S-01-canvas.md)):** sem recuo o WebKitGTK ficou **abaixo do piso de 45 fps** (arrastar tela 25–28 fps, zoom 32–36 fps); o Blink (proxy do WebView2) passou no p50. **Decisão: `@xyflow/react` + recuo no M5.** Degraus 1 e 2 em todas as plataformas; degrau 3 (arestas em `<canvas>`) **só no Linux**, porque no Blink piora. Com isso, no WebKitGTK, arrastar tela e arrastar nó batem a meta (≈ 60 fps, p95 18–19 ms); o zoom fica acima do piso (≈ 56 fps) e abaixo da meta (p95 ≈ 46 ms). Degrau 4 não aplicado. **Lançar no Linux fica condicionado** a repetir a medição do zoom numa tela de 60 Hz com GPU integrada antes de fechar o M5 (a medição foi em 180 Hz com GPU dedicada); se cair abaixo do piso, o degrau 4 volta à mesa só para o zoom.
- **Mínimos:** WebKitGTK ≥ 2.42 (Tailwind 4 usa recursos equivalentes ao Safari 16.4); o app confere na abertura e explica se faltar. WebView2 evergreen.

### ADR-03. Interface ↔ núcleo: catálogo único de comandos, tipos gerados
- **Contexto:** o mesmo contrato precisa servir IPC do Tauri e WebSocket da VPS, com tipos TS gerados (pedido do GPM) e capabilities do Tauri v2 (RNF-SEG-02).
- **Decisão:**
  - Os comandos e eventos são definidos uma vez no crate `oly-api`, como funções `async` com parâmetros e resultados `serde` + `specta`.
  - Um macro gera, para cada comando: um `#[tauri::command]` próprio (assim cada comando entra nas capabilities por nome) e uma entrada no roteador JSON-RPC do servidor.
  - `specta-typescript` gera `web/src/api/bindings.ts` (tipos) e um cliente com duas implementações de transporte (`TauriTransport`, `WsTransport`). Um teste de CI falha se os bindings commitados divergirem dos gerados.
  - Fluxos de alta frequência (tokens do modelo, eventos de execução) usam `tauri::ipc::Channel` no desktop e notificações JSON-RPC no WebSocket, com o mesmo formato `{topic, seq, data}`.
- **Alternativas:** `tauri-specta` puro (ainda em versão rc; usável fixando a versão, mas não cobre o servidor); OpenAPI + gerador (pesado para IPC); um único comando genérico `rpc` (perde capabilities por comando).
- **Consequência:** adicionar um comando = uma função Rust + regenerar bindings. A política de quem pode chamar o quê fica em um lugar.
- **Resultado do S-06 ([relatório](spikes/S-06-bindings.md)): seguir como escrito, sem `tauri-specta`.** O que ficou fixado:
  - o catálogo é um `macro_rules!` (`catalog!`) no `oly-api`; o `tauri_commands!()` só emite tokens e é expandido no hospedeiro, então o `oly-api` não depende do Tauri (ADR-01); o `build.rs` do desktop gera `allow-<comando>`/`deny-<comando>`;
  - todo comando recebe `&CallContext` do hospedeiro na assinatura (vazio por enquanto; ganha principal e instância com o `oly-core`, 7.1);
  - servidor WS: o upgrade é recusado (403) com `Origin` fora da allowlist (a própria origem do servidor; a do Vite só em build de debug; `OLY_SERVER_ALLOWED_ORIGINS` substitui); **bind só em loopback até o M7** (endereço fora do loopback dá erro; sem opção de liberar antes da autenticação, SRV-01);
  - cada requisição roda numa tarefa própria, no máximo **32 por conexão** (rodando ou esperando escrita); acima disso, erro `busy` (-32000, `retryable`) na hora; a desconexão aborta as tarefas em andamento;
  - `specta` 2.0.0-rc.28 e `specta-typescript` 0.0.15 fixados com `=`; subir de propósito, regenerando os bindings.
  - Latência IPC pela webview real (WebKitGTK): média 0,39–0,47 ms por chamada, dentro da meta de 5 ms (12.2).

### ADR-04. Banco local: SQLite (WAL) com `rusqlite`, um escritor dedicado
- **Decisão:** SQLite em modo WAL, `rusqlite` **≥ 0.43** com SQLite embutido (feature `bundled`, SQLite ≥ 3.54.1, FTS5 incluso; versões anteriores caem no RUSTSEC-2026-0459, memória não inicializada ao abrir banco com `-wal` de outro tamanho de página), migrations versionadas e imutáveis (`rusqlite_migration`), **um único escritor** (tarefa dedicada que recebe operações por canal e grava em transação) e um pool pequeno de leitores em threads bloqueantes. A interface nunca espera I/O de banco na thread de UI.
- **Busca:** FTS5 para texto; `sqlite-vec` (MIT/Apache) para vetores da biblioteca e da memória.
- **Resultado do S-05 ([relatório](spikes/S-05-sqlite.md)): seguir, com recuo no FTS.** Linux, Windows (MSVC) e `wasm32` do `oly-wf-model` compilam no CI.
  - **Texto:** com ~50 mil pedaços (10 mil documentos, 10.6), `ORDER BY rank` puro passa da meta nas consultas amplas (termo comum p95 83–96 ms; prefixo amplo 100–121 ms), porque o `bm25` pontua todo pedaço que casa. Recuo adotado: `library_fts` com `prefix='3 4'` (custo **+154 MiB** de índice por 50 mil pedaços) **e** uma guarda: se a consulta casa com ≥ 10% dos pedaços, ordena por `rowid DESC` (os mais novos) em vez de `bm25`; a contagem de pedaços fica em cache. A interface exige ≥ 3 letras antes de `*`. Com os dois, todo grupo fica ≤ 17 ms no p95. A ordem "mais novos primeiro" nas buscas amplas é **proposta pendente de confirmação do Jean** (Q11, M4).
  - **Vetor:** `float[768]` por força bruta deu p95 66–144 ms localmente (conforme a carga). **Medir na máquina de referência antes do M3**; se passar de 200 ms, recuar para `int8[768]` do `sqlite-vec` (p95 37–47 ms aqui; recall não medido).
- **Sem event sourcing:** tabelas de estado + auditoria com retenção + histórico de lotes do canvas com snapshot periódico. Motivo: a `00` §4 registra o crescimento descontrolado de um log de eventos (seção 14).
- **Backup antes de migrar** (RNF 7.3): `VACUUM INTO` para um arquivo datado; mantém os 3 últimos.
- **Alternativas:** `sqlx` (async, mas o SQLite é síncrono por baixo e as queries checadas em compilação complicam o build); Postgres (desnecessário para um usuário por instância).

### ADR-05. Banco da VPS: o mesmo SQLite
- **Contexto:** o PRD tira do MVP "vários usuários na mesma instância" (§8). A VPS é uma instância do mesmo núcleo.
- **Decisão:** o modo servidor usa o **mesmo esquema** SQLite, mais as tabelas de servidor (seção 6). Backups com `VACUUM INTO` agendado e, opcionalmente, Litestream (Apache-2.0) para um bucket do usuário.
- **Quando mudar:** multiusuário ou serviço hospedado → Postgres. Não está no horizonte.

### ADR-06. Arquivos como fonte da verdade onde o usuário edita
- Instruções do agente (`AGENTS.md` na pasta do agente, fora da pasta de trabalho dele, EST-02; o agente usa a última versão confirmada no app, `m2-plano` §3.2), itens da biblioteca (BIB-01) e workflows (`*.oflow.json`, WF-04) são arquivos. O banco guarda índice, metadados e histórico.
- Mudanças externas (o usuário edita no editor ou no Obsidian) são detectadas por `notify` e reindexadas.
- **Versões (BIB-02):** repositório próprio de versões endereçado por conteúdo (blobs `zstd` em `data/versions/`, tabela `file_versions`), com diff por `similar`. Não usamos git, para não colidir com um `.git` que o usuário já tenha na pasta.

### ADR-07. Sandbox de processos
- **Contexto:** sem sandbox de SO, as permissões de pasta (EST-04) valem só para as ferramentas do próprio app, não para o que um CLI faz sozinho (`00` §7.3).
- **Linux:** **Landlock** (crate `landlock`, em `oly-sandbox::landlock`), herdado por todos os netos. O conjunto de regras é montado no processo pai; no filho, entre o `fork` e o `exec`, só rodam `setsid()` (tira o filho do terminal de quem o abriu) e `landlock_restrict_self`. `apply(cmd, &policy, min_level)` limpa o ambiente (`env_clear`; só passam `BASE_ENV` e a lista do CLI), recusa se o kernel der menos que `min_level` e devolve o nível obtido ao chamador; o filho não sobe se o kernel aplicar menos que esse nível. Resultado do S-03: [relatório](spikes/S-03-landlock.md).
  - **Regras:** leitura e escrita na pasta de trabalho, na pasta temporária da sessão e em `/dev/null`; leitura e execução nas pastas do sistema e de instalação do CLI; a **pasta de configuração do CLI fica só leitura**, com escrita só nas subpastas de estado medidas por versão (lista no catálogo, 8.4; o núcleo não lê essa pasta, ver 8.3). Sem `/dev/tty` nem `/dev/pts`. Nenhum socket UNIX com caminho fora das pastas liberadas. TCP: só `connect` na porta 443.
  - **Níveis** (`oly_sandbox::Level`, mostrados na interface): `Full` exige os direitos de arquivo da **ABI 9** (`ResolveUnix`, **kernel ≥ 7.1**); `Partial` = Landlock mais antigo (a partir do kernel 5.13; TCP por porta a partir da ABI 4, kernel 6.7); `Unavailable` = sem Landlock (e sempre no Windows e no macOS). Sem a ABI 9, um processo isolado escapava pedindo a um processo de fora que agisse por ele, por socket UNIX com caminho: D-Bus da sessão (`systemd-run --user touch <fora>` criava o arquivo), `docker.sock`, `ssh-agent`. Em kernel < 7.1 essa fuga continua aberta; por isso o nível é `Partial`.
  - **Lacunas conhecidas por CLI** (`oly_sandbox::Gap`, listas em `oly_agents::cli::*_GAPS`, com teste): qualquer lacuna limita o nível a `Partial`, mesmo com ABI 9, e a interface **nunca mostra "completo"** para esse CLI. Codex: `WritableConfigRoot` (os bancos SQLite dele ficam na raiz de `~/.codex`, que precisa ficar gravável; um agente pode plantar hook ou MCP que roda depois, fora do sandbox, quando o usuário abrir o Codex sozinho). `agy`: `SharedTerminals` (a ferramenta de shell dele só funciona com `/dev/pts` liberado, o que expõe os outros terminais do usuário; padrão: não liberar). OpenCode: `NoNetworkFilter` (ele se conecta a uma porta efêmera do próprio servidor interno). Claude: nenhuma.
  - **Sandbox interno dos CLIs:** o do Claude e o do Codex (0.175) usam bubblewrap, que precisa de montagens, e o Landlock proíbe montar. Os dois ficam **desligados** e o nosso é a barreira. Codex (`oly_agents::cli::codex::thread_start_params`): `Full` → `danger-full-access` + aprovação `never`; `Partial` → `danger-full-access` + `on-request`; `Unavailable` → `workspace-write` + `on-request`, com o sandbox do Codex ligado. Como o Codex tem lacuna, no Linux ele hoje fica em `Partial`, com aprovação. O `--sandbox` do `agy` não foi testado e fica desligado.
- **Windows (MVP):** **Job Object** (encerra a árvore inteira, limita memória e processos, impede escapar do job) + ambiente limpo + modos de permissão do próprio CLI (`--add-dir`, listas de permissão, sandbox do Codex quando existir). **Isso não é isolamento de arquivos.** O app mostra "isolamento parcial" e exige confirmação extra para ligar um CLI com escrita fora da pasta do agente. AppContainer fica para o pós-MVP (spike S-03b): exige alterar ACLs das pastas do usuário (mudança no sistema, RNF-OSS-06) e quebra parte dos CLIs.
- **Contêiner (modo servidor):** o próprio Docker é a primeira barreira (usuário não root, raiz somente leitura, sem socket do Docker); Landlock por cima. O S-03 confirmou o Landlock dentro de Docker 29 e Podman 6 com o seccomp padrão; o nível depende do kernel do host (VPS com kernel < 7.1 fica `Partial`).
- **Rede:** o filtro do Landlock é **por porta, não por destino**: "só 443" ainda deixa o CLI falar com qualquer servidor HTTPS. O MVP não filtra domínios de saída dos CLIs. As ferramentas do próprio app (HTTP, nó HTTP) passam pela checagem de rede do núcleo.

### ADR-08. Cofre: chave mestra no cofre do SO, segredos cifrados no banco
- **Decisão (envelope):** cada instância tem uma chave mestra de 256 bits.
  - Desktop: a chave mestra fica no cofre do SO pelo crate `keyring` (Windows Credential Manager; Secret Service no Linux).
  - Servidor: a chave mestra vem de um arquivo montado como Docker secret (`OLY_MASTER_KEY_FILE`), nunca do banco nem de variável de ambiente impressa em log.
  - Cada segredo (API key, token do bot, env e headers de MCP) é cifrado com XChaCha20-Poly1305 (RustCrypto), com o ID e o tipo do segredo como dado associado, e gravado na tabela `secrets`.
- **Por que não "um segredo por entrada do cofre":** o Credential Manager limita cada entrada a 2.560 bytes (tokens OAuth do pós-MVP passam disso), e um caminho único serve desktop e servidor. **Diverge do texto literal do HUB-01** ("nunca em banco"); atende o RNF-SEG-01 ("nunca em texto claro"). Ver seção 16, D1.
- **Linux sem Secret Service** (ex.: sessão sem chaveiro): o app pede uma senha local e deriva a chave com Argon2id; nunca grava a chave em texto. Avisa o usuário.
- **Redação de segredos:** registro de todos os valores secretos carregados (e suas formas base64, URL-encoded e JSON-escapadas) num autômato Aho-Corasick, mais padrões de chaves conhecidas. Aplicado na camada de `tracing`, nos erros devolvidos à interface, em exports, na auditoria, nas mensagens de canal e na telemetria.

### ADR-09. Agentes: runtime nativo para APIs, adaptadores para CLIs
- **APIs (HUB-01/02):** cliente HTTP próprio em Rust (`reqwest` + `rustls`, SSE) com três formatos de fio: Anthropic Messages, OpenAI-compatível (OpenAI, OpenRouter, Ollama, LM Studio e endpoints compatíveis) e Gemini. O laço do agente (ferramentas, memória, compactação) é do próprio Optimuslyss. Nada passa por outro agente intermediário.
- **CLIs (HUB-03):** cada CLI roda como **agente**, com o próprio laço e as próprias ferramentas, dentro do sandbox. Adaptadores (detalhe na seção 8.2):
  - `ClaudeCliAdapter`: binário `claude` oficial, modo não interativo com entrada e saída `stream-json`.
  - `CodexAppServerAdapter`: `codex app-server` (JSON-RPC por stdio, documentado pela OpenAI para apps hospedeiros).
  - `AcpAdapter`: cliente ACP genérico (crate `agent-client-protocol`, Apache-2.0) para `opencode acp`, `agy acp` e outros CLIs ACP.
- **Ferramentas do app para CLIs:** uma **ponte MCP em loopback** (crate `rmcp`, transporte HTTP "streamable") expõe memória, biblioteca, equipe, canvas e projeto a qualquer CLI que fale MCP, com token aleatório por sessão.
- **Protocolo interno próprio** (`AgentEvent`: texto parcial, raciocínio, chamada de ferramenta, resultado, uso de tokens, pedido de aprovação, fim de turno, erro). Os adaptadores traduzem para ele; nenhum formato de fornecedor vira a língua interna (`00` §6.2).
- **Resultado do S-04 ([relatório](spikes/S-04-contratos-cli.md)): seguir com os quatro.** Os parsers moram em `oly-agents::cli` (`claude`, `codex`, `acp`, `agy`), longe do `ModelProvider` (`oly-providers`): uma linha em, `Result<Vec<AgentEvent>, ParseError>` fora, com listas `HANDLED`/`IGNORED` por tipo de mensagem e testes de contrato sobre fixtures sanitizadas por versão de CLI (`crates/oly-agents/tests/fixtures/<cli>/<versão>/`). O `codex app-server` é marcado **`[experimental]`** pelo próprio Codex: comparar o esquema gerado (`generate-json-schema`) a cada versão nova do catálogo e bloquear as que quebrem o contrato. OpenCode segue condicionado a gravar um turno com provedor logado. Login e cota: 8.2 e 8.6.
- **Decididas pelo Jean em 2026-12-16** (S-03 e S-04; Q8–Q10 aceitas):
  - **(a) Claude isolado das configurações do usuário:** rodar com `--setting-sources project,local` e um `env` próprio via `--settings` (que zera a URL da API). Motivo: mesmo com o ambiente limpo, o Claude tentou `127.0.0.1:8787`, vindo do bloco `env` das configurações do usuário (arquivo não lido; o `connect` sumiu com a opção). Custo: hooks, plugins e permissões do usuário não rodam nas execuções do app.
  - **(b) `agy` rotulado "isolamento parcial" no MVP**, sem `/dev/pts` por padrão (shell do `agy` desligado). Devpts privado (user + mount namespace no `pre_exec`, antes do Landlock; 1–2 dias) só se ele virar um CLI muito usado.
  - **(c) Codex com `CODEX_HOME` próprio do app** (ex.: `data/cli/codex/`), em vez de abrir exceção à regra 1(b) da 8.3 para calcular o hash de `config.toml`/`hooks.json` do usuário. Viabilidade: o login teria de ser feito pelo binário oficial dentro desse HOME (`account/login/start` do app-server ou `codex login --device-auth` com `CODEX_HOME` definido), o que o parecer `05` §2.3 e §2.6 permitem (o app pode disparar o login do Codex; o login não é copiado, é feito de novo; continua uma conta por CLI). Ganhos: a configuração do usuário (MCP, hooks) deixa de entrar nas execuções do app, e o que um agente plantar nessa pasta não alcança o Codex que o usuário abre sozinho. Custos: o usuário faz login duas vezes; o `auth.json` dessa pasta entra na lista de negação (8.3, 1a); a raiz continua gravável, então um agente ainda pode plantar hook para a **próxima execução do app** (dentro do sandbox, mas com as pastas de outro agente). Mitigação a medir: o núcleo reescreve `config.toml` e `hooks.json` a partir do próprio modelo antes de cada execução (escreve, não lê). A lacuna `WritableConfigRoot` só sai se essa medição fechar o caminho.

### ADR-10. Workflows: modelo e validação num crate compartilhado com a interface
- `oly-wf-model` não depende de I/O e compila para nativo e para `wasm32` (via `wasm-bindgen`). Contém: esquema do documento, tipos de porta, validação estrutural, aplicação de operações, cálculo de inversas e layout.
- A interface usa o WASM para responder na hora (ex.: recusar uma conexão incompatível durante o arrasto); o núcleo usa o nativo como autoridade. É o mesmo código, então interface e agente obedecem às mesmas regras (WF-02).
- Expressões e templates: `minijinja` (Apache-2.0) para templates e condições; `serde_json_path` (MIT) para JSONPath. Uma linguagem só para o usuário aprender.

### ADR-11. Rotinas e tarefas duráveis
- Fila de tarefas e jobs internos em tabelas SQLite com *lease* (prazo de posse) e chave de idempotência. Após crash, tarefas com lease vencido voltam para `interrupted` e seguem a política da seção 10.4 (RNF 7.3).
- Cron com `croner` + `chrono-tz` (fuso do usuário); texto legível na interface com `cronstrue` (MIT, tem pt-BR).
- Eventos de arquivo com `notify` + debounce (ROT-02).

### ADR-12. Modo servidor
- `axum` + `tower` (limites de corpo, timeouts, limite de taxa com `governor`), UI estática embutida (`rust-embed`), HTTPS terminado no Caddy (Let's Encrypt automático) ou num Cloudflare Tunnel.
- Senha com Argon2id; TOTP obrigatório (`totp-rs`) com códigos de recuperação; sessão por cookie `__Host-` HttpOnly, Secure, SameSite=Strict; checagem de `Origin` em toda mutação e no upgrade do WebSocket.
- Imagem Docker: base mínima, usuário sem root, raiz somente leitura, volume `/data`, **sem nenhum CLI** (RNF-OSS-09), assinada com cosign e com SBOM (RNF-OSS-12).

### ADR-13. Canal Telegram por long polling
- Cliente HTTP próprio da Bot API (`getUpdates` com long polling). Não precisa de porta aberta, então funciona também no desktop enquanto o app está aberto.
- Opcional no modo servidor: servidor local da Bot API (perfil do `docker compose`) para arquivos acima de 20 MB (SRV-03).

### ADR-14. Distribuição
- Windows: instalador NSIS por usuário (sem admin), WebView2 em modo `downloadBootstrapper` (baixa o instalador oficial só se faltar; nada embutido, RNF-OSS-11), assinatura pela SignPath depois da primeira release sem assinatura (RNF-OSS-07).
- Linux: `.deb`, `.rpm` e AppImage gerados pelo bundler do Tauri; checksums SHA-256 e assinatura Sigstore (cosign `sign-blob`) das releases.
- Atualizações: plugin de atualização do Tauri, com manifesto e pacotes assinados por chave Ed25519 própria (RNF-SEG-06). Em `.deb`/`.rpm` o app só avisa; quem atualiza é o gerenciador de pacotes.

---

## 4. Organização do código

```
optimuslyss/
├─ crates/
│  ├─ oly-domain       tipos, IDs, erros (serde + specta), sem I/O
│  ├─ oly-store        SQLite: escritor, leitores, migrations, repositórios
│  ├─ oly-secrets      chave mestra (keyring | arquivo), envelope, redator
│  ├─ oly-policy       permissões (EST-04), termos dos provedores (8.4), aprovações
│  ├─ oly-sandbox      spawn de processos: Landlock, Job Object, ambiente limpo
│  ├─ oly-catalog      catálogo assinado: modelos, preços, termos, CLIs
│  ├─ oly-providers    clientes HTTP de modelo (Anthropic, OpenAI-compat, Gemini)
│  ├─ oly-agents       runtime nativo, adaptadores de CLI, ponte MCP, memória, contexto
│  ├─ oly-wf-model     documento do workflow, operações, validação, layout (nativo + wasm)
│  ├─ oly-wf-engine    execução de workflows
│  ├─ oly-scheduler    rotinas: cron, arquivo, webhook; jobs internos
│  ├─ oly-library      biblioteca: índice, seções de DESIGN.md, versões, embeddings
│  ├─ oly-channels     Telegram
│  ├─ oly-api          catálogo de comandos e eventos, roteador, contexto de chamada
│  └─ oly-core         raiz de composição: Core::start(config, host)
├─ apps/
│  ├─ desktop          hospedeiro Tauri v2
│  └─ server           hospedeiro axum (binário oly-server)
├─ web/                interface React (build único para Tauri e para o servidor)
├─ catalog/            fonte do catálogo (JSON) + script de assinatura
├─ deploy/             Dockerfile, compose.yaml, Caddyfile, guia de hardening
└─ docs/
```

Regra de dependência: hospedeiros → `oly-api` → `oly-core` → `oly-domain`; `oly-domain` ← todos; `oly-policy` não depende de provedores; hospedeiros só dependem de `oly-core` e `oly-api`. **O núcleo nunca depende de `oly-api`:** os tipos que ele publica para a interface (erro `ApiError`, eventos `CoreEvent` e o `EventSink`) moram em `oly-domain`, com `specta`, e o `oly-api` só os reexporta. A aresta `oly-api → oly-core` existe desde o M1, então o contrário é erro de ciclo do Cargo (decidido em 2026-12-16, revisão do PR #22).

---

## 5. Banco local (esquema inicial)

Convenções: IDs são ULID em texto com prefixo (`prj_`, `agt_`, `tsk_`...); datas em UTC, texto ISO-8601; dinheiro em **micro-USD inteiros** (`*_musd`); JSON em colunas `TEXT` com `CHECK(json_valid(...))`; nenhuma coluna guarda segredo em claro.

```sql
-- Instância e configuração
CREATE TABLE instance_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);  -- instance_id, mode, schema_version
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL CHECK(json_valid(value)), updated_at TEXT NOT NULL);

-- Segredos (envelope, ADR-08)
CREATE TABLE secrets (
  id TEXT PRIMARY KEY,                 -- sec_...
  kind TEXT NOT NULL,                  -- api_key | bot_token | mcp_env | mcp_header | webhook_token | totp_seed | oauth_token
  label TEXT NOT NULL,
  nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, key_version INTEGER NOT NULL,
  fingerprint TEXT NOT NULL,           -- 4 últimos caracteres para exibição, nunca o valor
  created_at TEXT NOT NULL, rotated_at TEXT
);

-- Provedores, modelos e catálogo
CREATE TABLE providers (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('api','local','cli','oauth')),
  vendor TEXT NOT NULL,                -- anthropic | openai | gemini | openrouter | openai_compat | ollama | lmstudio | claude_code | codex | opencode | antigravity | acp_generic
  billing TEXT NOT NULL CHECK(billing IN ('metered','subscription','local')),
  label TEXT NOT NULL, base_url TEXT, secret_id TEXT REFERENCES secrets(id),
  status TEXT NOT NULL,                -- connected | error | detected | logged_out | blocked
  status_detail TEXT, config TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(config)),
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX one_subscription_per_vendor ON providers(vendor) WHERE billing = 'subscription';  -- uma conta por CLI (8.3)

CREATE TABLE cli_runtimes (
  provider_id TEXT PRIMARY KEY REFERENCES providers(id) ON DELETE CASCADE,
  exe_path TEXT NOT NULL, version TEXT, sha256 TEXT,
  integrity TEXT NOT NULL CHECK(integrity IN ('verified','unverifiable','mismatch','blocked_version')),
  auth_state TEXT NOT NULL CHECK(auth_state IN ('unknown','logged_in','logged_out')),
  checked_at TEXT NOT NULL
);

CREATE TABLE catalog_state (            -- última versão aplicada do catálogo assinado (8.4)
  section TEXT PRIMARY KEY,            -- models | prices | terms | cli_releases | cli_blocklist
  version TEXT NOT NULL, published_at TEXT NOT NULL, source TEXT NOT NULL, applied_at TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body))
);

CREATE TABLE fx_rates (day TEXT, base TEXT, quote TEXT, rate REAL NOT NULL, source TEXT NOT NULL, PRIMARY KEY(day, base, quote));

-- Projetos, agentes, permissões
CREATE TABLE projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT, root_path TEXT NOT NULL,
  created_at TEXT NOT NULL, archived_at TEXT
);
CREATE TABLE agents (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, role TEXT, description TEXT,
  icon TEXT,                           -- emoji ou caminho da imagem
  workdir TEXT NOT NULL,               -- pasta de trabalho agents/<id>/work/; o AGENTS.md fica em agents/<id>/, fora da área gravável do agente (D-9, m2-plano §3.1)
  provider_id TEXT REFERENCES providers(id), model_id TEXT, reasoning TEXT,
  approval_policy TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(approval_policy)),
  server_subscription_ack TEXT,        -- JSON {terms_version, at}: aceite do aviso de automação (8.5)
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE agent_projects (agent_id TEXT REFERENCES agents(id) ON DELETE CASCADE, project_id TEXT REFERENCES projects(id) ON DELETE CASCADE, PRIMARY KEY(agent_id, project_id));
CREATE TABLE grants (                   -- EST-04, BIB-03
  id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
  scope TEXT NOT NULL CHECK(scope IN ('path','command','network','mcp','library')),
  target TEXT NOT NULL,                -- caminho canônico, padrão de comando, host, id do servidor MCP, prefixo da biblioteca
  can_read INTEGER NOT NULL, can_write INTEGER NOT NULL, can_exec INTEGER NOT NULL,
  require_approval INTEGER NOT NULL DEFAULT 0,
  origin TEXT NOT NULL CHECK(origin IN ('default','project','user'))
);
CREATE TABLE teams (id TEXT PRIMARY KEY, name TEXT NOT NULL, project_id TEXT REFERENCES projects(id), coordinator_id TEXT NOT NULL REFERENCES agents(id), limits TEXT NOT NULL CHECK(json_valid(limits)));
CREATE TABLE team_members (team_id TEXT REFERENCES teams(id) ON DELETE CASCADE, agent_id TEXT REFERENCES agents(id), role TEXT, PRIMARY KEY(team_id, agent_id));

-- Memória (EST-03)
CREATE TABLE memories (
  id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
  body TEXT NOT NULL CHECK(length(body) <= 1000),
  tier TEXT NOT NULL CHECK(tier IN ('core','recall')),     -- core = sempre no contexto; recall = por busca
  author TEXT NOT NULL CHECK(author IN ('agent','user')),
  user_locked INTEGER NOT NULL DEFAULT 0,                  -- o agente não altera o que o usuário fixou
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE VIRTUAL TABLE memories_fts USING fts5(body, content='memories', content_rowid='rowid', tokenize='unicode61 remove_diacritics 2');

-- Conversas, tarefas, passos, aprovações
CREATE TABLE threads (
  id TEXT PRIMARY KEY, agent_id TEXT REFERENCES agents(id), project_id TEXT REFERENCES projects(id),
  channel TEXT NOT NULL CHECK(channel IN ('app','web','telegram','routine','team')),
  external_ref TEXT,                   -- chat_id do Telegram etc.
  cli_session_ref TEXT,                -- id de sessão do CLI para retomar
  created_at TEXT NOT NULL
);
CREATE TABLE messages (
  id TEXT PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK(role IN ('user','agent','system','tool')),
  principal TEXT NOT NULL,             -- owner | guest:<id> | agent:<id> | routine:<id> | webhook:<id>
  provenance TEXT NOT NULL,            -- human | tool_output | file | web | channel | agent
  body TEXT NOT NULL CHECK(json_valid(body)), created_at TEXT NOT NULL
);
CREATE VIRTUAL TABLE messages_fts USING fts5(text, content='', tokenize='unicode61 remove_diacritics 2');

CREATE TABLE tasks (                    -- fila durável (ADR-11)
  id TEXT PRIMARY KEY, project_id TEXT REFERENCES projects(id),
  root_id TEXT NOT NULL, parent_id TEXT REFERENCES tasks(id), depth INTEGER NOT NULL,
  agent_id TEXT NOT NULL REFERENCES agents(id), thread_id TEXT REFERENCES threads(id),
  principal TEXT NOT NULL,             -- herdado da raiz; decide as regras de termos (8.5)
  trigger TEXT NOT NULL,               -- ui | channel | routine | webhook | delegation | workflow
  title TEXT NOT NULL, input TEXT NOT NULL CHECK(json_valid(input)),
  status TEXT NOT NULL CHECK(status IN ('queued','waiting_slot','running','waiting_approval','waiting_quota','paused','interrupted','done','failed','cancelled')),
  result TEXT, error_code TEXT, error_detail TEXT,
  attempt INTEGER NOT NULL DEFAULT 0, lease_owner TEXT, lease_until TEXT,
  idempotency_key TEXT UNIQUE,
  budget_musd INTEGER, spent_musd INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL, started_at TEXT, finished_at TEXT
);
CREATE INDEX tasks_ready ON tasks(status, created_at) WHERE status IN ('queued','waiting_slot');

CREATE TABLE task_steps (               -- linha do tempo detalhada (PRJ-02, HUB-06)
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  kind TEXT NOT NULL,                  -- model_turn | tool_call | delegation | approval | file_change | message
  agent_id TEXT, provider_id TEXT, model_id TEXT,
  summary TEXT NOT NULL, payload_blob TEXT,   -- hash no repositório de blobs
  input_tokens INTEGER, output_tokens INTEGER, cost_musd INTEGER,
  status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT,
  UNIQUE(task_id, seq)
);

CREATE TABLE approvals (                -- PRJ-04
  id TEXT PRIMARY KEY, project_id TEXT, task_id TEXT REFERENCES tasks(id), agent_id TEXT,
  action TEXT NOT NULL,                -- fs_delete | fs_write_outside | exec | net | workflow_run | subscription_in_server ...
  resource TEXT NOT NULL, detail TEXT NOT NULL CHECK(json_valid(detail)),  -- já redigido
  status TEXT NOT NULL CHECK(status IN ('pending','approved','denied','expired')),
  requested_at TEXT NOT NULL, expires_at TEXT NOT NULL,
  decided_by TEXT, decided_via TEXT CHECK(decided_via IN ('desktop','web','telegram')), decided_at TEXT
);

CREATE TABLE timeline (                 -- PRJ-02: feed por projeto, consulta rápida com filtro por agente
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL,
  agent_id TEXT, ref_id TEXT NOT NULL, summary TEXT NOT NULL
);
CREATE INDEX timeline_by_project ON timeline(project_id, at DESC);

-- Uso, custo, orçamento (CUS)
CREATE TABLE usage_events (
  id TEXT PRIMARY KEY, at TEXT NOT NULL, instance_id TEXT NOT NULL,
  provider_id TEXT NOT NULL, vendor TEXT NOT NULL, model_id TEXT NOT NULL, billing TEXT NOT NULL,
  agent_id TEXT, project_id TEXT, task_id TEXT, workflow_id TEXT, run_id TEXT,
  input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
  cache_read_tokens INTEGER NOT NULL DEFAULT 0, cache_write_tokens INTEGER NOT NULL DEFAULT 0, reasoning_tokens INTEGER NOT NULL DEFAULT 0,
  duration_ms INTEGER NOT NULL,
  est_cost_musd INTEGER,               -- NULL para assinatura sem valor informado (CUS-02)
  price_version TEXT,                  -- versão da tabela de preços usada
  reported_cost_musd INTEGER,          -- quando o provedor/CLI informa
  quota_pct REAL,                      -- quando o CLI informa
  synced_at TEXT                       -- pós-MVP (envio à VPS)
);
CREATE INDEX usage_by_day ON usage_events(substr(at,1,10), provider_id);
CREATE TABLE usage_daily (day TEXT, provider_id TEXT, model_id TEXT, agent_id TEXT, workflow_id TEXT, input_tokens INTEGER, output_tokens INTEGER, est_cost_musd INTEGER, PRIMARY KEY(day, provider_id, model_id, agent_id, workflow_id));
CREATE TABLE budgets (
  id TEXT PRIMARY KEY, scope TEXT NOT NULL CHECK(scope IN ('global','project','agent','workflow')), scope_id TEXT,
  period TEXT NOT NULL CHECK(period IN ('day','month')), limit_musd INTEGER NOT NULL,
  on_limit TEXT NOT NULL CHECK(on_limit IN ('warn','pause'))
);
CREATE TABLE budget_alerts (budget_id TEXT REFERENCES budgets(id) ON DELETE CASCADE, period_key TEXT, threshold INTEGER, fired_at TEXT NOT NULL, PRIMARY KEY(budget_id, period_key, threshold));

-- Workflows (WF)
CREATE TABLE workflows (
  id TEXT PRIMARY KEY, project_id TEXT REFERENCES projects(id), file_path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL, schema_version INTEGER NOT NULL, head_rev INTEGER NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE wf_batches (               -- seção 9
  id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
  rev INTEGER NOT NULL, base_rev INTEGER NOT NULL,
  actor TEXT NOT NULL,                 -- user | agent:<id>
  task_id TEXT, intent TEXT,           -- frase curta do agente: o que o lote faz
  ops TEXT NOT NULL CHECK(json_valid(ops)), inverse TEXT NOT NULL CHECK(json_valid(inverse)),
  review TEXT NOT NULL CHECK(review IN ('none','pending','accepted','undone','partly_undone')),
  created_at TEXT NOT NULL, reviewed_at TEXT,
  UNIQUE(workflow_id, rev)
);
CREATE TABLE wf_snapshots (workflow_id TEXT, rev INTEGER, doc TEXT NOT NULL, PRIMARY KEY(workflow_id, rev));  -- a cada 50 revisões
CREATE TABLE wf_versions (id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, rev INTEGER NOT NULL, label TEXT NOT NULL, file_version_id TEXT NOT NULL, created_by TEXT NOT NULL, created_at TEXT NOT NULL);  -- WF-04
CREATE TABLE wf_runs (
  id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, rev INTEGER NOT NULL,
  trigger TEXT NOT NULL, principal TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('queued','running','waiting_approval','done','failed','cancelled','interrupted')),
  started_at TEXT, finished_at TEXT, error TEXT, cost_musd INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE wf_run_nodes (
  run_id TEXT REFERENCES wf_runs(id) ON DELETE CASCADE, node_id TEXT, iteration INTEGER NOT NULL DEFAULT 0, attempt INTEGER NOT NULL,
  status TEXT NOT NULL, input_blob TEXT, output_blob TEXT, error TEXT,
  started_at TEXT, finished_at TEXT, tokens INTEGER, cost_musd INTEGER,
  PRIMARY KEY(run_id, node_id, iteration, attempt)
);

-- Rotinas (ROT)
CREATE TABLE routines (
  id TEXT PRIMARY KEY, name TEXT NOT NULL,
  target_kind TEXT NOT NULL CHECK(target_kind IN ('agent','workflow')), target_id TEXT NOT NULL,
  trigger_kind TEXT NOT NULL CHECK(trigger_kind IN ('cron','file','webhook')),
  trigger TEXT NOT NULL CHECK(json_valid(trigger)),   -- {cron, tz} | {path, glob, debounce_ms} | {secret_id}
  payload_template TEXT,
  overlap TEXT NOT NULL CHECK(overlap IN ('skip','queue')), missed TEXT NOT NULL CHECK(missed IN ('run_once','skip')),
  state TEXT NOT NULL CHECK(state IN ('active','paused','auto_paused')),
  failures_in_row INTEGER NOT NULL DEFAULT 0, next_run_at TEXT, created_at TEXT NOT NULL
);
CREATE TABLE routine_runs (id TEXT PRIMARY KEY, routine_id TEXT NOT NULL REFERENCES routines(id) ON DELETE CASCADE, task_id TEXT, run_id TEXT, status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT, cost_musd INTEGER, output_summary TEXT);
CREATE TABLE jobs (id TEXT PRIMARY KEY, kind TEXT NOT NULL, payload TEXT NOT NULL, run_at TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, lease_until TEXT);

-- Biblioteca (BIB) e versões de arquivo
CREATE TABLE library_items (
  id TEXT PRIMARY KEY, rel_path TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK(kind IN ('design_system','prompt','script','workflow_template','doc_template','other')),
  name TEXT NOT NULL, description TEXT, tags TEXT NOT NULL DEFAULT '[]', origin_url TEXT,
  content_hash TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE library_sections (         -- BIB-06: seções endereçáveis de um DESIGN.md
  id TEXT PRIMARY KEY, item_id TEXT NOT NULL REFERENCES library_items(id) ON DELETE CASCADE,
  facet TEXT,                          -- colors | typography | spacing | motion | components | other
  heading_path TEXT NOT NULL,          -- "Design tokens > Cores"
  content_hash TEXT NOT NULL, start_line INTEGER NOT NULL, end_line INTEGER NOT NULL
);
CREATE TABLE project_refs (             -- BIB-06: a combinação, sem copiar arquivos
  project_id TEXT REFERENCES projects(id) ON DELETE CASCADE, section_id TEXT REFERENCES library_sections(id),
  pinned_hash TEXT NOT NULL,           -- conteúdo visto ao ligar; difere do atual = "referência mudou"
  added_at TEXT NOT NULL, PRIMARY KEY(project_id, section_id)
);
CREATE TABLE library_chunks (id INTEGER PRIMARY KEY, item_id TEXT NOT NULL REFERENCES library_items(id) ON DELETE CASCADE, section_id TEXT, text TEXT NOT NULL, hash TEXT NOT NULL);
CREATE VIRTUAL TABLE library_fts USING fts5(text, content='library_chunks', content_rowid='id', tokenize='unicode61 remove_diacritics 2', prefix='3 4');  -- índice de prefixo + guarda de amplitude na busca (ADR-04, S-05)
CREATE VIRTUAL TABLE library_vec USING vec0(chunk_id INTEGER PRIMARY KEY, embedding float[768]);  -- dimensão por modelo; tabela recriada ao trocar de modelo
CREATE TABLE embedding_config (id INTEGER PRIMARY KEY CHECK(id = 1), provider_id TEXT, model_id TEXT, dims INTEGER);

CREATE TABLE file_versions (            -- BIB-02, WF-04, AGENTS.md
  id TEXT PRIMARY KEY, scope TEXT NOT NULL, rel_path TEXT NOT NULL,
  blob_hash TEXT NOT NULL, size INTEGER NOT NULL, parent_id TEXT,
  author TEXT NOT NULL,                -- user | agent:<id>
  note TEXT, created_at TEXT NOT NULL
);
CREATE INDEX file_versions_by_path ON file_versions(scope, rel_path, created_at DESC);

-- MCP (EST-05)
CREATE TABLE mcp_servers (
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, transport TEXT NOT NULL CHECK(transport IN ('stdio','http')),
  command TEXT, args TEXT, url TEXT,
  env_secret_ids TEXT NOT NULL DEFAULT '{}', header_secret_ids TEXT NOT NULL DEFAULT '{}',  -- nome -> sec_...
  autostart INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE agent_mcp (agent_id TEXT REFERENCES agents(id) ON DELETE CASCADE, server_id TEXT REFERENCES mcp_servers(id) ON DELETE CASCADE, tool_allow TEXT, PRIMARY KEY(agent_id, server_id));

-- Canais (SRV-03)
CREATE TABLE channels (id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind = 'telegram'), label TEXT NOT NULL, secret_id TEXT NOT NULL REFERENCES secrets(id), config TEXT NOT NULL DEFAULT '{}', state TEXT NOT NULL);
CREATE TABLE channel_allow (
  channel_id TEXT REFERENCES channels(id) ON DELETE CASCADE,
  external_user_id INTEGER NOT NULL,   -- ID numérico do Telegram, nunca o @nome
  principal TEXT NOT NULL CHECK(principal IN ('owner','guest')),
  display TEXT, added_at TEXT NOT NULL, PRIMARY KEY(channel_id, external_user_id)
);
CREATE TABLE channel_bindings (channel_id TEXT REFERENCES channels(id) ON DELETE CASCADE, chat_id INTEGER NOT NULL, target_kind TEXT NOT NULL CHECK(target_kind IN ('agent','project')), target_id TEXT NOT NULL, PRIMARY KEY(channel_id, chat_id));

-- Auditoria (RNF-SEG-05)
CREATE TABLE audit_log (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL,
  actor TEXT NOT NULL, action TEXT NOT NULL, resource TEXT NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN ('allow','deny','approved','denied_by_user','error')),
  reason TEXT, task_id TEXT, detail TEXT,          -- redigido
  prev_hash TEXT NOT NULL, hash TEXT NOT NULL      -- encadeado: adulteração fica visível
);
```

Notas:
- **Blobs** (saídas grandes de nós, payloads de passos, versões de arquivo) ficam em `data/blobs/<hash>` com zstd; o banco guarda só o hash.
- **Retenção padrão** (configurável): auditoria 180 dias; `task_steps` e `wf_run_nodes` 90 dias (o resumo fica na tarefa e na execução); `usage_events` agregados em `usage_daily` e mantidos 13 meses; lotes do canvas mantidos enquanto o workflow existir, com snapshot a cada 50 revisões e compactação dos lotes já aceitos com mais de 30 dias.
- **Pastas da instância:** `data/` (banco, blobs, versões), `agents/<id>/` (pasta de trabalho padrão), `library/` (padrão, o usuário pode apontar outra pasta), `run/` (temporários de sessão, apagados no fim).

---

## 6. Banco da VPS

Mesmo arquivo de esquema da seção 5 (ADR-05), com `instance_meta.mode = 'server'`, mais:

```sql
CREATE TABLE web_admin (                -- um único usuário no MVP (PRD §8)
  id INTEGER PRIMARY KEY CHECK(id = 1), username TEXT NOT NULL,
  password_hash TEXT NOT NULL,         -- Argon2id
  totp_secret_id TEXT NOT NULL REFERENCES secrets(id),
  created_at TEXT NOT NULL, password_changed_at TEXT NOT NULL
);
CREATE TABLE recovery_codes (code_hash TEXT PRIMARY KEY, used_at TEXT);
CREATE TABLE web_sessions (
  id_hash TEXT PRIMARY KEY,            -- SHA-256 do ID do cookie; o ID em claro só existe no cookie
  created_at TEXT NOT NULL, last_seen_at TEXT NOT NULL, expires_at TEXT NOT NULL,
  ip TEXT, user_agent TEXT, totp_verified INTEGER NOT NULL
);
CREATE TABLE devices (                  -- dispositivos pareados (SRV-02): desktop no MVP, mobile no futuro
  id TEXT PRIMARY KEY, name TEXT NOT NULL, token_hash TEXT NOT NULL UNIQUE,
  scopes TEXT NOT NULL,                -- ex.: ["rpc"], ["rpc","sync"]
  created_at TEXT NOT NULL, last_seen_at TEXT, revoked_at TEXT
);
CREATE TABLE login_attempts (key TEXT NOT NULL, at TEXT NOT NULL);   -- key = ip | usuário; base do bloqueio progressivo
CREATE TABLE setup_token (token_hash TEXT PRIMARY KEY, expires_at TEXT NOT NULL);  -- primeiro acesso

-- Pós-MVP (BIB-05 e envio de uso)
CREATE TABLE sync_peers (device_id TEXT PRIMARY KEY REFERENCES devices(id), cursor TEXT, last_sync_at TEXT);
CREATE TABLE sync_manifest (rel_path TEXT PRIMARY KEY, hash TEXT NOT NULL, base_hash TEXT, updated_at TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0);
```

O desktop pareado guarda o token do dispositivo como segredo (envelope, ADR-08) e nunca o entrega à webview.

**Autenticação sim, conta central não (decisão do Jean, 2026-12-03).** Toda autenticação mora na instância do usuário: login da web (senha + TOTP) e dispositivos pareados. Um app mobile futuro entra como mais um dispositivo pareado, com o próprio token e escopos, revogável. O site do projeto não tem conta de usuário e não intermedeia conexões. Única exceção a reavaliar quando o mobile entrar no roadmap: notificação push (FCM/APNs exigem servidor com credenciais do projeto); alternativas sem servidor nosso são o Telegram e o ntfy/UnifiedPush na VPS do usuário.

---

## 7. Contratos

### 7.1 Convenções
- **Nomes:** `dominio.acao` no catálogo (`agent.create`). No Tauri vira o comando `dominio_acao`; no WebSocket, o método JSON-RPC `dominio.acao`.
- **Versão:** `protocol_version` inteiro. Mudança aditiva não muda a versão; mudança incompatível sobe a versão, e servidor e desktop aceitam a anterior por 2 versões do app.
- **Erros:** `{ code: string, message_key: string, params: object, retryable: bool }`. `code` é estável e em snake_case (ex.: `permission_denied`, `subscription_owner_only`). A interface traduz `message_key`; o texto nunca carrega segredo (redator, ADR-08).
- **Contexto da chamada:** todo comando recebe do hospedeiro, não da interface, o `principal` (`owner` no desktop; `owner` com sessão válida na web; `device:<id>` pareado) e a `instance`. A interface não consegue alegar outro principal.
- **Paginação:** cursor opaco + `limit` (máx. 200).
- **IDs** sempre gerados no núcleo.

### 7.2 Comandos (IPC do Tauri e JSON-RPC na VPS)

Tipos abreviados. `→` indica o retorno. Capabilities: todos os comandos ficam liberados só para a janela principal; comandos marcados ★ exigem confirmação no núcleo (o núcleo abre a confirmação, a interface só exibe).

| Domínio | Comando | Assinatura resumida |
|---|---|---|
| app | `app.hello` | `{protocol_version, client}` → `{instance_id, mode, version, capabilities}` |
| app | `app.subscribe` / `app.unsubscribe` | `{topics: Topic[], since?: Record<topic, seq>}` → canal de eventos (7.3) |
| instance | `instance.list` / `instance.select` | instâncias conhecidas ("este computador", VPS pareadas) |
| instance | `instance.pair_start` / `instance.pair_complete` | `{url}` → abre login da VPS na janela própria do Tauri; `{code}` → `{device_id}` |
| instance | `instance.export` | `{include: [...]}` → caminho do zip (sem segredos) (PRD 7.4) |
| instance | `instance.wipe` ★ | apaga banco, pastas da instância e chave mestra; não toca no login dos CLIs (avisa) |
| catalog | `catalog.status` / `catalog.refresh` | versões aplicadas, origem, assinatura válida |
| provider | `provider.list` / `provider.get` | |
| provider | `provider.add_api_key` | `{vendor, label, base_url?, key}` → testa com chamada barata; salva só se ok (HUB-01) |
| provider | `provider.detect_local` | sonda Ollama `:11434` e LM Studio `:1234` ou `{host, port}` (HUB-02) |
| provider | `provider.detect_clis` | procura os CLIs no PATH e nos locais padrão; versão, hash, integridade (HUB-03) |
| provider | `provider.cli_login_start` | só `codex` e `antigravity`; `{method: 'device_code' | 'browser'}` → `{verification_url, user_code}` (8.3) |
| provider | `provider.cli_verify` | roda a checagem de login do próprio CLI → `{auth_state}` |
| provider | `provider.terms` | `{provider_id}` → frase, link, data de leitura, estado por caso de uso |
| provider | `provider.remove` ★ | |
| model | `model.list` | `{provider_id}` → modelos com janela, preços e data da tabela |
| project | `project.create/update/archive/list/get` | (PRJ-01) |
| project | `project.overview` | contagem de agentes ativos e pendências por projeto (PRJ-02) |
| project | `project.timeline` | `{project_id, agent_id?, kinds?, cursor}` (PRJ-02) |
| project | `project.request` | `{project_id, text, attachments?}` → `{task_id}` para o coordenador (PRJ-03) |
| agent | `agent.create/update/delete/list/get` | identidade, provedor, modelo, raciocínio (EST-01, HUB-05) |
| agent | `agent.instructions_get/put` | `AGENTS.md` + contagem de tokens no modelo escolhido (EST-02) |
| agent | `agent.grants_get/put` ★ | permissões (EST-04); `put` exige confirmação quando amplia |
| agent | `agent.mcp_set` | servidores e ferramentas por agente (EST-05) |
| agent | `agent.ack_server_subscription` ★ | registra o aceite do aviso de automação (8.5) |
| memory | `memory.list/create/update/delete/search` | (EST-03) |
| chat | `chat.send` | `{agent_id or thread_id, text, attachments?, refs?: LibraryRef[]}` → `{task_id}` (BIB-04) |
| chat | `chat.history` | `{thread_id, cursor}` |
| task | `task.list/get/steps` | |
| task | `task.pause/resume/cancel` | (PRJ-03) |
| task | `task.reassign` | `{task_id, agent_id}` |
| task | `task.retry` | `{task_id, switch_model?: {provider_id, model_id}}` (HUB-06) |
| team | `team.create/update/delete/list/get` | |
| approval | `approval.list` | `{project_id?, status?}` |
| approval | `approval.decide` | `{approval_id, decision: 'approve' | 'deny'}` (PRJ-04) |
| workflow | `wf.create/list/get/delete/rename` | `get` → `{doc, rev, pending_batches}` |
| workflow | `wf.apply` | `{workflow_id, base_rev, ops: Op[], layout?: 'auto' | 'none'}` → `BatchResult` (seção 9; o usuário usa o mesmo caminho do agente) |
| workflow | `wf.undo` / `wf.redo` | desfaz/refaz o último lote do usuário |
| workflow | `wf.batch_review` | `{batch_id, action: 'accept' | 'undo'}` → `UndoResult` |
| workflow | `wf.presence` | `{workflow_id, editing: NodeId[]}` (TTL 10 s) |
| workflow | `wf.validate` | → `Issue[]` (estrutural + semântica) |
| workflow | `wf.arrange` | auto-organizar (gera um lote do usuário) |
| workflow | `wf.run` | `{workflow_id, from_node?, reuse_last_inputs?}` → `{run_id}` (WF-03) |
| workflow | `wf.run_cancel`, `wf.runs`, `wf.run_get` | |
| workflow | `wf.version_save/list/restore` | (WF-04) |
| workflow | `wf.node_types` | catálogo de tipos de nó com esquemas de configuração e portas |
| usage | `usage.summary` | `{group_by: ['day','provider','model','agent','workflow'], from, to, currency}` (CUS-02) |
| budget | `budget.list/set/delete` | (CUS-03) |
| routine | `routine.create/update/delete/list/get` | (ROT-01..03) |
| routine | `routine.pause/resume/run_now/history` | (ROT-05) |
| routine | `routine.webhook_secret_rotate` ★ | devolve a URL e o token **uma vez** |
| library | `library.tree/get/put/delete` | itens, metadados (BIB-01) |
| library | `library.sections` | `{item_id}` → seções e facetas (BIB-06) |
| library | `library.search` | `{query, mode: 'text' | 'semantic' | 'hybrid', kinds?}` (BIB-03) |
| library | `library.versions/diff/restore` | (BIB-02) |
| library | `library.save_from_project` | `{project_id, path, suggest_meta: bool}` (BIB-07) |
| project_refs | `project.refs_get/set/update_pinned` | combinação e "referência mudou" (BIB-06) |
| mcp | `mcp.list/add/update/remove/start/stop/logs` | (EST-05) |
| channel | `channel.telegram_connect` | `{bot_token}` → valida com `getMe`; salva como segredo |
| channel | `channel.allow_add/remove/list` | `{external_user_id, principal: 'owner' | 'guest'}` ★ para `guest` |
| channel | `channel.bind` | `{chat_id, target_kind, target_id}` |
| audit | `audit.query` / `audit.export` | |
| settings | `settings.get/set` | idioma, moeda, telemetria (opt-in), limites |

### 7.3 Eventos

Formato único: `{ topic: string, seq: u64, at: string, data: T }`. `seq` cresce por tópico; o servidor guarda os últimos 1.000 por tópico para retomar uma conexão (`app.subscribe` com `since`). Se a lacuna for maior, a interface recarrega o estado pelo comando `get` correspondente.

| Tópico | Dados | Frequência |
|---|---|---|
| `task.updated` | `{task_id, status, agent_id, project_id}` | baixa |
| `task.step` | `TaskStep` | média |
| `task.stream:<task_id>` | `{kind: 'text' | 'reasoning' | 'tool_call' | 'tool_result', delta}` agrupado a cada 16–33 ms | alta (Channel) |
| `agent.status` | `{agent_id, state: 'idle' | 'working' | 'waiting_approval' | 'error', task_id?}` | baixa |
| `approval.requested` / `approval.decided` | `Approval` | baixa |
| `wf.batch` | `{workflow_id, batch_id, rev, actor, ops, layout_moves, review}` | média |
| `wf.batch_reviewed` | `{batch_id, review, reverted_ops, kept_ops}` | baixa |
| `wf.presence` | `{workflow_id, editing}` (só no modo servidor com 2 abas) | baixa |
| `wf.run.node` | `{run_id, node_id, iteration, status, duration_ms, tokens, cost_musd}` | alta (Channel) |
| `wf.run.updated` | `{run_id, status}` | baixa |
| `usage.recorded` | `UsageEvent` resumido | média |
| `budget.alert` | `{budget_id, threshold, action}` | baixa |
| `routine.fired` / `routine.finished` | | baixa |
| `provider.status` | `{provider_id, status, detail}` (inclui `cli.auth_changed`, catálogo mudou o estado de termos) | baixa |
| `slot.usage` | `{vendor, running, limit, queued}` (HUB-06) | baixa |
| `mcp.status` | `{server_id, state, last_error}` | baixa |
| `library.changed` | `{item_id, kind: 'added' | 'changed' | 'removed'}`; `project.ref_stale` | baixa |
| `channel.rejected` | `{channel_id, reason}` (sem conteúdo) | baixa |

### 7.4 REST da VPS

Prefixo `/api/v1`. Tudo exige sessão (cookie) ou token de dispositivo (`Authorization: Bearer`), **exceto** o que está marcado como público. Corpo máximo 1 MiB, salvo upload.

| Método e rota | Público | Função |
|---|---|---|
| `GET /healthz` | sim | vivo (sem detalhes) |
| `GET /readyz` | não | banco, catálogo, canais |
| `POST /auth/setup` | sim, só enquanto não houver admin | `{setup_token, username, password}` → exige o token impresso no log da primeira subida (evita que um estranho crie o admin) |
| `POST /auth/setup/totp` | sessão parcial | confirma o primeiro código TOTP; devolve códigos de recuperação uma vez |
| `POST /auth/login` | sim (limitado) | `{username, password}` → sessão parcial |
| `POST /auth/login/totp` | sessão parcial | `{code}` ou `{recovery_code}` → sessão completa |
| `POST /auth/logout` | não | |
| `GET /auth/session` | não | |
| `POST /devices/pair` | não (sessão completa) | `{name}` → `{pair_code}` de uso único, 5 min |
| `POST /devices/pair/exchange` | sim, com `pair_code` | → `{device_id, token}` (o token aparece só aqui) |
| `GET /devices` / `DELETE /devices/{id}` | não | lista e revoga |
| `GET /ws` | não | upgrade WebSocket (7.5), checa `Origin` |
| `POST /blobs` / `GET /blobs/{hash}` | não | upload e download de arquivos (anexos, arquivos de projeto), limite configurável |
| `GET /export` | não, com reconfirmação TOTP | exportação da instância |
| `POST /hooks/{routine_id}` | **sim, assinado** | webhook (ROT-03): `X-Oly-Timestamp` + `X-Oly-Signature: sha256=HMAC(secret, timestamp + "." + body)`; recusa fora de ±5 min e assinatura repetida; 256 KiB |
| `GET /` e estáticos | sim | UI embutida, com CSP estrita |
| Pós-MVP: `POST /sync/manifest`, `GET|PUT /sync/files/{path}`, `POST /usage/batch` | não, escopo `sync` | BIB-05 e envio de uso |

Limites: login com 5 tentativas por 15 min por IP e por usuário, depois espera crescente; WebSocket com até 5 conexões por sessão.

### 7.5 WebSocket da VPS

- JSON-RPC 2.0 sobre `wss://.../api/v1/ws`, mensagens de texto até 1 MiB (arquivos vão por `/blobs`).
- Primeira mensagem obrigatória: `app.hello`. Sem ela em 5 s, fecha com 4401.
- Pedidos: `{"jsonrpc":"2.0","id":1,"method":"agent.list","params":{}}`. Respostas e erros no formato JSON-RPC, com `error.data` = erro da 7.1.
- Eventos: notificação `{"jsonrpc":"2.0","method":"event","params":{"topic","seq","at","data"}}`.
- `ping` a cada 20 s; sem resposta em 40 s, a conexão cai e o cliente reconecta com backoff exponencial (1 s a 30 s) e `since`.
- O token de dispositivo do desktop pareado vai no cabeçalho do upgrade (o cliente é o núcleo Rust, não a webview).
- Fechamentos: 4401 sem autenticação, 4403 escopo insuficiente, 4409 versão de protocolo incompatível, 4429 excesso de conexões.
- Por conexão: no máximo 32 requisições em andamento; acima disso, erro `busy` (-32000, `retryable`). A desconexão aborta as tarefas em andamento. Upgrade com `Origin` fora da allowlist recebe 403. Até o M7, o servidor só escuta em loopback (ADR-03, S-06).

### 7.6 Ferramentas que o app dá aos agentes

O mesmo registro serve o runtime nativo (chamada direta) e os CLIs (pela ponte MCP). Toda chamada passa pelo `oly-policy` antes de executar. Só cerca de 12 ferramentas vão diretas no contexto; as demais são achadas por `tools_find` e descritas sob demanda (ideia da `00` §5, seção 14).

| Grupo | Ferramentas | Nativo | CLI (ponte MCP) |
|---|---|---|---|
| Arquivos | `fs_list`, `fs_read`, `fs_search`, `fs_write`, `fs_edit`, `fs_delete` | sim | não (o CLI usa as próprias, dentro do sandbox) |
| Comando | `shell_run` | sim | não (idem) |
| Rede | `http_fetch` | sim | não |
| Memória | `memory_save`, `memory_find`, `memory_fix`, `memory_drop` | sim | sim |
| Biblioteca | `library_find`, `library_open`, `library_save` | sim | sim |
| Projeto | `project_refs` (combinação BIB-06), `project_note` (linha do tempo) | sim | sim |
| Equipe | `team_delegate`, `team_wait`, `team_report` | sim | sim |
| Canvas | `canvas_inspect`, `canvas_catalog`, `canvas_apply`, `canvas_check`, `canvas_request_run`, `canvas_runs` | sim | sim |
| Descoberta | `tools_find`, `tools_describe` | sim | sim |

Saídas de ferramenta, arquivos, páginas e mensagens de canal voltam ao modelo dentro de um envelope de origem (`<data source="file:..." trust="untrusted">`), nunca como instrução (RNF-SEG-04).

---

## 8. Provedores, CLIs e regras de termos

### 8.1 Famílias de provedor

| Família | Vendors | Como fala | Cobrança | Papel |
|---|---|---|---|---|
| API | anthropic, openai, gemini, openrouter, openai_compat | HTTP próprio (ADR-09) | `metered` | `ModelProvider` **e** runtime de agente nativo |
| Local | ollama, lmstudio | HTTP OpenAI-compatível | `local` (R$ 0) | idem |
| CLI | claude_code, codex, opencode, antigravity, acp_generic | processo filho (8.2) | `subscription` ou `metered` (CLI com API key) | **só** `AgentRuntime` |

**Regra de tipo (impede o "proxy de modelo", parecer 2.6.5 e cláusula 6(b) do Antigravity):** o trait `ModelProvider` (pedido avulso de completação, embeddings, resumos internos) só é implementado pelas famílias API e Local. Os adaptadores de CLI implementam apenas `AgentRuntime` (recebe uma tarefa, roda o laço do próprio CLI com as próprias ferramentas, devolve o resultado). Não existe caminho de código que use um CLI como função de inferência dentro do laço de outro agente. Tarefas internas que precisam de um modelo (compactação do runtime nativo, sugestão de tags na BIB-07, extração de memória) usam o "modelo utilitário" da instância, que só pode ser API ou Local; sem ele, esses recursos ficam desligados.

### 8.2 Adaptadores de CLI

| CLI | Mecanismo | Login | Verificação de login | Sessão | Ferramentas do app |
|---|---|---|---|---|---|
| Claude Code (assinatura) | binário `claude` oficial, `-p` com `--input-format stream-json --output-format stream-json`; instruções do agente via opção de prompt de sistema adicional | **Nunca** disparado pelo app: a tela mostra "rode `claude` num terminal e use `/login`" + botão "já entrei, verificar" | `claude auth status --json` (`loggedIn`; não gasta cota) | `--session-id` / `--resume` | `--mcp-config` apontando para a ponte, token por variável de ambiente expandida pelo CLI |
| Claude Code (API key) | o mesmo binário com `ANTHROPIC_API_KEY` no ambiente do filho; Agent SDK e ACP liberados, mas não necessários | n/a | teste da chave | idem | idem |
| Codex | `codex app-server` (JSON-RPC por stdio; **experimental** pelo próprio Codex) | o app pode disparar: device code ou navegador, pelos métodos do app-server; **não** usa o modo em que o app guarda tokens do ChatGPT | `account/read` do app-server | `thread/start` / `thread/resume` | MCP configurado na sessão |
| OpenCode | `opencode acp` | do próprio OpenCode (o app só detecta) | `opencode auth list` (o `initialize` não informa; sem provedor, o erro só aparece no prompt) | `session/new` / `session/load` | `mcpServers` em `session/new` |
| Antigravity | `agy acp --disable-telemetry` | o app pode disparar o login do CLI | `agy usage --json` com `status: "SUCCESS"` (não gasta cota; não há comando de status) | idem | idem |
| ACP genérico | `<cmd> acp` configurável | do CLI | idem | idem | idem |

Flags e métodos conferidos no [S-04](spikes/S-04-contratos-cli.md) (claude 2.1.347, codex 0.175.0, opencode 2.0.5, agy 1.5.28) e cobertos por testes de contrato por versão do CLI (PRD §9). Nenhuma verificação de login lê credencial nem faz chamada de modelo. As respostas de `auth status`, `account/read` e `agy usage` trazem e-mail, organização e plano: o núcleo só lê o booleano de login e a cota, e o resto passa pela redação (ADR-08).

### 8.3 O que o núcleo impede (parecer `05` §2.6, "impedir")

| Regra | Como o núcleo impõe |
|---|---|
| **1. Nunca ler, copiar, sincronizar ou exportar credenciais de CLI** | (a) Lista de negação embutida, não editável, no `oly-policy` (ex.: `~/.claude/.credentials.json`, `~/.claude.json`, `~/.codex/auth.json`, caches de login do `agy` e do OpenCode, e qualquer pasta de configuração de CLI marcada no catálogo), aplicada a **todas** as ferramentas do app (`fs_*`, nós de arquivo, `library_save`, BIB-07), ao exportador, ao backup e à sincronização, mesmo que o usuário dê permissão para a pasta pai. (b) O núcleo nunca abre esses caminhos: a verificação de login usa o próprio CLI. (c) Ambiente do filho: limpo (`env_clear`, ADR-07); só passam `BASE_ENV` e a lista do CLI, copiadas por nome do ambiente do app como valor opaco. O núcleo não interpreta nem registra variáveis de credencial (`CLAUDE_CODE_OAUTH_TOKEN` etc.); elas só entram no filho do CLI a que pertencem, se estiverem na lista dele, e nunca nos **outros** filhos (MCP, `shell_run`). (d) O login do CLI nunca é copiado entre instâncias (ROT-04, SRV-01). |
| **2. Nunca rodar CLI modificado nem falsificar identidade** | Integridade calculada na detecção: SHA-256 do executável resolvido comparado ao manifesto oficial da versão (do fornecedor, quando publicado, ou do catálogo). `mismatch` = bloqueado (`cli_modified`). `unverifiable` (sem manifesto para comparar) = permitido no desktop com aviso; no modo servidor, exige aceite (pergunta Q5). Versões na lista de bloqueio do catálogo = bloqueadas. Ao rodar CLI de assinatura, o núcleo remove do ambiente variáveis que trocam o destino ou a identidade do cliente (ex.: `ANTHROPIC_BASE_URL`, `ANTHROPIC_CUSTOM_HEADERS` e equivalentes listados no catálogo). Limpar o ambiente não basta no Claude: o bloco `env` das configurações do usuário reintroduz o destino (S-03); a correção é a decisão (a) do ADR-09, aceita pelo Jean (Q8). O núcleo também recusa configurações de plugins de login de terceiros conhecidos (lista no catálogo, ex.: plugin de auth Anthropic do OpenCode). |
| **3. Só o dono aciona agentes de assinatura** | Toda tarefa carrega `principal`, herdado da raiz por toda a árvore de delegação. Despacho de agente com provedor `billing = subscription` exige `principal = owner`. `guest:*` (Telegram liberado pelo dono para outra pessoa) e `webhook:*` (qualquer sistema externo pode chamar) recebem `subscription_owner_only`. Pergunta Q2 sobre webhooks. |
| **4. Nunca contornar limites** | Uma conta por CLI por instância (índice único `one_subscription_per_vendor`). Ao receber erro de cota do CLI, a tarefa vai para `waiting_quota` até o horário de reset informado (ou 1 h) e avisa; nunca troca de conta. Recuo para outro provedor só se o usuário configurou um recuo explícito, e só para API key ou local. O orçamento a 100% (CUS-03) pausa ou avisa; nunca troca de conta. |
| **5. Nunca usar CLI como proxy de modelo** | Regra de tipo da 8.1. O nó "agente" do workflow e o membro de equipe recebem tarefas inteiras; não há nó "completar texto" que aceite um CLI. |
| **Limite simultâneo por assinatura** (HUB-06) | Semáforo por `vendor` de assinatura, padrão 2, configurável de 1 a 8. Acima do limite, a tarefa fica em `waiting_slot`; o evento `slot.usage` alimenta a tela. |

### 8.4 Catálogo assinado (HUB-05)

- Um arquivo `catalog.json` com seções `models`, `prices` (com fonte e data), `terms`, `cli_releases` (hashes oficiais por versão e plataforma, quando o fornecedor publica), `cli_blocklist`, `cli_env_denylist`, `cli_credential_paths`.
- Publicado como asset das releases do GitHub do projeto, assinado com Ed25519 (minisign). O app embute uma cópia e a chave pública; busca a nova no máximo 1 vez por dia; recusa assinatura inválida ou versão mais antiga que a aplicada. A busca é declarada na política de privacidade e pode ser desligada (fica a cópia embutida).
- **Seção `terms`**, por vendor e por caso de uso:

```json
{
  "vendor": "claude_code", "auth": "subscription",
  "read_at": "2026-12-03", "source": "https://code.claude.com/docs/en/legal-and-compliance",
  "summary_key": "terms.claude_code.subscription",
  "cases": {
    "desktop_interactive": "allowed",
    "server_routine": "uncertain",
    "channel_owner": "uncertain",
    "channel_guest": "blocked",
    "webhook": "blocked",
    "app_triggered_login": "blocked",
    "acp_or_sdk": "blocked"
  },
  "server_requires_ack": true
}
```

- `allowed` roda; `uncertain` roda com aviso e, no modo servidor, só com aceite explícito gravado no agente; `blocked` recusa no núcleo com `terms_blocked` e o motivo. Uma mudança de estado no catálogo vale na próxima tarefa, sem nova versão.

### 8.5 Despacho de uma tarefa (portão de políticas)

Ordem fixa, no núcleo, antes de iniciar qualquer agente:
1. Agente e provedor existem e estão `connected`; integridade do CLI não é `mismatch` nem bloqueada.
2. Caso de uso derivado de (`mode`, `trigger`, `principal`): `desktop_interactive`, `server_routine`, `channel_owner`, `channel_guest`, `webhook`.
3. Estado dos termos (8.4). No modo servidor com Claude ou Codex por assinatura e caso `uncertain`, exige `agents.server_subscription_ack` com a versão de termos vigente; senão, `server_subscription_needs_ack` (a interface oferece trocar para API key, ROT-04). Antigravity não exige aceite.
4. Principal (8.3, regra 3).
5. Orçamento (CUS-03): se algum orçamento do escopo estiver em `pause` e esgotado, `budget_exhausted`.
6. Vaga no semáforo da assinatura; senão `waiting_slot`.
7. Profundidade e limites da equipe (10.2).

Cada recusa gera auditoria e um erro com código estável, e a tela explica em linguagem simples.

### 8.6 Custo e cota (CUS-01, CUS-02, CUS-04)
- Cada turno gera um `usage_event` com os tokens informados pelo provedor ou pelo CLI.
- `est_cost_musd` = tokens × preço da tabela vigente (`price_version` gravado). Assinatura: custo `NULL` e, quando o CLI informar, `quota_pct`; senão a tela diz "não disponível" (sem estimar dinheiro, CUS-02).
- Fonte da cota por CLI (S-04), sempre pela saída do próprio CLI: Claude no evento `rate_limit_event` (janelas de 5 h e 7 dias, 0 a 1, com reset); Codex em `account/rateLimits/read` e `account/rateLimits/updated` (primária de 300 min e secundária de 10080 min, `usedPercent`); `agy` no comando `agy usage --json` (`remaining_fraction` por grupo de modelos, 5 h e semanal). OpenCode não informa (herda a do provedor): "não disponível". O `total_cost_usd` do Claude com assinatura é preço de tabela, não cobrança: vai para `reported_cost_musd` só com API key.
- Conversão de moeda na exibição, com a cotação e a data (`fx_rates`), obtida de uma fonte pública diária e declarada.
- Precisão (KPI ≤ 10%): o custo estimado é comparado ao informado (`reported_cost_musd`) quando existe, e a diferença aparece no painel.

---

## 9. Protocolo de controle do canvas pelo agente (WF-02)

Princípio: **usuário e agente usam o mesmo caminho.** Toda mudança no workflow é um lote de operações aplicado pelo núcleo, que valida, calcula layout, grava a revisão e avisa a interface. A interface também envia lotes (arrastar, conectar, editar) com `actor = user`.

### 9.1 Documento

```json
{
  "schema_version": 1,
  "id": "wf_01J...", "name": "Resumo de PDFs recebidos",
  "nodes": [
    { "id": "n_01J...", "type": "trigger.webhook", "type_version": 1, "label": "Chegou e-mail",
      "config": { }, "pos": { "x": 0, "y": 0 }, "pinned": false }
  ],
  "edges": [
    { "id": "e_01J...", "from": { "node": "n_...", "port": "out" }, "to": { "node": "n_...", "port": "in" } }
  ]
}
```

- Cada `type` declara portas tipadas (`trigger`, `text`, `json`, `file`, `list<T>`, `bool`, `any`) e um JSON Schema da `config` (`wf.node_types`). `if` tem saídas `true`/`false`; `foreach` tem `item` (corpo) e `done`, e um nó `foreach.collect` pareado fecha o corpo.
- `pinned = true` quando o **usuário** posicionou o nó. O layout automático nunca move nó fixado.

### 9.2 Operações

| Op | Campos | Inversa gerada |
|---|---|---|
| `node.add` | `ref` (apelido local do lote, ex. `"$resumo"`), `type`, `label?`, `config?`, `place?: {after?: NodeRef, near?: NodeRef}` | `node.remove` |
| `node.set` | `node: NodeRef`, `label?`, `config_patch?` (JSON Merge Patch) | `node.set` com os valores anteriores dos campos tocados |
| `node.remove` | `node` (remove também as arestas ligadas) | `node.add` + `edge.add` com os mesmos IDs |
| `node.move` | `node`, `pos` (raro para o agente; comum para o usuário) | `node.move` |
| `edge.add` | `from: {node, port}`, `to: {node, port}` | `edge.remove` |
| `edge.remove` | `edge` ou `from`+`to` | `edge.add` |

`NodeRef` = ID existente ou `ref` criado no mesmo lote. O núcleo devolve o mapa `ref → id`.

### 9.3 Lote: pedido e resposta

```json
{ "workflow_id": "wf_...", "base_rev": 41, "intent": "Monta o fluxo: webhook → extrai PDF → resume → salva",
  "ops": [ { "op": "node.add", "ref": "$pdf", "type": "file.extract_pdf", "place": { "after": "n_trigger" } },
           { "op": "edge.add", "from": { "node": "n_trigger", "port": "out" }, "to": { "node": "$pdf", "port": "in" } } ] }
```

Resposta de sucesso: `{ ok: true, batch_id, rev: 42, ids: {"$pdf": "n_..."}, warnings: Issue[] }`.
Resposta de falha (nada aplicado): `{ ok: false, rev: 41, errors: [{ op_index, code, message, hint, current? }] }`.

Regras:
- **Atômico:** o lote é aplicado numa cópia; se qualquer operação falhar, nada muda.
- **Limites:** até 100 operações por lote e 1 lote por vez por workflow (o núcleo serializa por um ator por workflow aberto). Lotes do agente acima de 20 nós novos são aceitos, mas a interface anima em sequência (60 ms entre nós) para o usuário acompanhar.
- **Validação estrutural** (sempre, a mesma da interface, ADR-10): referências existem; tipo de nó existe; `config` passa no JSON Schema; porta existe e os tipos são compatíveis; não cria ciclo fora do corpo de um `foreach`; arestas do corpo não saem dele sem passar pelo `collect`; no máximo um nó por par de portas idêntico.
- **Códigos de erro** do lote: `unknown_ref`, `unknown_node_type`, `config_invalid` (com o caminho do campo), `port_unknown`, `port_type_mismatch` (com os tipos dos dois lados), `cycle`, `loop_scope`, `stale_conflict`, `node_busy_user`, `batch_too_large`, `workflow_locked_run`.
- A resposta de erro traz `hint` acionável e, quando útil, o estado atual do nó (`current`), para o agente corrigir sem reler tudo. É o "volta ao agente com o erro" do WF-02.
- **Validação semântica** (`canvas_check`/`wf.validate`, e sempre antes de rodar): gatilho presente, campos obrigatórios preenchidos, segredos referenciados existem, agentes referenciados existem e o principal pode usá-los, caminhos de arquivo dentro das permissões, nós inalcançáveis (aviso).

### 9.4 Layout pelo hospedeiro

O agente não calcula coordenadas. O núcleo (mesmo código no WASM para o "auto-organizar" da interface):
- **Incremental, padrão para lotes do agente:** camadas da esquerda para a direita. Um nó novo vai para a coluna seguinte à maior coluna dos seus predecessores (ou à do nó `place.after`), com `y` na média dos predecessores; colisões são resolvidas descendo para a próxima vaga livre de uma grade de 280 × 140 px. Só nós novos e nós não fixados criados pelo mesmo agente ainda em revisão podem se mover. Nó sem conexões vai para perto de `place.near`, ou abaixo do último nó do lote.
- **Completo (`wf.arrange`):** camadas por caminho mais longo a partir dos gatilhos, ordem dentro da coluna pela média dos vizinhos (duas passadas), respeitando fixados. Gera um lote do usuário, desfazível.
- Os movimentos de layout vêm no evento `wf.batch` (`layout_moves`), e a interface anima por 250 ms.
- Meta: validar + aplicar + layout de um lote de 50 operações num grafo de 300 nós em ≤ 50 ms no núcleo.

### 9.5 Revisão e desfazer por lote

- Todo lote de agente nasce com `review = pending`. A interface destaca os nós e arestas do lote com a cor do agente e mostra a barra "Aceitar · Desfazer lote · Pedir ajuste".
- **Aceitar:** limpa o destaque. Salvar, rodar o fluxo ou aceitar todos também aceitam os pendentes.
- **Desfazer lote:** aplica a inversa como um novo lote (`actor = user`), com regra de posse por campo:
  - cada campo de nó (`label`, cada chave de `config`, `pos`) e cada aresta guarda o último lote que o escreveu;
  - a inversa só reverte o que ainda pertence ao lote desfeito; o que o usuário mudou depois é mantido;
  - a resposta (`UndoResult`) lista `reverted_ops` e `kept_ops` ("mantidos por edição sua"), e o lote vira `undone` ou `partly_undone`.
- **Dependência entre lotes:** se um lote posterior do agente, ainda pendente, usa algo criado pelo lote que vai ser desfeito (ex.: conecta num nó dele), a confirmação lista os dois e desfaz em cascata, do mais novo para o mais antigo.
- `Ctrl+Z` desfaz o último lote **do usuário**; lotes do agente só pelo botão do lote. Isso evita que um atalho desfaça trabalho do agente sem o usuário ver.
- KPI "aceite das edições do agente" = lotes `accepted` ÷ lotes decididos (tabela `wf_batches`).

### 9.6 Conflito com a edição do usuário

1. **Presença:** a interface envia `wf.presence` com os nós em edição (inspetor aberto, arrasto, texto em edição), renovado a cada 5 s, expira em 10 s. Operação do agente num nó em edição → `node_busy_user`.
2. **Revisão base:** o agente manda `base_rev`. Se a revisão atual for maior, o núcleo rebaseia: aplica o lote se nenhuma operação tocar um nó, campo ou aresta que o usuário alterou depois de `base_rev`; se tocar, recusa o lote inteiro com `stale_conflict`, listando os elementos e o estado atual. O agente relê (`canvas_inspect` com `since_rev`) e refaz.
3. **Usuário sempre vence:** lotes do usuário nunca são recusados por causa do agente. Se o usuário altera um elemento de um lote pendente, aquele lote vira `partly_superseded` no destaque e o agente recebe, no próximo turno, uma mensagem de sistema: "o usuário alterou `n_...` depois do seu lote 42".
4. **Execução em andamento:** um workflow rodando usa um snapshot da revisão; edições continuam permitidas e valem para a próxima execução.

### 9.7 Ferramentas do agente para o canvas

| Ferramenta | Faz | Observação |
|---|---|---|
| `canvas_inspect` | `{workflow_id, detail: 'outline' | 'full', nodes?, since_rev?}` → documento compacto (sem posições por padrão), `rev`, lotes pendentes | Formato compacto para economizar tokens: uma linha por nó e `a.out → b.in` por aresta |
| `canvas_catalog` | tipos de nó, portas e esquemas de configuração, filtrável por categoria | carregado sob demanda |
| `canvas_apply` | o lote da 9.3 | o agente só recebe esta ferramenta se tiver permissão de escrita no workflow |
| `canvas_check` | validação semântica | |
| `canvas_request_run` | pede para rodar | **sempre** abre uma aprovação para o usuário (PRJ-04); o agente nunca roda o fluxo sozinho (WF-02). O botão "Rodar" do usuário não passa por aqui. |
| `canvas_runs` | lê execuções, entradas e saídas por nó, erros | base do "explicar e corrigir este erro" (WF-03) |

Toda ferramenta de canvas grava auditoria (`wf.batch` com ator e `intent`, RNF-SEG-05).

---

## 10. Execução: tarefas, equipes, workflows e rotinas

### 10.1 Tarefa e turno
- Toda entrada (chat, `project.request`, Telegram, rotina, webhook, delegação, nó de agente) vira uma **tarefa** persistida antes de rodar.
- Um *worker* por tarefa ativa: monta o contexto (instruções `AGENTS.md`, memórias `core` dentro do orçamento, referências do projeto BIB-06 com a origem de cada seção, mensagens recentes), chama o runtime (nativo ou CLI) e transforma cada `AgentEvent` em passos (`task_steps`), eventos de stream e `usage_events`.
- **Memória** (EST-03): memórias `core` entram sempre, até um orçamento em tokens configurável por agente (padrão 1.500 tokens; a tela mostra o uso); `recall` entra por busca FTS5 + vetorial. Depois da primeira entrega na sessão, só as mudanças são reenviadas, para preservar o cache de prompt do provedor (ideia da `00` §4).
- **Compactação** (só no runtime nativo; os CLIs compactam sozinhos): ao passar de 75% da janela, resume com o modelo utilitário; no máximo 2 compactações seguidas sem reduzir pelo menos 20% do contexto; depois disso, encerra o turno com erro explicativo.

### 10.2 Equipe multiagente (HUB-06)
- O coordenador recebe as ferramentas `team_delegate({member, instructions, expected_output})`, `team_wait({task_ids, timeout})` e `team_report`.
- `team_delegate` cria uma tarefa filha (`parent_id`, `depth + 1`, mesmo `root_id` e mesmo `principal`) e devolve o ID. As filhas rodam em paralelo, sujeitas aos semáforos de assinatura.
- Quando uma filha termina, o resultado chega ao coordenador como mensagem de sistema com a origem (`agent:<id>`, modelo, tokens, custo), e o coordenador é acordado se estiver esperando.
- **Freios contra laço:** profundidade máxima 3; no máximo 20 delegações por tarefa raiz; um agente não delega para um ancestral na mesma cadeia; orçamento opcional da raiz somando todas as filhas; teto de 30 min sem progresso por filha. Todos configuráveis por equipe (`teams.limits`).
- **Falha de provedor:** a filha vai para `failed` com `provider_unavailable`; o coordenador e a tela oferecem `task.retry` igual ou com `switch_model`.

### 10.3 Execução de workflow (WF-03)
- Uma execução fixa a revisão (snapshot) e cria `wf_run_nodes` à medida que os nós ficam prontos (todas as entradas resolvidas). Até 4 nós em paralelo por execução (configurável).
- Cada nó grava entrada, saída (blob acima de 64 KiB), duração, tokens e custo, e emite `wf.run.node`.
- "Rodar a partir deste nó" reaproveita as saídas da última execução nos predecessores.
- Nó "agente" cria uma tarefa (com o principal da execução) e espera; nó de ação destrutiva passa pelas mesmas aprovações.
- Erro de nó: a execução falha (ou segue pelo ramo de erro, se o nó tiver um) e grava a causa; `canvas_runs` dá ao agente o que ele precisa para explicar e corrigir.

### 10.4 Durabilidade (RNF 7.3)
- Tarefas e execuções avançam por transações curtas; cada passo concluído é gravado antes do próximo começar.
- Na abertura, tudo em `running` com lease vencido vira `interrupted`:
  - tarefa de agente: retoma o turno a partir da última mensagem gravada (CLI: retoma a sessão pelo id, se o CLI suportar; senão, recomeça o turno com o histórico) **somente** se o último passo não foi uma ferramenta com efeito colateral pela metade; nesse caso, pede decisão ao usuário;
  - execução de workflow: nós concluídos ficam; nós em andamento sem efeito colateral reiniciam; nós com efeito colateral (HTTP não idempotente, escrita de arquivo, agente) pedem decisão.
- Rotinas perdidas enquanto a instância estava desligada seguem `missed` (`run_once` ou `skip`).

### 10.5 Rotinas (ROT)
- **Cron** (ROT-01): `croner` com o fuso do usuário; `next_run_at` recalculado a cada disparo e a cada mudança de fuso.
- **Arquivo** (ROT-02): `notify` só em pastas que o agente-alvo pode ler; filtro glob; debounce padrão 2 s; eventos agregados no payload.
- **Webhook** (ROT-03): desktop em `127.0.0.1` (porta configurável); servidor em `/api/v1/hooks/{id}`. Token por rotina guardado como segredo; HMAC opcional no desktop e obrigatório na VPS. O desktop recusa cabeçalho `Host` que não seja `127.0.0.1`/`localhost` (contra DNS rebinding) e requisições com `Origin` de navegador.
- **Controle** (ROT-05): 3 falhas seguidas → `auto_paused` + aviso. `overlap = skip` por padrão.
- **24/7** (ROT-04): no modo servidor, uma rotina só aceita agentes da própria instância; ao escolher um agente de assinatura Claude/Codex, a tela mostra o aviso e oferece API key (8.5).

### 10.6 Biblioteca (BIB)
- **Indexação:** ao mudar um arquivo, o núcleo recalcula o hash, as seções (por cabeçalhos Markdown) e as facetas de um `DESIGN.md` (classificação por palavras-chave do cabeçalho: cores, tipografia, espaçamento, movimento, componentes; o usuário pode corrigir) e os pedaços (por seção, até ~800 tokens) para FTS5 e vetores.
- **Busca de texto** (S-05): antes da busca, uma sondagem (`MATCH ? LIMIT 1 OFFSET <10% da contagem de pedaços>`, contagem em cache) diz se a consulta é ampla. Ampla: `ORDER BY rowid DESC LIMIT 20` (mais novos primeiro; decidido pelo Jean em 2026-12-16, Q11) e a interface sugere refinar; senão, `ORDER BY rank LIMIT 20`. Prefixo só com ≥ 3 letras antes de `*`.
- **Indexação em segundo plano:** 50 mil pedaços levam 11–17 s de texto + FTS e ~7 s de vetores; vai pelo escritor único em lotes, para não segurar a fila de escrita.
- **Embeddings** (BIB-03): modelo local (Ollama) ou de provedor escolhido; custo registrado em `usage_events`. Trocar de modelo recria `library_vec` em segundo plano.
- **Combinação** (BIB-06): `project_refs` liga seções, não arquivos. No contexto do agente, cada seção entra com o cabeçalho de origem (`[ref: library/ds/site-a/DESIGN.md#Movimento]`), e o agente é instruído a citar a origem. Se o hash atual diferir de `pinned_hash`, o evento `project.ref_stale` aparece no projeto, com diff e as opções atualizar ou manter.
- **Gerar o `DESIGN.md` do projeto:** é uma tarefa comum do agente; o resultado é um arquivo novo na pasta do projeto. A biblioteca é só leitura nessa tarefa.

### 10.7 Telegram (SRV-03)
- **Entrada:** `getUpdates` → remetente fora de `channel_allow` → resposta de recusa, auditoria `channel.rejected` (sem o conteúdo) e nada mais.
- **Detector de segredo** antes de qualquer gravação: padrões de chaves conhecidas + entropia alta em palavras longas. Se disparar, o app responde "não mande senhas ou chaves por aqui", apaga a mensagem do chat (`deleteMessage`) e não grava o texto.
- `principal` = `owner` ou `guest:<id>` conforme `channel_allow`; o portão da 8.5 decide se agentes de assinatura podem rodar.
- **Saída:** fila por conversa com no máximo 1 mensagem por segundo (e 20 por minuto em grupos), com agrupamento de textos longos.
- **Arquivos:** até 20 MB pela API comum; acima disso, aviso e, no modo servidor, uso do servidor local da Bot API se configurado. Destino: pasta do projeto ligado, com nome saneado e checagem de permissão.
- **Aprovações:** teclado inline com `callback_data` = `ID da aprovação + HMAC curto`, válido só para remetentes `owner`; expira junto com a aprovação.
- **Política do bot:** o app gera um texto curto (modelo próprio) para o usuário ligar ao bot no BotFather. A tela de configuração avisa que o canal não tem criptografia de ponta a ponta. As mensagens não entram em nenhum export de treino.

---

## 11. Segurança

### 11.1 Modelo de ameaças (resumo)

Ativos: arquivos do usuário; segredos (API keys, token do bot, chave mestra); logins dos CLIs (que o app não toca, mas os processos filhos usam); a VPS (que roda comandos); as contas do usuário nos provedores (risco de suspensão por termos); workflows e biblioteca.

| # | Ameaça | Vetor | Controles |
|---|---|---|---|
| T1 | Injeção de prompt leva o agente a sair das permissões | arquivo, página, saída de MCP, mensagem de canal, saída de outro agente | Checagem no núcleo (o modelo não concede nada); envelope de origem nas saídas; nenhuma ferramenta altera permissões ou aprovações; "contaminação por turno": depois que o turno leu conteúdo externo (web, MCP remoto, canal), ações de risco (exec, rede de escrita, apagar, escrever fora da pasta do agente) passam a exigir aprovação mesmo se o agente tiver aprovação automática; auditoria |
| T2 | Webview comprometida (XSS, dependência npm maliciosa) | conteúdo renderizado, Markdown, SVG | CSP estrita sem `unsafe-eval` nem origem remota; Markdown saneado; capabilities por comando; o núcleo revalida tudo e exige confirmação nativa (★) para ações sensíveis; nenhum segredo chega à webview |
| T3 | Processo do CLI acessa arquivos fora do permitido | o próprio CLI, ou instrução injetada nele | Landlock (Linux); Job Object + modos do CLI (Windows, parcial, exibido como tal); contêiner na VPS |
| T4 | Vazamento de segredo | log, erro, export, telemetria, Telegram, saída de ferramenta | Envelope com chave fora do banco; redator global; export sem a tabela `secrets`; detector no Telegram |
| T5 | Ataque à VPS pela internet | força bruta, sessão roubada, CSRF, WebSocket de outra origem | HTTPS obrigatório; Argon2id + TOTP; limite de tentativas; cookie `__Host-` SameSite=Strict; checagem de `Origin`; nenhuma rota pública além de login, setup com token e webhooks assinados; guia de hardening |
| T6 | Terceiro usa o bot | Telegram | Lista por ID numérico; recusa auditada; convidado nunca aciona assinatura |
| T7 | Outro processo local chama portas em loopback | webhook local, ponte MCP | Token por rotina e por sessão, comparação em tempo constante; checagem de `Host` e `Origin` (DNS rebinding); a ponte só aceita o token da sessão ativa e expira com ela |
| T8 | Cadeia de suprimentos | crates, npm, atualização do app, CLI adulterado, catálogo | `cargo-deny`, auditoria npm, lockfiles; atualizações e catálogo assinados com Ed25519; integridade do CLI (8.3); imagem Docker assinada |
| T9 | Workflow ou template importado malicioso | arquivo `.oflow.json` de terceiros | Importação valida o esquema; segredos não vêm no arquivo; nós com efeito exigem as mesmas permissões; o import abre em modo "revisar antes de ativar" (gatilhos desligados) |
| T10 | Violação de termos do provedor por uso automatizado | rotinas, canal, delegação | Portão da 8.5 com o catálogo de termos; avisos; regras impostas no núcleo (8.3) |
| T11 | Laço de agentes queimando dinheiro | delegação circular, retentativa | Freios da 10.2; orçamentos; `waiting_quota` |

### 11.2 Como cada RNF de segurança é atendido

| RNF | Atendimento |
|---|---|
| RNF-SEG-01 segredos | ADR-08 (envelope, chave no cofre do SO ou em arquivo fora do banco), redator, export sem segredos, detector no Telegram |
| RNF-SEG-02 checagem no Rust | `oly-policy` é o único caminho para arquivo, comando, rede, MCP e canvas; caminhos resolvidos para a forma canônica (links simbólicos, `..`, maiúsculas no Windows, junções, nomes de dispositivo e fluxos alternativos recusados) e operações feitas por `cap-std` relativas a um diretório aberto (sem TOCTOU); capabilities do Tauri por comando; validação de argumentos por tipo |
| RNF-SEG-03 CSP | `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: asset:; connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; frame-ancestors 'none'` (no servidor, `connect-src 'self'`). `wasm-unsafe-eval` é necessário para o `oly-wf-model` em WASM. Nenhum script remoto |
| RNF-SEG-04 injeção | T1 |
| RNF-SEG-05 auditoria | `audit_log` encadeado por hash; arquivo escrito, comando, chamada de rede, nó do canvas, aprovação, recusa de política |
| RNF-SEG-06 atualizações | ADR-14 |
| RNF-SEG-07 servidor | 7.4, T5, T6 |
| Guardrail "zero acesso fora das pastas" (PRD 4.3) | Garantido para ferramentas do app em todas as plataformas e para CLIs no Linux com nível `Full` (kernel ≥ 7.1 e CLI sem lacuna conhecida, ADR-07); **não garantido para CLIs em `Partial`** (kernel < 7.1; Codex, OpenCode e `agy` hoje) **nem no Windows no MVP** (divergência D2) |

### 11.3 Permissões (EST-04) em detalhe
- Agente novo: leitura e escrita só na própria pasta; nada de comando; nada de rede; biblioteca só leitura nas pastas que o usuário marcar.
- Projeto ligado: as permissões do projeto entram como `origin = project` e saem quando o agente deixa o projeto.
- Ações destrutivas com aprovação configurável por agente: apagar, sobrescrever fora da pasta do agente, comando com rede, comando fora da lista, `canvas_request_run`.
- Ampliar permissões só pela interface, com confirmação nativa. Nenhuma ferramenta de agente muda `grants`.

---

## 12. Desempenho

### 12.1 Máquina de referência
- **Desktop:** CPU x64 de 4 núcleos / 8 threads de 2019–2020 (classe Intel Core i5-10210U ou AMD Ryzen 5 3500U), 8 GB de RAM, SSD SATA, GPU integrada, tela 1920 × 1080 a 100%.
  - Windows 11 23H2+ com WebView2 evergreen.
  - Ubuntu 24.04 LTS (GNOME, Wayland) com WebKitGTK da distribuição; e uma segunda medição com GPU NVIDIA e `WEBKIT_DISABLE_DMABUF_RENDERER=1`, se a primeira mostrar o problema conhecido.
- **VPS:** 2 vCPU, 4 GB de RAM, SSD, Debian 12 ou Ubuntu 24.04, Docker 25+.

### 12.2 Metas (confirmadas ou ajustadas)

| Meta | PRD | SRS | Como medir |
|---|---|---|---|
| Abertura a frio até a tela inicial utilizável | ≤ 2 s | **Confirmada:** ≤ 2 s (p95); primeira pintura ≤ 1 s | marcação no núcleo e `performance.now()` na interface, 10 aberturas após reboot |
| Memória ociosa | ≤ 250 MB | **Ajustada (métrica trocada para PSS em 2026-12-16, após o S-02; teto de 250 para 300 MB em 2026-12-22, decisão do Jean no fim do M2):** ≤ 300 MB somando núcleo e processos da webview, na tela inicial, canvas fechado, 10 min parado; **cada marco no máximo 10 MB acima do anterior**; núcleo sozinho ≤ 80 MB; com um canvas de 300 nós aberto, ≤ 450 MB. **Processos de CLI e servidores MCP ficam fora** e aparecem à parte na tela (cada CLI pode ocupar centenas de MB, `00` §3) | **PSS somado** da árvore de processos do app (núcleo, `WebKitWebProcess`, `WebKitNetworkProcess` ou processos do WebView2) para as metas de 300 MB e 450 MB; **USS** do processo do app para o núcleo ≤ 80 MB. Medir sem outro app WebKitGTK aberto, que baixaria o PSS. O RSS somado sai no relatório só como teto: ele conta a mesma biblioteca compartilhada em cada processo e nenhuma casca WebKitGTK passaria por ele (spike S-02). Script: `scripts/measure-rss.sh`. O limite por marco compara os binários dos dois marcos **na mesma sessão, alternados, pelo menos 2 vezes cada**: o mesmo binário variou cerca de 10 MB entre dias, então um número de outro dia não serve de comparação ([S-02](spikes/S-02-casca.md)) |
| Instalador | ≤ 30 MB | **Confirmada para NSIS, `.deb` e `.rpm`** (casca do S-02: NSIS 1,94 MiB, deb/rpm 3,1 MiB). **AppImage não cabe:** ele embute GTK e WebKitGTK; medido em 78 MiB (gerado no Ubuntu 22.04) e 108 MiB (Fedora 45) | tamanho dos artefatos do CI |
| Canvas 300 nós / 400 arestas | 60 fps | **Confirmada como meta:** p50 ≥ 58 fps e p95 do tempo de quadro ≤ 20 ms ao arrastar a tela, dar zoom e arrastar 1 nó; **piso para lançar no Linux:** p50 ≥ 45 fps, decidido no spike S-01 | traço de quadros por `requestAnimationFrame` num roteiro automatizado de 30 s |
| Atraso do streaming na tela | ≤ 100 ms | **Confirmada:** p95 ≤ 100 ms entre o byte recebido pelo núcleo e a pintura (lote de 16–33 ms) | carimbo de tempo no evento e na pintura |
| Comando IPC simples | — | p95 ≤ 5 ms local; na VPS, RTT + 10 ms | testes de contrato |
| Lote do canvas (50 ops, grafo de 300 nós) | — | ≤ 50 ms no núcleo; animação de 250 ms | benchmark do `oly-wf-model` |
| Despacho de tarefa (fila → início) | — | ≤ 200 ms sem espera de vaga | timestamps da tarefa |
| Busca na biblioteca | — | texto ≤ 50 ms com 10 mil documentos (~50 mil pedaços); semântica top-10 ≤ 200 ms com 50 mil pedaços de 768 dimensões. S-05: texto atendido com o recuo do ADR-04 (≤ 17 ms p95); vetor atendido localmente, **pendente na máquina de referência antes do M3** | `s05_bench` (corpus sintético) |
| Núcleo na VPS ocioso | — | ≤ 150 MB RSS, sem CLIs | `docker stats` |

---

## 13. Distribuição e conformidade

| Requisito | Como |
|---|---|
| RNF-OSS-01 licença | Apache-2.0 no repositório e em cada crate/pacote; `cargo-deny` com lista de licenças aceitas (MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unicode, MPL-2.0 só para dependência não modificada, OFL-1.1 para fontes) |
| RNF-OSS-02 sala limpa | Seção 14; template de PR com a declaração do parecer; DCO verificado no CI; `reference/` fora do projeto (já removida em 2026-12-03) |
| RNF-OSS-03 build verificável | Releases só pelo GitHub Actions, a partir de tag assinada; `Cargo.lock` e lockfile npm versionados; nomes e versões iguais em todos os artefatos (`tauri.conf.json` lê a versão do workspace) |
| RNF-OSS-04 MFA e papéis | Configuração do GitHub (fora do código); papéis documentados em `CODE_SIGNING_POLICY.md` |
| RNF-OSS-05 política de assinatura | Página gerada a partir do mesmo arquivo, com a frase de atribuição da SignPath |
| RNF-OSS-06 dados e sistema | Telemetria desligada e sem destino no MVP (Q1); busca do catálogo declarada e desligável; nada de mudar configuração do sistema; desinstalador do NSIS e dos pacotes; a desinstalação oferece apagar os dados |
| RNF-OSS-07 primeira release sem assinatura | Pipeline com etapa de assinatura desligada até a aprovação da SignPath |
| RNF-OSS-08 auditoria de licenças | `cargo-deny check licenses bans advisories`; verificador npm (`license-checker-rseidelsohn` ou equivalente) com bloqueio de PolyForm, BUSL, SSPL, Commons Clause e "sem licença" |
| RNF-OSS-09 sem CLIs | Nenhum CLI no instalador nem na imagem Docker; o app só detecta e mostra o link oficial. Na VPS, o guia ensina o usuário a montar a própria imagem derivada (`FROM ghcr.io/.../optimuslyss`) com os CLIs que ele escolher; o projeto não publica essa imagem |
| RNF-OSS-10 ativos | Lucide (ISC); fontes OFL-1.1 (ex.: Inter); ícone do app próprio; nenhum logo de provedor no pacote no MVP (só nomes em texto) |
| RNF-OSS-11 WebView2 | `webviewInstallMode = downloadBootstrapper`; confirmar com a SignPath |
| RNF-OSS-12 imagem Docker | cosign *keyless* pelo OIDC do GitHub Actions, SBOM (Syft) anexado, checksums publicados |
| Política de privacidade | Exibida no instalador NSIS e na primeira abertura; descreve provedores escolhidos pelo usuário, Telegram, catálogo do GitHub e cotação de moeda |

---

## 14. Rastreabilidade das ideias da `00` (sala limpa)

Toda ideia abaixo foi reimplementada a partir da descrição em prosa da `00`, com nomes, parâmetros e formatos próprios. Nada foi lido do código do OpenBot.

| Ideia aproveitada | Seção da `00` | Onde está neste SRS | O que fizemos diferente |
|---|---|---|---|
| Descritor de capacidades + driver por provedor | §3, §6.1 | 8.1, 8.2 | Separação por tipo entre `ModelProvider` e `AgentRuntime` (exigência de termos) |
| Login delegado ao CLI oficial | §2, §6.1 | 8.2, 8.3 | Claude sem login disparado pelo app; sem HOME isolado por conta (uma conta por CLI) |
| Cofre do SO + redação global de segredos | §2, §6.1 | ADR-08 | Envelope com chave mestra; mesmo caminho no servidor |
| Proxy que esconde token OAuth do MCP | §2, §5, §6.1 | pós-MVP (HUB-04) | Exigir PKCE |
| Memórias essenciais + pesquisáveis, envio só da diferença | §4, §6.1 | 10.1 | Orçamento em tokens; busca híbrida FTS5 + vetor; parâmetros próprios |
| Compactação com freios | §4, §6.1 | 10.1 | Limiar e freios próprios (75%, 2 tentativas, ganho mínimo 20%) |
| Catálogo enxuto + busca de ferramentas | §5, §6.1 | 7.6 | |
| Edição do canvas por lote de operações, layout pelo hospedeiro, animação | §5, §6.1 | seção 9 | Usuário e agente no mesmo caminho; posse por campo no desfazer; presença; rebase por revisão; modelo em WASM compartilhado |
| Ponte MCP em loopback com token aleatório | §5, §6.1 | ADR-09, T7 | Token por sessão de agente, com principal |
| Rotinas com HMAC e retomada | §5, §6.1 | 10.5 | Carimbo de tempo contra repetição |
| Tabela de preços datada; leitura de cota com cautela | §5, §6.1 | 8.6 | Preços e termos no mesmo catálogo assinado |
| Versões de CLI fixadas por hash + lista de bloqueio remota | §3, §6.1 | 8.3, 8.4 | Não distribuímos CLIs; o hash serve para provar que o CLI do usuário não foi modificado |
| Evitar event log sem limite | §4, §6.2 | ADR-04 | Estado + retenção + snapshots |
| Tipos gerados em vez de decoders duplicados | §1, §6.2 | ADR-03 | |
| Cliente HTTP nativo em vez de agente intermediário | §3, §6.2 | ADR-09 | |
| Permissão restrita por padrão e checagem fora do prompt | §5, §6.2 | 11.3 | |
| Sandbox no Linux e no Windows | §6.2, §7.3 | ADR-07 | |
| Não ler cofre/credenciais de outros CLIs; sem pool de contas | §2, §6.3 | 8.3 | Imposto no núcleo, não só evitado |

---

## 15. Spikes técnicos (decidem antes de construir em cima)

Os seis spikes do M0 foram concluídos em 2026-12-16; o resultado de cada um está no ADR citado e no relatório.

| ID | Pergunta | Critério de saída | Esforço | Resultado (M0) |
|---|---|---|---|---|
| S-01 | `@xyflow/react` com 300 nós e 400 arestas no WebKitGTK e no WebView2 atinge a meta? | metas da 12.2 nas duas plataformas; se o Linux ficar abaixo de 58 fps (entre 45 e 58 ou abaixo do piso), aplicar a escada do ADR-02 em ordem e medir a cada degrau | 3 dias | **Seguir com recuo.** Linux sem recuo abaixo do piso; com degraus 1–3, só o zoom fica abaixo da meta (≈ 56 fps, p95 ≈ 46 ms). Lançar no Linux condicionado a medir o zoom a 60 Hz com GPU integrada antes de fechar o M5. Windows medido por proxy (Blink). ADR-02, [relatório](spikes/S-01-canvas.md) |
| S-02 | Tamanho e memória reais de uma casca Tauri v2 com React + shadcn | NSIS/deb/rpm ≤ 30 MB; ociosa ≤ 250 MB; tamanho do AppImage medido | 1 dia | **Seguir.** NSIS 1,94 MiB, deb/rpm 3,1 MiB, AppImage 78–108 MiB. Memória: métrica trocada para PSS/USS (12.2); PSS 145–213 MiB, USS do app 47–54 MiB, provisório (máquina com swap cheia). Memória no Windows fica para o M8. [Relatório](spikes/S-02-casca.md) |
| S-03 | Landlock com cada CLI (Claude Code, Codex, OpenCode, `agy`) e no contêiner Docker | cada CLI roda e falha ao tocar fora das pastas; decisão sobre o sandbox interno de cada CLI | 2 dias | **Seguir, mudando o ADR-07.** Os quatro rodam; Claude, Codex e `agy` falham fora. `Full` exige ABI 9 (kernel ≥ 7.1) por causa da fuga por socket UNIX; Codex, OpenCode e `agy` ficam `Partial` por lacuna; sandboxes internos desligados. Funciona em Docker e Podman. [Relatório](spikes/S-03-landlock.md) |
| S-03b | AppContainer no Windows (pós-MVP) | CLIs rodam com escrita só nas pastas liberadas, sem ACL permanente fora da pasta do app | 3 dias | não feito (pós-MVP) |
| S-04 | Contratos de cada CLI: flags do `claude -p` stream-json, métodos do `codex app-server`, ACP do `opencode` e do `agy`; como verificar login sem ler credenciais; o que cada um informa de uso e cota | testes de contrato gravados por versão | 3 dias | **Seguir com os quatro.** Parsers em `oly-agents::cli`, 13 testes de contrato sobre fixtures por versão. Login sem ler credencial e sem gastar cota; cota pelo CLI no Claude, Codex e `agy`. OpenCode sem turno gravado. ADR-09, 8.2, [relatório](spikes/S-04-contratos-cli.md) |
| S-05 | `rusqlite` embutido com FTS5 + `sqlite-vec` em Windows e Linux, e no WASM do `oly-wf-model` | build cruzado ok; busca nas metas da 12.2 | 1 dia | **Seguir com recuo no FTS.** Build ok nos três alvos. Texto passa com `prefix='3 4'` + guarda; vetor passa localmente, medir na referência antes do M3. `rusqlite` ≥ 0.43. ADR-04, [relatório](spikes/S-05-sqlite.md) |
| S-06 | Geração de bindings TS (`specta`) para os dois transportes, com o macro de comando por nome | um comando de ponta a ponta no Tauri e no WebSocket, mesmo tipo | 1 dia | **Seguir como escrito.** `app.hello` de ponta a ponta nos dois transportes, mesmo tipo; IPC ≈ 0,4 ms pela webview. ADR-03, [relatório](spikes/S-06-bindings.md) |

---

## 16. Divergências do PRD (para o GPM decidir ou corrigir no PRD)

| # | Item do PRD | O que o SRS propõe | Por quê |
|---|---|---|---|
| D1 | HUB-01: "a chave fica só no cofre do SO, nunca em [...] banco" | Chave mestra no cofre; segredos cifrados no banco | Limite de 2.560 bytes do Credential Manager, mesmo código no desktop e no servidor; atende o RNF-SEG-01 ("nunca em texto claro"). Sugiro reescrever o HUB-01 como "nunca em texto claro". |
| D2 | Guardrail 4.3 "zero acesso de agente fora das pastas" e EST-04 | Garantido para ferramentas do app e para CLIs no Linux só com nível `Full` (kernel ≥ 7.1 e CLI sem lacuna: hoje só o Claude Code). **Ficam com "isolamento parcial":** CLIs no Windows no MVP; no Linux, kernel < 7.1 e os CLIs com lacuna conhecida (Codex: `~/.codex` gravável; OpenCode: sem filtro de rede; `agy`: terminal) | Windows: não há isolamento de arquivos sem AppContainer, que mexe em ACLs e quebra CLIs (S-03b); opções: aceitar o rótulo, ou só liberar CLIs no Windows depois do AppContainer (pergunta Q3). Linux: medido no S-03 (ADR-07). |
| D3 | 7.2 "instalador ≤ 30 MB" com AppImage na 7.5 | Vale para NSIS, `.deb` e `.rpm` (1,9–3,1 MiB medidos); AppImage medido em 78–108 MiB (S-02) | O AppImage embute GTK e WebKitGTK. |
| D4 | 7.2 "memória ociosa ≤ 250 MB" (hoje ≤ 300 MB, 12.2) | Definição precisa (12.2): sem processos de CLI e MCP | Cada CLI é um processo à parte e pesado. |
| D5 | CUS-02 "% da cota" para assinatura | Só quando o próprio CLI informar; o S-04 confirmou que Claude, Codex e `agy` informam (8.6). "Não disponível" fica só para OpenCode e CLIs com API key | O app não pode ler credenciais nem chamar APIs de uso com o token do CLI. |
| D6 | HUB-03 "detecta logado" | Verificação pelo próprio CLI, sem chamada de modelo e sem gastar cota (8.2, S-04) | Não ler arquivos de credenciais (parecer 2.6). Com isso a divergência praticamente some: só muda o "como". |
| D7 | SRV-03 / parecer 2.6.3 sobre webhooks | Rotinas disparadas por webhook nunca usam assinatura (só API key ou local) | Qualquer sistema externo pode chamar um webhook; tratei como "não dono" (Q2). |
| D8 | WF-02 "o agente não executa o fluxo sem pedido explícito" | Todo pedido de execução vindo do agente abre uma aprovação | Regra determinística no núcleo, sem depender de interpretar a mensagem. |
| D9 | Pedido do GPM: "VPS para conta, sincronização, telemetria de tokens" e "Cloudflare Pages/Workers" | Segui o PRD 0.3: a VPS é uma instância do mesmo núcleo, sem conta central; Workers não são usados; Pages é pós-MVP | O PRD 0.2/0.3 tirou o servidor central. A sincronização da biblioteca (BIB-05) e o envio de uso para a VPS ficam no pós-MVP, desenhados no `03`. |
| D10 | Interface na Cloudflare Pages (pós-MVP) | Só funciona com sessão por cookie se a UI ficar num subdomínio do **mesmo domínio registrável** da VPS (ex.: `app.exemplo.com` e `vps.exemplo.com`) | Navegadores bloqueiam cada vez mais cookies entre sites diferentes. Fora disso, seria preciso token em memória, mais frágil. |
| D11 | ROT-03 "webhook local" | No desktop, só em `127.0.0.1`; serviços externos não alcançam sem túnel do usuário | É o significado de "local"; vale deixar claro na tela. |

---

## 17. Perguntas para o Jean (Q8–Q11 respondidas em 2026-12-16)

| # | Pergunta | Recomendação |
|---|---|---|
| Q1 | Telemetria opt-in (PRD 7.4) precisa de um destino, e não há servidor do projeto. Os KPIs da 4.2 dependem dela. | MVP sem telemetria; KPIs por pesquisa voluntária e pelos números locais que o usuário escolher compartilhar. Se quiser telemetria, decidir quem hospeda (seria um servidor do projeto, contra o princípio "sem nuvem nossa"). |
| Q2 | Rotina disparada por webhook pode usar assinatura de CLI se o próprio dono for o único que chama a URL? | Não no MVP (D7). Pode virar uma opção "só eu chamo esta URL" com aviso, depois de nova leitura de políticas. |
| Q3 | CLIs no Windows com "isolamento parcial" no MVP, ou só depois do AppContainer? | Liberar com o rótulo e uma confirmação extra; AppContainer no pós-MVP. |
| Q4 | Aceita a divergência D1 (segredos cifrados no banco, chave no cofre)? | Sim. |
| Q5 | CLI cuja integridade não dá para verificar (o fornecedor não publica hashes para aquela versão): no modo servidor, bloquear ou permitir com aceite? | Permitir com aceite e aviso, bloquear só quando o hash diverge de um manifesto oficial. |
| Q6 | Distribuições mínimas no Linux | Ubuntu 22.04+, Debian 12+, Fedora 40+ (WebKitGTK ≥ 2.42); Windows 10 22H2+. |
| Q7 | O catálogo assinado e as atualizações vêm das releases do GitHub do projeto. Isso conta como "servidor do projeto"? | Não: são arquivos estáticos públicos, desligáveis e declarados na política. |
| Q8 | Rodar o Claude Code isolado das configurações do usuário (`--setting-sources project,local` + `env` próprio via `--settings`), sem os hooks, plugins e permissões dele nas execuções do app? (ADR-09, proposta a) | **Aceita pelo Jean em 2026-12-16.** Sim: é o que fecha o destino da API trocado pelo bloco `env` do usuário (regra 2 da 8.3). |
| Q9 | `agy` com rótulo "isolamento parcial" no MVP, sem `/dev/pts` (shell dele desligado)? (ADR-09, proposta b) | **Aceita pelo Jean em 2026-12-16.** Sim; devpts privado (1–2 dias) só se o `agy` virar um CLI muito usado. |
| Q10 | Codex com `CODEX_HOME` próprio do app (login feito de novo pelo Codex dentro dele) em vez de exceção à regra 1(b) da 8.3 para checar o hash da configuração do usuário? (ADR-09, proposta c) | **Aceita pelo Jean em 2026-12-16.** Sim, se a medição mostrar que reescrever `config.toml` e `hooks.json` antes de cada execução fecha o plantio; custo: o usuário faz login no Codex duas vezes. |
| Q11 | Buscas amplas na biblioteca (≥ 10% dos pedaços) ordenadas pelos pedaços mais novos em vez de por relevância? (ADR-04, 10.6; decidir até o M4) | **Aceita pelo Jean em 2026-12-16.** Sim, com a interface sugerindo refinar a busca. |
