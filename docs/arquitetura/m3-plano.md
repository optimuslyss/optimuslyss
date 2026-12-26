# Plano técnico do M3: CLIs, equipes e estúdio de projetos

| Campo | Valor |
|---|---|
| Status | Proposto |
| Data | 2026-12-26 |
| Dono | Atlas (sessão única, sem subagentes; um revisor de segurança independente no fim) |
| Base | `04-ROADMAP-MVP.md` (M3), `01-PRD.md` (HUB-03, HUB-06, PRJ-01 a PRJ-04), `02-SRS.md` (ADR-07, ADR-09, §5, §7.2, §7.3, §8.1 a §8.6, §10.1, §10.2), `docs/spikes/S-03-landlock.md`, `docs/spikes/S-04-contratos-cli.md`, `docs/arquitetura/m2-plano.md` (§4, §5, §6.5), `docs/seguranca/ameacas-m2.md` (A-18) |

O M3 roda em sessão única, então as fatias entram uma por vez, cada uma no seu PR. O PR de contratos separado do M1 e do M2 existia para várias fatias andarem em paralelo sem editar o arquivo uma da outra. Aqui ele só atrasaria. Por isso cada fatia traz o próprio contrato (comandos, eventos, tipos e `bindings.ts`), e a primeira traz o esquema inteiro (`0004_m3`) e a seção nova do catálogo. Os contratos seguem este documento (§2, §3, §10 e §11); uma mudança neles atualiza o plano no mesmo PR.

Decisões do Jean que este plano aplica (SRS Q8 a Q11, 2026-12-16):

- **Q8:** o Claude roda isolado das configurações do usuário: `--setting-sources project,local` e `--settings` com um bloco `env` que zera as variáveis de destino.
- **Q9:** o `agy` roda sem `/dev/pts`, com o shell do `agy` desligado e o selo "isolamento parcial".
- **Q10:** o Codex roda com um `CODEX_HOME` próprio do app, condicionado à medição no M3. A medição é a fatia (d).
- **Q11:** buscas amplas pelos mais novos.

## 1. Fatias e dependências

```mermaid
flowchart LR
  A["(a) detecção, termos,<br/>integridade + 0004_m3"]
  A --> P["(p) ponte MCP<br/>em loopback"]
  A --> B["(b) runtime do<br/>Claude Code"]
  P --> B
  B --> G["(g) portão de políticas<br/>e semáforo"]
  G --> D["(d) Codex app-server"]
  G --> E["(e) ACP: OpenCode e agy"]
  A --> J["(j) projetos"]
  G --> T["(t) equipes"]
  J --> T
  A --> U["(u) interface"]
  J --> U
  T --> U
  D --> F["integração, revisão,<br/>medição e demo"]
  E --> F
  U --> F
```

| Fatia | Branch | Onde | Estimativa | Saída |
|---|---|---|---|---|
| (a) detecção | `feat/cli-detect-m3` | `oly-store` (`0004_m3`), `oly-catalog` (`clis`), `oly-agents::cli::detect`, `oly-core::clis` | 1,5 sem. | esquema do M3; `provider.detect_clis`, `cli_connect`, `cli_verify`, `terms`; `cli_runtimes` |
| (p) ponte MCP | `feat/mcp-bridge-m3` | `oly-agents::bridge` (servidor `rmcp` sobre `hyper`) | 1 sem. | ferramentas do app e o pedido de permissão para os CLIs (A-18) |
| (b) Claude Code | `feat/cli-claude-m3` | `oly-agents::cli::run`, `oly-core::chat` (ramo CLI) | 1,5 sem. | conversa com o Claude por assinatura, sessão retomável, uso e cota |
| (g) portão | `feat/policy-gate-m3` | `oly-core::gate`, `oly-policy` | 0,5 sem. | §8.5 na ordem; semáforo por assinatura; `waiting_slot` |
| (d) Codex | `feat/cli-codex-m3` | `oly-agents::cli::codex_rt`, login | 1,5 sem. | `codex app-server` com `CODEX_HOME` do app e login pelo app-server |
| (e) ACP | `feat/cli-acp-m3` | `oly-agents::cli::acp_rt` | 1 sem. | `opencode acp` e `agy acp` |
| (j) projetos | `feat/projects-m3` | `oly-store::repo::projects`, `oly-core::projects` | 1 sem. | PRJ-01, PRJ-02 (linha do tempo), PRJ-04 (caixa por projeto) |
| (t) equipes | `feat/teams-m3` | `oly-core::teams`, ferramentas `team_*` | 1,5 sem. | HUB-06, PRJ-03; árvore de tarefas e freios |
| (u) interface | `feat/web-m3` | `web/` | 2 sem. (em pedaços, junto de cada fatia) | hub com CLIs e termos, tela de projetos, equipe, linha do tempo, caixa de aprovações |
| integração | — | — | 0,5 sem. | revisão de segurança, memória ociosa, demo |

Total ≈ 11 semanas, como no roadmap. A interface entra em pedaços no PR de cada fatia, ou logo depois dele, e não como um bloco único no fim.

## 2. Esquema: migration `0004_m3`

Já existem desde o M1: `projects`, `tasks` (com `root_id`, `parent_id`, `depth`, `principal`, `trigger` e todos os estados do §5) e `threads.cli_session_ref`. Entram:

```sql
CREATE TABLE cli_runtimes (
  provider_id TEXT PRIMARY KEY REFERENCES providers(id) ON DELETE CASCADE,
  exe_path TEXT NOT NULL, version TEXT, sha256 TEXT,
  integrity TEXT NOT NULL CHECK(integrity IN ('verified','unverifiable','mismatch','blocked_version')),
  auth_state TEXT NOT NULL CHECK(auth_state IN ('unknown','logged_in','logged_out')),
  terms_read_at TEXT,                 -- terms version the owner saw when connecting (HUB-03)
  checked_at TEXT NOT NULL
);
CREATE TABLE agent_projects (agent_id TEXT REFERENCES agents(id) ON DELETE CASCADE, project_id TEXT REFERENCES projects(id) ON DELETE CASCADE, PRIMARY KEY(agent_id, project_id));
CREATE TABLE teams (
  id TEXT PRIMARY KEY, name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 60),
  project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
  coordinator_id TEXT NOT NULL REFERENCES agents(id),
  limits TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(limits)),
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE team_members (team_id TEXT REFERENCES teams(id) ON DELETE CASCADE, agent_id TEXT REFERENCES agents(id), role TEXT CHECK(role IS NULL OR length(role) <= 60), PRIMARY KEY(team_id, agent_id));
CREATE TABLE task_steps (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('model_turn','tool_call','delegation','approval','file_change','message')),
  agent_id TEXT, provider_id TEXT, model_id TEXT,
  summary TEXT NOT NULL CHECK(length(summary) <= 500),
  input_tokens INTEGER, output_tokens INTEGER, cost_musd INTEGER,
  status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT,
  UNIQUE(task_id, seq)
);
CREATE TABLE timeline (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  at TEXT NOT NULL, kind TEXT NOT NULL, agent_id TEXT, ref_id TEXT NOT NULL,
  summary TEXT NOT NULL CHECK(length(summary) <= 500)
);
CREATE INDEX timeline_by_project ON timeline(project_id, at DESC);
CREATE INDEX tasks_by_root ON tasks(root_id);
```

- `task_steps.payload_blob` do SRS fica de fora: o repositório de blobs só existe no M4. O detalhe de cada passo continua no transcript da conversa da tarefa (M2), e o passo guarda só o resumo.
- O `kind = 'cli'` e `billing = 'subscription'` já cabem nos `CHECK` de `providers`, e o índice `one_subscription_per_vendor` (regra 4 da §8.3: uma conta por CLI por instância) existe desde o M1.
- A migration de descida apaga as tabelas novas e o índice. Antes de migrar, há backup, como no M1.

## 3. Catálogo: seção `clis`

A seção `terms` ganha entradas `claude_code`, `codex`, `opencode` e `antigravity` com `auth = subscription`, lidas do parecer `05` (casos de uso do §8.4). Entram também:

```json
"clis": [{
  "vendor": "claude_code", "exe": "claude",
  "install_url": "https://code.claude.com/docs/en/setup",
  "min_version": "2.1.347", "blocked_versions": [],
  "releases": [],
  "env_denylist": ["ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX"],
  "env_allow": ["CLAUDE_CODE_OAUTH_TOKEN"],
  "deny_paths": []
}]
```

- `releases` traz os hashes oficiais por versão e plataforma, quando o fornecedor publica. Vazio significa `unverifiable`: roda no desktop com aviso (§8.3, regra 2).
- A lista embutida do `oly-policy` (`HOME_DENY`) já nega as pastas dos quatro CLIs (`~/.claude`, `~/.claude.json`, `~/.codex`, `~/.gemini`, `~/.config/opencode`, `~/.local/share/opencode`...). `deny_paths` (relativos à pasta pessoal) só acrescentam caminhos novos, nunca tiram um embutido.
- As lacunas de cada CLI ficam no código (`oly_agents::cli::detect::profile`), junto das pastas que ele usa: mudam com o código que o roda, não com o catálogo.
- `env_allow` é a única lista de variáveis do ambiente do app que passa ao filho daquele CLI, além do `BASE_ENV`. As variáveis passam por nome e com valor opaco (§8.3, regra 1c).

## 4. Detecção, termos e integridade (a)

- **`provider.detect_clis`** procura cada `exe` do catálogo no `PATH` e nos locais padrão (`~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin`, `/usr/local/bin`). Para cada um, faz o `canonicalize` e calcula o SHA-256 do executável resolvido. A versão vem de `--version`, rodado sob o sandbox (sem rede, sem escrita, 5 s). Não instala nada (RNF-OSS-09): o que falta aparece com o link `install_url`.
- **Integridade:** hash igual ao de `releases` → `verified`; versão em `blocked_versions` ou abaixo de `min_version` → `blocked_version`; hash diferente para a mesma versão e plataforma → `mismatch` (bloqueado, `cli_modified`); sem manifesto → `unverifiable`.
- **Ligar um CLI** (`provider.cli_connect {vendor, terms_read_at}`): a tela mostra o termo em uma frase, com link e data, e o aviso de risco da conta (HUB-03). Os termos vêm na própria resposta do `provider.detect_clis`; não há `provider.terms` à parte. O núcleo grava o provedor (`kind = cli`, `billing = subscription`) e a linha de `cli_runtimes`, com o `terms_read_at` da versão de termos que a tela mostrou. Uma versão de termos diferente na hora do pedido recusa com `terms_changed`.
- **Verificar login** (`provider.cli_verify`), sempre pelo próprio CLI, sob o sandbox e sem gastar cota:

  | CLI | Comando | O núcleo lê |
  |---|---|---|
  | Claude | `claude auth status --json` | só `loggedIn` |
  | Codex | `account/read` do `app-server`, com o `CODEX_HOME` do app | só `account != null` |
  | OpenCode | `opencode auth list` | se há alguma integração |
  | agy | `agy usage --json` | `status == "SUCCESS"` e a cota |

  O resto da resposta (e-mail, organização, plano) é descartado sem ir para log, auditoria ou evento (S-04, risco 3). O Codex fica `unknown` até a fatia (d), que traz o cliente do `app-server`.
- **Login de terceiros:** o `opencode auth list` mostra os provedores com credencial guardada. Uma credencial OAuth da Anthropic no OpenCode (plugin que reaproveita o login do claude.ai) bloqueia o provedor com `cli_third_party_login` (§8.3, regra 2). A tela diz como resolver (`opencode auth logout`).
- **Login pelo app** (`provider.cli_login_start`): só Codex (`account/login/start`, device code ou navegador) e `agy`. O Claude nunca: a tela mostra "rode `claude` num terminal e use `/login`" e o botão "já entrei, verificar". Qualquer outro vendor recebe `cli_login_not_allowed`.
- A detecção roda ao abrir o hub e por "detectar de novo", nunca em segundo plano.

## 5. Ponte MCP em loopback (p)

Regras da A-18 (fixadas no M2) e mais estas:

- **Uma ponte por processo do app**, servida por `hyper` direto em `127.0.0.1:<porta aleatória>` (sem `axum`), com o transporte HTTP *streamable* do `rmcp`.
- **Um token por sessão de CLI**: 32 bytes do `OsRng`, comparados em tempo constante. O token aponta para `(agent_id, task_id, principal, tainted)` e expira com a tarefa. Pedido sem token, com token vencido, com `Host` diferente do literal ou com `Origin` recebe 401, sem corpo.
- **O token chega ao CLI por variável de ambiente** (`OLY_BRIDGE_TOKEN`) que o próprio CLI expande na configuração MCP (`"headers": {"Authorization": "Bearer ${OLY_BRIDGE_TOKEN}"}`). Nunca vai na linha de comando, que outros processos do usuário leem em `/proc`.
- **As ferramentas expostas são as do `CoreToolHost` do agente**, pelo mesmo `call`: memória, MCP ligado ao agente e, para coordenadores, `team_*`. As `fs_*` e o `shell_run` ficam de fora para os CLIs, porque cada CLI tem as próprias ferramentas de arquivo e shell, já presas pelo Landlock do processo dele. Sem duplicar caminho de permissão.
- **Pedido de permissão:** a ferramenta `oly_permission` (Claude, por `--permission-prompts host --permission-prompt-tool mcp__oly__oly_permission`) leva o pedido do CLI para o fluxo de aprovação do M2 (§6). O mecanismo exato é conferido na gravação das fixtures da fatia (b), com a versão instalada; o protocolo de controle do Agent SDK não é usado com assinatura (HUB-03).
- **Limites:** corpo até 4 MiB, 60 s por chamada, 32 conexões simultâneas. Cada chamada é auditada como as do runtime nativo.

## 6. Runtime de CLI (b, d, e)

### 6.1 Forma comum

```rust
// oly-agents::cli::run
pub struct CliSpawn { pub exe: PathBuf, pub args: Vec<OsString>, pub env: Vec<(OsString, OsString)>, pub policy: SpawnPolicy }
pub async fn run_cli_turn(adapter: &dyn CliAdapter, session: &mut CliSession, input: &str, host: &dyn CliHost, token: &CancellationToken) -> CliOutcome;
```

- `CliAdapter` só implementa o turno inteiro (ADR-09). Não existe `ModelProvider` para CLI (§8.1, regra 5): o tipo não deixa um CLI virar função de inferência.
- O processo nasce só por `oly_sandbox::spawn` (§7), com `env_clear`, e o filho do CLI é o único que recebe as variáveis da lista dele.
- Cada linha do stdout passa pelo parser do S-04 (`cli::{claude, codex, acp}`) e vira `AgentEvent`. O `CliHost` do núcleo transforma o evento em `StreamBatch` (texto e raciocínio), `ToolStep` (chamada e resultado da ferramenta do CLI, só para mostrar), `usage_event`, cota e fim de turno, pelos mesmos caminhos do runtime nativo.
- **Sessão:** o id que o CLI devolve (`SessionStarted`) vai para `threads.cli_session_ref`. O turno seguinte retoma por ele: `--resume` no Claude, `thread/resume` no Codex, `session/load` no ACP. Se a retomada falhar (sessão apagada pelo CLI), a conversa recomeça no CLI, com aviso no transcript, sem reenviar o histórico.
- **Instruções e memória:** o `AGENTS.md` e as memórias `core` vão como prompt de sistema adicional (`--append-system-prompt` no Claude, `developerInstructions` no Codex, primeiro bloco do prompt no ACP), montados pelo mesmo `context::build` do M2. As memórias continuam envelopadas como não confiáveis. A compactação fica com o CLI (SRS §10.1).
- **Cancelar:** `CancellationToken` → fecha o stdin, espera 3 s e depois mata a árvore (Job Object ou grupo de processos).
- **Contaminação (D-8):** um CLI lê a web e arquivos por conta própria, e o núcleo não vê o conteúdo. Por isso o resultado de todo turno de CLI é tratado como contaminado (`tainted = true`) quando chega a outro agente: na consolidação da equipe e na memória gravada por ele pela ponte. Para o próprio CLI não muda nada: o núcleo não controla as ferramentas internas dele.

### 6.2 Por CLI

| CLI | Chamada | Permissões das ferramentas do CLI | Cota |
|---|---|---|---|
| Claude | `claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --setting-sources project,local --settings <json com env zerado> --strict-mcp-config --mcp-config <ponte> --permission-prompt-tool mcp__oly__oly_permission --append-system-prompt <instruções> [--resume <id>] [--model <id>]` | pedido do CLI → `oly_permission` → política do M2 | `rate_limit_event` |
| Codex | `codex app-server`, `CODEX_HOME=<estado>/cli/codex/<provider_id>`; `thread/start {cwd, sandbox, approvalPolicy, config: {mcp_servers.oly}}` | pedidos `item/*/requestApproval` → política do M2; aprovação automática só com Landlock `Full` (S-03) | `account/rateLimits/*` |
| OpenCode | `opencode acp`; `session/new {cwd, mcpServers: [ponte]}`; regras de permissão do app em `OPENCODE_CONFIG_CONTENT`, sem a configuração da pasta e com pasta de estado própria | `session/request_permission` → política do M2 | não informa |
| agy | `agy acp --disable-telemetry`, sem `/dev/pts` (Q9) | idem | `agy usage --json` |

- **Claude, o que a fatia (b) mostrou na máquina:**
  - o Claude libera sozinho os comandos que considera só de leitura (`echo`, `ls`...), sem pedir permissão. Por isso o `--settings` leva `permissions.ask: ["Bash"]` (todo comando pergunta, e a política do dono decide) e, com o agente sem permissão de comandos, `--disallowedTools Bash BashOutput KillShell`;
  - o `--settings` em linha faz o Claude usar `/tmp/claude-<uid>`, que é dele e das sessões do terminal. O app dá a cada tarefa uma pasta temporária própria (`<dados>/cli/tmp/<tarefa>`, em `CLAUDE_CODE_TMPDIR` e `TMPDIR`), apagada no fim do turno;
  - conferido de ponta a ponta com o Haiku: resposta, sessão retomada no turno seguinte, comando recusado sem permissão e comando aprovado pelo cartão (`oly_permission` → política → cartão `exec_network` → aprovado → o Claude roda).
- **Como o pedido do CLI vira ação da política:** ferramentas de leitura (`Read`, `Glob`, `Grep`, `LS`, `read` do ACP) → `read`, liberada se o caminho estiver nas pastas do agente; edição e escrita (`Edit`, `Write`, `MultiEdit`, `fileChange`, `edit`) → `write`, com as regras de confirmação do M2 para apagar e sobrescrever; shell (`Bash`, `commandExecution`, `execute`) → `exec`, só com `exec_enabled` e com as mesmas regras do `shell_run`; rede (`WebFetch`, `WebSearch`, `fetch`) → `network`; qualquer outra → pergunta. O Landlock continua sendo a barreira de verdade: a política decide o que pede confirmação, e o kernel decide o que o processo consegue tocar.
- **Codex, o que a fatia (d) fixou:**
  - `approvalPolicy: "untrusted"`: todo comando que o Codex não considera seguro pede aprovação pelo pedido `item/commandExecution/requestApproval`, que vira `shell_run` no modo "só decidir" (mesmo cartão). Pedidos de alteração de arquivo e de permissão mais ampla são recusados: com o sandbox do Codex desligado (`danger-full-access` sob o nosso Landlock, S-03), ele não precisa pedir;
  - o MCP da ponte vai na `config` da thread (`mcp_servers.oly`, `url` e `bearer_token_env_var`);
  - o login é só por device code (`account/login/start {type: "chatgptDeviceCode"}`). O app nunca usa o modo `chatgptAuthTokens`, em que ele guardaria os tokens do ChatGPT. O processo espera `account/login/completed` por até 15 minutos e depois verifica de novo;
  - o Codex precisa de um `TMPDIR` gravável para as migrations do SQLite dele;
  - testado contra um `app-server` falso que segue o protocolo gravado (`tests/codex_fake.rs`). O teste real depende do login do Jean pelo app.
- **Codex com `CODEX_HOME` do app (Q10):** o login do Codex fica dentro da pasta de estado do app, gravado pelo próprio Codex. O app nunca lê esse arquivo: a pasta `cli/` entra na lista de negação, no exportador e fora do backup (§8.3, regra 1). A medição da fatia (d) confere se `account/login/start` funciona nessa pasta. Se não funcionar, o Codex volta ao `~/.codex` do usuário com o selo `WritableConfigRoot`, e a decisão volta ao Jean.
- **ACP, o que a fatia (e) fixou:**
  - o ACP não expande variável de ambiente no cabeçalho do servidor MCP. O token da ponte vai no `session/new` pelo stdin, nunca na linha de comando;
  - o ACP não tem prompt de sistema: as instruções vão no começo do prompt, marcadas;
  - o pedido `session/request_permission` vira a ferramenta equivalente do app pelo `kind` (`execute` → `shell_run`, `edit` → `fs_write`, `read`, `search`, `delete`). `think` e `fetch` passam (o turno já é contaminado), e o que não for entendido é recusado. A resposta escolhe a opção `allow_once` ou `reject_once` do próprio CLI;
  - o cliente não oferece `fs` nem `terminal`. O modelo fica o padrão do CLI no M3;
  - testado contra um `opencode acp` falso (`tests/acp_fake.rs`). Turno real: o OpenCode desta máquina está bloqueado pelo login da Anthropic, e o do `agy` gasta a cota do Jean, então fica para a demo.
- **OpenCode:** sem turno gravado com provedor logado (S-04), o OpenCode entra rotulado como "não verificado" até alguém gravar o turno (critério do roadmap).

## 7. Isolamento do processo do CLI

| Item | Claude | Codex | OpenCode | agy |
|---|---|---|---|---|
| leitura e escrita | pastas liberadas do agente (ou do projeto), `run/<task_id>/`, `~/.claude/projects` | idem, `CODEX_HOME` do app | idem, `~/.local/share/opencode` | idem, pasta de estado do `agy` |
| leitura e execução | pastas do sistema, do `PATH` resolvido e a instalação do CLI | idem | idem | idem |
| rede | TCP 443 e a porta da ponte em `127.0.0.1` | idem | idem | idem |
| filtro (D-6) | kernel < 7.1: `deny_unix` + `deny_io_uring` | idem | idem | idem |
| lacunas (S-03) | nenhuma | `WritableConfigRoot` some com o `CODEX_HOME` do app | `NoNetworkFilter` | `SharedTerminals` some sem `/dev/pts` (shell do `agy` desligado) |
| limites | `Limits::CLI`: 512 processos e **sem** `RLIMIT_AS` (V8 e o runtime do Go reservam dezenas de GiB de memória virtual e não sobem com o limite de 2 GiB do `shell_run`); sem limite de tempo por turno (o CLI roda horas); para sem saída por 30 min → `cli_stalled` | idem | idem | idem |
| dispositivos | `/dev/urandom` (leitura) e `/dev/null` (escrita): o Bun aborta sem eles | idem | idem; mais `/proc` (o Bun do OpenCode aborta sem ele), com a lacuna `ProcVisible` | idem |

**DNS:** em Fedora e Ubuntu o `/etc/resolv.conf` é um link para `/run/systemd/resolve/stub-resolv.conf`, e o Landlock julga o alvo. Com rede liberada, o `oly-sandbox` libera só esse arquivo, para leitura. Isso corrige também o `shell_run` com rede e os servidores MCP com rede do M2, que ficavam sem DNS nessas distribuições.

O CLI precisa ler e gravar a própria pasta de configuração, onde está o login dele. Isso não fere a regra 1 da §8.3: quem abre o arquivo é o CLI, dentro do processo dele. O núcleo e as ferramentas do app seguem sem acesso.

## 8. Portão de políticas e semáforo (g)

`oly-core::gate::admit(task) -> Result<Admission, ApiError>`, na ordem do SRS §8.5, antes de qualquer agente iniciar (chat, `project.request`, delegação):

1. Agente e provedor existem e estão `connected`; integridade não é `mismatch` nem `blocked_version` (`cli_modified`, `cli_blocked`); CLI deslogado → `cli_logged_out`.
2. Caso de uso a partir de (`mode`, `trigger`, `principal`). No desktop do M3: `desktop_interactive`.
3. Termos do caso no catálogo: `blocked` → `terms_blocked`; `uncertain` → roda com aviso no desktop. No modo servidor, a regra fica para o M7.
4. Principal: provedor `subscription` exige `principal = owner` (`subscription_owner_only`).
5. Orçamento: fica para o CUS-03 (M6). O passo existe no portão e hoje sempre passa.
6. Vaga no semáforo do vendor (padrão 2, de 1 a 8, em `settings.cli_slots`). Sem vaga → a tarefa vai para `waiting_slot`, e o evento `slot.usage {vendor, running, limit, queued}` é publicado. A fila é FIFO por vendor; a vaga liberada acorda a próxima.
7. Profundidade e limites da equipe (§9).

Cada recusa gera auditoria (`gate.denied`, com o código) e um `ApiError` com código estável. Erro de cota do CLI (`rate_limit`, `usage_limit_exceeded`) → `waiting_quota` até o reset informado (ou 1 h), com aviso; nunca troca de conta (regra 4).

## 9. Projetos e equipes (j, t)

### 9.1 Projetos (PRJ-01, PRJ-02, PRJ-04)

> **Mudou em 2026-12-26** (`docs/design/m3-interface-projetos-e-bots.md`, §6): a pasta de trabalho é da **sessão**, não do agente. Ligar um agente ao projeto só registra a autorização; não cria grant de pasta. O `cwd` do turno vem do worktree da sessão. Onde o texto abaixo diz o contrário, vale o desenho novo.

- `project.create {name, description?, root_path}`: a pasta passa pelo `check_folder` do M2. Uma pasta que contém caminho negado (pasta pessoal, `/`) é recusada.
- Ligar um agente ao projeto (`agent_projects`) cria o grant da pasta do projeto com `origin = 'project'`, ler e editar, depois da confirmação nativa: amplia permissão, como o `agent.grants_put` do M2. Desligar apaga só os grants `origin = 'project'` daquele projeto.
- A conversa de um agente dentro do projeto roda com `cwd` na pasta do projeto (CLI e `shell_run`); fora de projeto, no `work/` do agente, como no M2.
- **Linha do tempo:** o núcleo grava em `timeline` tarefa criada, terminada e com falha; delegação; aprovação pedida e decidida; arquivo alterado (`fs_write`, `fileChange` do Codex, `Edit`/`Write` do Claude); mensagem entre agentes. `project.timeline {project_id, agent_id?, kinds?, cursor}` pagina por `at DESC`. O evento `timeline.added` atualiza a tela aberta.
- **Visão geral:** `project.overview` → por projeto, agentes ativos e o que espera o dono (aprovações pendentes, tarefas com falha, perguntas).
- **Estado dos agentes:** o evento `agent.status {agent_id, state, task_id?}` (`idle`, `working`, `waiting_approval`, `waiting_slot`, `error`) sai das mudanças de `tasks.status`.
- **Caixa única:** `approval.list {project_id?}` (o comando do M2 ganha o filtro). Notificação do sistema quando chega um pedido e a janela está sem foco (plugin `notification` do Tauri). A notificação traz só o nome do agente e o tipo da ação, nunca o conteúdo.

### 9.2 Equipes (HUB-06, PRJ-03)

- `team.create {name, project_id?, coordinator_id, members: [{agent_id, role?}], limits?}`. O coordenador não pode ser membro. Membros: 1 a 8.
- **Ferramentas do coordenador** (no `CoreToolHost`, então pelo runtime nativo e pela ponte):
  - `team_delegate {member, instructions, expected_output?}` → cria a tarefa filha (`parent_id`, `depth + 1`, mesmo `root_id` e `principal`, `trigger = delegation`), com uma conversa própria (`threads.channel = 'team'`), e devolve o `task_id` na hora;
  - `team_wait {task_ids, timeout_s ≤ 600}` → espera as filhas e devolve o resultado de cada uma, envelopado como não confiável e com a origem (`agent`, modelo, tokens, custo, status);
  - `team_report {summary}` → marca o resultado consolidado da tarefa raiz.
- **As filhas rodam em paralelo** pelo portão (§8), então os semáforos valem para elas: o terceiro pedido simultâneo na mesma assinatura espera na fila (critério da demo).
- **Freios** (padrões do SRS, configuráveis em `teams.limits`): profundidade máxima 3; até 20 delegações por raiz; não delegar para um ancestral da cadeia (`team_cycle`); 30 min sem progresso por filha → `failed` com `team_stalled`; orçamento da raiz, se houver, somando as filhas.
- **Falha de provedor:** a filha vai para `failed` com `provider_unavailable`. O coordenador recebe o erro no `team_wait`, e a tela oferece `task.retry {task_id, switch_model?}`.
- **`project.request {project_id, text}`** cria a tarefa raiz para o coordenador da equipe do projeto (`trigger = ui`, `principal = owner`). Sem equipe, vai para o único agente ligado; com mais de um agente e sem equipe, recusa com `project_needs_team`.
- **Controle por tarefa (PRJ-03):** `task.cancel` (já existe) cancela a árvore; `task.pause`/`task.resume` valem para tarefas `queued` ou `waiting_slot` (uma tarefa rodando não pausa no meio do turno: cancela); `task.reassign {task_id, agent_id}` vale para tarefas que ainda não começaram.

## 10. Comandos e eventos novos

| Domínio | Comandos |
|---|---|
| provider | `provider.detect_clis` (com os termos), `provider.cli_connect`, `provider.cli_verify`, `provider.cli_login_start` (fatia d) |
| project | `project.create`, `project.update`, `project.archive`, `project.list`, `project.get`, `project.overview`, `project.timeline`, `project.request`, `project.agents_set` |
| team | `team.create`, `team.update`, `team.delete`, `team.list`, `team.get` |
| task | `task.list`, `task.get`, `task.steps`, `task.pause`, `task.resume`, `task.reassign`, `task.retry` |
| approval | `approval.list` ganha `project_id?` |
| settings | `cli_slots` por vendor (1 a 8) no `settings.update` |

Eventos: `task.step` (`TaskStep`), `agent.status`, `slot.usage`, `timeline.added`. `task.updated` ganha `project_id` e `parent_id`.

## 11. Códigos de erro novos (`ApiError.code`)

`cli_not_found`, `cli_modified`, `cli_blocked`, `cli_logged_out`, `cli_third_party_login`, `cli_login_not_allowed`, `cli_stalled`, `cli_session_lost` (aviso), `terms_blocked`, `terms_changed`, `subscription_owner_only`, `subscription_exists`, `waiting_quota`, `team_depth`, `team_limit`, `team_cycle`, `team_stalled`, `project_needs_team`, `project_folder_denied`, `task_not_pausable`, `task_not_reassignable`.

## 12. Modelo de ameaças do M3

Continua a numeração do `ameacas-m2.md`, que vai até a A-23.

| Id | Ameaça | Controle |
|---|---|---|
| A-24 | O app lê, copia ou exporta a credencial de um CLI. Risco residual: o próprio CLI precisa ler o login dele, então uma ferramenta do CLI (um `cat`, um `Read`) alcança o arquivo; o pedido passa pelo `oly_permission`, e a lista de negação recusa o caminho, mas um comando que o CLI não pergunte não passa por ali | Lista de negação embutida + `credential_paths` do catálogo, aplicada às ferramentas, ao exportador e ao backup; a verificação de login usa o CLI; teste automatizado: `fs_read` e o exportador recusam cada caminho (critério do roadmap) |
| A-25 | Variável de credencial vaza para outro filho | Ambiente limpo; `env_allow` só no filho do CLI dono; teste: o `shell_run` e o MCP stdio não veem `CLAUDE_CODE_OAUTH_TOKEN` mesmo com ela no ambiente do app |
| A-26 | CLI modificado ou destino trocado | SHA-256 e `blocked_versions` no portão; `env_denylist` removida; `--settings` com `env` zerado no Claude (Q8); `--strict-mcp-config` |
| A-27 | Outro processo local usa a ponte | A-18: loopback literal, token por sessão em tempo constante, `Host` exato, `Origin` recusado, token só por variável de ambiente, expira com a tarefa |
| A-28 | Injeção de prompt atravessa a equipe | Resultado de filha envelopado como não confiável e com origem; a tarefa delegada por um coordenador contaminado começa contaminada; resultado de CLI sempre contaminado (§6.1); o coordenador contaminado continua sob as regras de risco do M2 |
| A-29 | Laço de delegação ou explosão de custo | Freios do §9.2; semáforo; auditoria de cada delegação |
| A-30 | Quem não é o dono aciona uma assinatura | `principal` herdado da raiz e conferido no portão (regra 3); a ponte carrega o `principal` do token, não um parâmetro do CLI |
| A-31 | Dados pessoais do `auth status` vazam | O núcleo lê só o booleano e a cota; o resto não vai para log, evento ou auditoria |
| A-32 | O CLI roda fora da pasta | Landlock com as pastas do agente ou do projeto; `cwd` dentro delas; kernel < 7.1 → `Partial`, rotulado |
| A-33 | Permissão do CLI concedida sem o dono ver | Pedido do CLI → mesmo cartão e diálogo nativo do M2, com a ação inteira (comando, arquivo, diff quando o CLI manda) |

## 13. Memória: orçamento

Meta do SRS §12.2: 300 MB para o app inteiro, no máximo 10 MB a mais por marco, medido lado a lado com o M2. Os CLIs são processos filhos que só existem durante a tarefa e não entram na medição ociosa. A ponte é um socket e um mapa de tokens (< 1 MB). A tela de projetos entra como rota carregada sob demanda (`lazy`). Medir com `scripts/measure-rss.sh` no fim do M3.

## 14. Fora do M3

- `devpts` privado para o `agy` (contingência +0,5): o Jean escolheu o "parcial" (Q9).
- ACP genérico configurável pela interface: o adaptador fica pronto, mas sem tela para cadastrar outro comando.
- Modo servidor e aceite de assinatura (`server_subscription_ack`): M7.
- Orçamentos (CUS-03): M6. O passo 5 do portão existe e hoje sempre passa.
- Referências da biblioteca no projeto (BIB-06): M4.
- Aprovar pelo Telegram (SRV-03): M7.
- Conversão de moeda: continua adiada (M1).

## 15. Perguntas para o Jean

Nenhuma bloqueia o começo. Ficam para a demo:

1. **OpenCode:** sem login de provedor nesta máquina, ele sai do M3 como "não verificado" (o roadmap permite). Se quiser, entre num provedor do OpenCode antes da demo, e eu gravo o turno.
2. **Login do Codex:** com o `CODEX_HOME` do app (Q10), você vai precisar entrar no Codex de novo, pelo app (device code). O login do terminal fica intocado.

## 16. Riscos

- **`codex app-server` experimental:** comparar o esquema (`generate-json-schema`) a cada versão nova; o Codex pode ficar sem versão liberada por um tempo.
- **Versões dos CLIs nesta máquina já passaram das gravadas no S-04** (Claude 2.1.357 contra 2.1.347): gravar de novo as fixtures na fatia de cada CLI, numa conta Unix descartável, com o `fixture_privacy`.
- **Kernel < 7.1:** os CLIs rodam em `Partial` até no Claude; a tela mostra o motivo.
- **A medida do `s05_bench` na máquina de referência segue pendente.** Ela só decide o M4 (vetor `float` ou `int8`). O M3 não depende dela.
- **Sessão única:** fatias em série; as estimativas do roadmap supunham até 4 agentes em paralelo.

Não contém material do OpenBot.
