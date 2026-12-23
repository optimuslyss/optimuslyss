# 04. Roadmap do MVP

| Campo | Valor |
|---|---|
| Status | Proposto (revisão do Jean) |
| Data | 2026-12-03; estimativas revisadas em 2026-12-16 (fim do M0) |
| Dono | GPM |
| Base | `01-PRD.md` v0.4 (escopo e RICE), `02-SRS.md` (arquitetura, spikes §15), `03-MAPA-DE-FLUXO.md`, `05-PARECER-POLITICAS.md`, relatórios em `docs/spikes/` |

Esforços em **pessoa-semanas**, estimados pelo GPM a partir do RICE do PRD e revisados com os números dos spikes do M0 (ver "Revisão das estimativas"). Não são datas: o ritmo depende de quantos agentes trabalham ao mesmo tempo (no máximo 4) e das revisões do Jean.

## Princípios do plano

1. **Cada marco termina com algo que o Jean usa de verdade**, não com camadas soltas. A demonstração de saída é o critério de aceite do marco.
2. **Riscos técnicos primeiro.** Os spikes do SRS (§15) decidem a biblioteca do canvas, o sandbox e os contratos dos CLIs antes de construir em cima deles.
3. **Segurança e conformidade desde o primeiro commit:** licença, DCO, auditoria de licenças, redação de segredos e checagem de permissões no núcleo não ficam para o fim.
4. **Desktop primeiro, servidor logo depois.** O núcleo nasce separado do Tauri (ADR-01), então o modo servidor é um hospedeiro a mais, não uma reescrita.
5. **Sala limpa:** ninguém que implementa lê o código do OpenBot; ideias só a partir da `00` e do SRS §14.

## Visão geral

```mermaid
flowchart LR
  M0["M0 Fundação<br/>e spikes"] --> M1["M1 Primeiro agente<br/>(API e local)"]
  M1 --> M2["M2 Estúdio de agentes<br/>e permissões"]
  M2 --> M3["M3 CLIs, equipes<br/>e projetos"]
  M2 --> M4["M4 Biblioteca<br/>de referências"]
  M3 --> M5["M5 Workflows<br/>e canvas com IA"]
  M4 --> M5
  M5 --> M6["M6 Rotinas<br/>e orçamentos"]
  M6 --> M7["M7 Modo servidor<br/>e Telegram"]
  M7 --> M8["M8 Release 0.1<br/>pública"]
  M8 --> SP["Pedido à<br/>SignPath"]
```

| Marco | Entrega para o usuário | Histórias do PRD | Esforço inicial | Revisado no M0 |
|---|---|---|---|---|
| M0 | Repositório pronto para contribuição; decisões técnicas medidas | — (RNF-OSS, spikes S-01 a S-06) | 3 | 3 (concluído) |
| M1 | Conversar com um agente por API key ou Ollama, vendo tokens e custo | HUB-01, HUB-02, HUB-05, CUS-01, CUS-02 | 6 | 5 |
| M2 | Criar agentes com identidade, instruções, memória, pastas permitidas e MCP | EST-01 a EST-05 | 7 | 6 |
| M3 | Usar Claude Code, Codex, OpenCode e AGY; montar equipe; ver agentes trabalhando por projeto | HUB-03, HUB-06, PRJ-01 a PRJ-04 | 12 | 11 |
| M4 | Guardar design systems, prompts e scripts e combinar partes num projeto | BIB-01, BIB-02, BIB-03, BIB-04, BIB-06, BIB-07 | 7 | 7 |
| M5 | Montar workflows no canvas e pedir ao agente que monte por você | WF-01 a WF-04 | 11 | 13 |
| M6 | Rodar agentes e workflows por horário, arquivo e webhook, com limite de gasto | ROT-01, ROT-02, ROT-03, ROT-05, CUS-03 | 4 | 4 |
| M7 | Instalar na VPS, deixar 24/7 e falar com os agentes pelo Telegram | SRV-01, SRV-02, SRV-03, ROT-04 | 8 | 7 |
| M8 | Primeira release pública (sem assinatura), site com downloads, documentação e política de assinatura | RNF 7.4 a 7.6 | 3 | 4 |
| **Total** | | | **≈ 61** | **≈ 60** (até ≈ 64 com as contingências) |

Esforços em pessoa-semanas. O M0 fica com os 3 estimados: o esforço real não foi medido em pessoa-semanas (2 semanas de calendário, com agentes em paralelo).

## Revisão das estimativas (fim do M0, 2026-12-16)

O total quase não muda, mas o esforço troca de lugar: os spikes já entregaram código de produção (casca, catálogo de comandos, sandbox, parsers dos CLIs, `oly-store`), o que encolhe M1, M2, M3 e M7; o recuo do canvas e a medição no Windows crescem M5 e M8.

| Marco | Antes → depois | Por quê |
|---|---|---|
| M1 | 6 → 5 | Encolhe: catálogo de comandos, dois transportes, bindings e casca Tauri prontos (S-06, S-02); `oly-store` abre o banco em WAL com FTS5 e `sqlite-vec` (S-05). Falta o canal de eventos para o streaming. |
| M2 | 7 → 6 | Encolhe: `oly-sandbox::landlock` pronto e testado, com níveis `Full`/`Partial`, lacunas e contêiner (S-03). O Job Object do Windows continua inteiro. |
| M3 | 12 → 11 | Encolhe: parsers e testes de contrato dos 4 CLIs em `oly-agents::cli` (S-04) e o nível do Codex já ligado ao Landlock (S-03). Cresce: comparar o esquema do `codex app-server` por versão, caminhos de estado por versão no catálogo, gravar o turno do OpenCode, isolar as configurações de cada CLI. |
| M4 | 7 → 7 | Sem mudança: o recuo do FTS (`prefix='3 4'` + guarda) é pequeno, mas entram indexação em lotes em segundo plano e, se a referência pedir, o vetor `int8` com recall medido. |
| M5 | 11 → 13 | Cresce: degraus 1 e 2 em todas as plataformas e arestas em `<canvas>` só no Linux, com seleção e destaque das arestas feitos à mão (o destaque do lote do agente no WF-02 depende disso); dois caminhos de aresta para testar; nova medição do zoom. Contingência: +2 a 3 se o zoom a 60 Hz exigir o degrau 4 (renderizador próprio só para o zoom). |
| M6 | 4 → 4 | Sem mudança: nenhum spike tocou rotinas ou orçamentos. |
| M7 | 8 → 7 | Encolhe: servidor axum com WebSocket JSON-RPC, checagem de `Origin` e limite por conexão prontos (S-06); Landlock em Docker e Podman verificado (S-03). |
| M8 | 3 → 4 | Cresce: medir memória e canvas no Windows real (WebView2), decidir o AppImage e fixar versões e hashes do `linuxdeploy` (S-02), definir o identificador do app. |

Contingências fora do total: degrau 4 do canvas (+2 a 3, M5) e devpts privado para o `agy` (+0,5, M3, se o Jean escolher).

## M0. Fundação e spikes

**Status: concluído em 2026-12-16.**

| Spike | Decisão | Efeito no plano |
|---|---|---|
| [S-01 canvas](spikes/S-01-canvas.md) | Seguir com `@xyflow/react` e aplicar o recuo: nível de detalhe e `onlyRenderVisibleElements` em todas as plataformas, arestas em `<canvas>` só no Linux | M5 cresce; lançar no Linux depende de medir o zoom a 60 Hz com GPU integrada antes de fechar o M5 |
| [S-02 casca](spikes/S-02-casca.md) | Seguir: NSIS 1,9 MiB, deb/rpm 3,1 MiB, AppImage 78–108 MiB; memória medida por PSS passa de forma provisória, com folga de ~40–100 MiB | Medir a memória de novo no fim do M1 e do M2; Windows real no M8 |
| [S-03 Landlock](spikes/S-03-landlock.md) | Seguir: os 4 CLIs rodam sob Landlock; nível completo exige kernel ≥ 7.1 (abaixo, "isolamento parcial"); Codex, OpenCode e `agy` ficam "parcial" por lacunas próprias | M2 encolhe (sandbox do Linux pronto); M3 herda três decisões do Jean |
| [S-04 contratos dos CLIs](spikes/S-04-contratos-cli.md) | Seguir com os 4 CLIs; parsers e testes por versão em `oly-agents::cli`; login e cota pelo próprio CLI | M3 encolhe; `codex app-server` experimental e turno do OpenCode sem gravação viram risco e critério do M3 |
| [S-05 SQLite](spikes/S-05-sqlite.md) | Seguir com SQLite + FTS5 + `sqlite-vec`, com recuo no FTS (`prefix='3 4'` + guarda de amplitude); MSRV 1.93 | M4 sem mudança; vetor medido na máquina de referência antes do M3 |
| [S-06 bindings](spikes/S-06-bindings.md) | Seguir com o ADR-03: catálogo único, dois transportes, mesmo tipo, checagem de `Origin` | M1 e M7 encolhem (base pronta) |

Windows real ainda não medido (memória da casca e canvas no WebView2): fica para o M8, no dual boot do Jean.

**Objetivo:** repositório público com as regras de conformidade ativas e as perguntas técnicas de maior risco respondidas com medição.

Escopo:
- Estrutura do workspace (SRS §4) só com esqueletos; `LICENSE` Apache-2.0, `NOTICE`, `CONTRIBUTING.md` com DCO e regra de sala limpa, template de PR com a declaração do parecer, `SECURITY.md`, `CODE_SIGNING_POLICY.md` (rascunho).
- CI no GitHub Actions: `cargo fmt`, `clippy`, testes do Rust, lint e typecheck do `web/`, `cargo-deny` e verificador de licenças npm, checagem de DCO, checagem de bindings gerados (ADR-03).
- Spikes do SRS §15, cada um com relatório curto em `docs/spikes/`:
  - **S-01** canvas com 300 nós no WebKitGTK e no WebView2 (decide se a escada do ADR-02 entra no M5);
  - **S-02** tamanho e memória de uma casca Tauri v2 + React;
  - **S-03** Landlock com os 4 CLIs e no Docker;
  - **S-04** contratos de cada CLI e como verificar login sem ler credenciais;
  - **S-05** `rusqlite` com FTS5 + `sqlite-vec` e o WASM do `oly-wf-model`;
  - **S-06** um comando de ponta a ponta no Tauri e no WebSocket com tipos gerados.

**Critério de saída:**
- O CI passa em PR de teste, e bloqueia um commit sem `Signed-off-by` e uma dependência com licença proibida.
- Os seis spikes têm relatório com número medido, e cada risco tem decisão (seguir, aplicar o recuo, mudar).
- O GPM revisa as estimativas deste roadmap com os números dos spikes.

**Riscos (como terminaram):** o S-01 ficou abaixo de 45 fps no Linux sem recuo; com os degraus 1 a 3 passou do piso sem renderizador próprio, e o M5 cresce menos que o previsto. No S-03 nenhum CLI foi incompatível, mas Codex, OpenCode e `agy` entram com "isolamento parcial", rotulado.

## M1. Primeiro agente (API e modelos locais)

**Objetivo:** o app desktop abre, conecta um provedor e conversa com um agente com streaming, registrando tokens e custo.

Escopo: `oly-store` (escritor único, migrations, backup antes de migrar), `oly-secrets` (chave mestra no cofre do SO, envelope, redator), `oly-catalog` (catálogo assinado com modelos, preços e termos), `oly-providers` (Anthropic, OpenAI-compatível, Gemini, Ollama, LM Studio), runtime nativo do agente com streaming, casca Tauri com o catálogo de comandos (ADR-03), telas de provedores e de conversa, registro de uso e painel simples de custo.

**Critério de saída (demo):** colar uma API key, ver o teste passar e a lista de modelos; conversar com streaming; trocar de modelo no meio da conversa; o painel mostra tokens e custo por dia e por modelo, com a data da tabela de preços; o Ollama local aparece sozinho com custo zero; nenhum segredo aparece em log, export ou erro (teste automatizado do redator); memória ociosa medida de novo com `scripts/measure-rss.sh` em ambiente limpo (PSS da árvore ≤ 250 MB, USS do núcleo ≤ 80 MB, somando o `SwapPss`), resultado registrado no S-02.

**Status: concluído em 2026-12-17** (PRs #22–#29, #31, #32), com uma ressalva: a demo com API key real e com modelo baixado no Ollama ficou pendente do Jean. Todo o resto do critério foi verificado no app real (WebKitGTK) com o provedor falso e por E2E no CI contra o núcleo real.

| Medição | Resultado | Meta |
|---|---|---|
| Memória ociosa, PSS da árvore com `SwapPss` | 230–233 MiB (até 244 MB) | ≤ 250 MB |
| USS do núcleo | 60–67 MiB | ≤ 80 MB |
| Atraso delta → pintura, WebKitGTK, build debug | p95 69 ms | ≤ 100 ms |
| Abertura até a tela utilizável (cache quente) | p95 795 ms | ≤ 2 s |

Detalhes da memória no S-02. **A folga da memória é de ~6 MB:** medir de novo a cada tela nova do M2 e antes do canvas (M5); passou da meta, parar e decidir.

**Adiado do M1 (decisão do Atlas):** moeda em BRL com cotação (CUS-02; o M1 mostra só USD, porque a cotação exige um serviço externo de câmbio); rotação da chave mestra (req. 4 do modelo de ameaças); apagar todos os dados da instância (`instance.wipe`, req. 24, junto da política de privacidade no M8); assinatura de produção do catálogo (D-4: o build de release usa `OLY_CATALOG_DEV=1` até o Jean assinar; obrigatório antes do download de catálogo no M2); mover o SQL do núcleo para `oly_store::repo` (issue #30).

## M2. Estúdio de agentes e permissões

**Objetivo:** agentes com identidade, instruções, memória isolada, pastas permitidas checadas no núcleo e servidores MCP.

Escopo: EST-01 a EST-05; `oly-policy` (permissões de ler, escrever e executar, aprovações), `oly-sandbox` (Landlock no Linux, Job Object no Windows), memória essencial + pesquisável (FTS5), compactação com freios, auditoria local, ponte MCP em loopback e cadastro de servidores MCP (stdio e HTTP) com segredos cifrados.

**Critério de saída (demo):** criar um agente com ícone e instruções em `AGENTS.md`; ele lembra uma memória essencial em outra conversa e não vê a memória de outro agente; ao pedir para ler fora da pasta liberada, a ação é negada e registrada na auditoria; uma ação destrutiva pede confirmação; um servidor MCP local liga, aparece com status e log, e o agente usa uma ferramenta dele; em kernel abaixo do 7.1 a tela mostra "isolamento parcial".

**Medições de saída:** memória ociosa de novo, como no M1 (se passar da meta, parar e decidir antes do M3; **feito em 2026-12-22:** 264–272 MB, acima dos 250 MB de então, e a meta passou para 300 MB com no máximo 10 MB a mais por marco, SRS §12.2); busca vetorial (`s05_bench`) na máquina de referência (i5-10210U ou Ryzen 5 3500U, SSD SATA) antes de abrir o M3 e o M4: p95 acima de 200 ms → o M4 usa `int8[768]` (S-05).

**Riscos:** kernel < 7.1 (comum em distros LTS e VPS) → o sandbox fica em `Partial` e a fuga por socket UNIX com caminho continua aberta (S-03). Rotular sempre; não bloquear.

## M3. CLIs, equipes e estúdio de projetos

**Objetivo:** usar as assinaturas pelos CLIs oficiais, montar equipes multiagente e ver o trabalho por projeto na tela principal.

Escopo:
- HUB-03 com os adaptadores do SRS §8.2: `claude` (stream-json, sem disparar login), `codex app-server`, ACP para `opencode` e `agy`; tela de termos por provedor; detecção sem instalar.
- Portão de políticas (SRS §8.3 a 8.5): as 5 proibições impostas no núcleo; semáforo por assinatura (padrão 2).
- HUB-06 equipe com coordenador, delegação e consolidação.
- PRJ-01 a PRJ-04: projetos com pasta, agentes e referências; estados dos agentes em tempo real; linha do tempo; caixa única de aprovações.

**Critério de saída (demo):** um projeto com uma equipe de 3 agentes em 3 provedores diferentes (ex.: arquiteto no Claude Code, programador no Codex, revisor por API key) recebe um pedido, divide em tarefas visíveis, cada passo mostra agente, modelo, tokens e custo, e o resultado volta consolidado; o terceiro pedido simultâneo na mesma assinatura espera na fila; o app recusa ler o arquivo de credenciais de um CLI (teste automatizado); turno do OpenCode gravado com provedor logado (uso, ferramenta e permissão) e a fuga do OpenCode verificada, ou o OpenCode sai do M3 rotulado como "não verificado" (S-03, S-04); Codex, OpenCode e `agy` aparecem como "isolamento parcial".

**Riscos:**
- Contratos dos CLIs mudam sem aviso → testes de contrato por versão (S-04) e lista de versões bloqueadas no catálogo.
- **`codex app-server` é experimental** → comparar o esquema gerado (`generate-json-schema`) a cada versão nova no catálogo e bloquear a que quebrar o contrato; o Codex pode ficar sem versão liberada por um tempo.
- **Kernel < 7.1** → os CLIs rodam em `Partial` até no Claude; a tela de termos e o estado do agente mostram o motivo.

## M4. Biblioteca de referências

**Objetivo:** organizar design systems, prompts e scripts e combinar partes deles em projetos novos.

Escopo: BIB-01 (pastas, tipos, metadados, pré-visualização de cores, tipografia e animações), BIB-02 (versões endereçadas por conteúdo, diff, restaurar), BIB-03 (busca por texto e semântica local), BIB-04 (`@arquivo` na conversa), BIB-06 (marcar seções de vários `DESIGN.md` e ligar ao projeto por referência; gerar o `DESIGN.md` do projeto), BIB-07 (salvar na biblioteca com tags sugeridas).

**Critério de saída (demo, o exemplo do Jean):** escolher "animações" de um `DESIGN.md` e "cores" de outro, ligar ao projeto, pedir ao agente o `DESIGN.md` do site novo; o resultado cita de qual referência veio cada parte, e os arquivos da biblioteca ficam intactos; alterar uma referência faz o projeto avisar.

**Observação:** pode correr em paralelo ao M3, porque depende só do M2.

## M5. Workflows e canvas com IA

**Objetivo:** montar automações no canvas e ver o agente montar e corrigir o fluxo a partir de um pedido em português.

Escopo: `oly-wf-model` (documento, operações, validação, layout, nativo + WASM), WF-01 (tipos de nó do MVP, conexões tipadas, desfazer, auto-organizar), WF-02 (protocolo do SRS §9: lote validado, layout pelo núcleo, destaque, desfazer o lote, conflito com a edição do usuário), WF-03 (execução com entrada, saída, tokens e custo por nó; rodar a partir de um nó; "explicar e corrigir este erro"), WF-04 (arquivo `*.oflow.json` versionado).

**Critério de saída (demo):** pedir "quando aparecer um PDF nesta pasta, resuma e salve o resumo na pasta X"; o agente cria e conecta os nós em tempo real, destacados; o usuário desfaz o lote com um clique e pede de novo; uma edição inválida do agente volta como erro e ele corrige; a execução do agente só acontece depois de aprovação (D8); canvas de 300 nós dentro da meta do S-01, com o recuo do S-01 ligado; **antes de fechar o M5**, a matriz do zoom (`spikes/s01-canvas/run.sh`) repetida no Ubuntu 24.04 com GPU integrada e tela de 60 Hz, com p50 ≥ 45 fps. Abaixo disso, o Linux não lança com o canvas até o degrau 4 do zoom.

**Riscos:** o maior esforço do MVP. Se atrasar, entregar WF-01/03/04 primeiro e o WF-02 logo em seguida, sem tirar o WF-02 do MVP (é o diferencial).

## M6. Rotinas e orçamentos

**Objetivo:** agentes e workflows rodando sozinhos com controle de gasto.

Escopo: ROT-01 (cron com texto legível e fuso), ROT-02 (eventos de arquivo com debounce), ROT-03 (webhook assinado; no desktop só em `127.0.0.1`; nunca com assinatura de CLI), ROT-05 (pausar, retomar, rodar agora, pausa após falhas repetidas), CUS-03 (orçamentos com avisos em 80% e 100%, sem nunca trocar de conta).

**Critério de saída (demo):** uma rotina diária roda no horário e aparece no histórico com custo; uma rotina por arquivo dispara uma vez por rajada; um webhook sem assinatura válida é recusado; ao bater 100% do orçamento, a rotina pausa e avisa.

## M7. Modo servidor e Telegram

**Objetivo:** o mesmo estúdio 24/7 na VPS do Jean, acessível pelo navegador, pelo desktop e pelo Telegram.

Escopo: SRV-01 (`oly-server` com axum, imagem Docker sem CLIs, `compose.yaml` com Caddy, senha + TOTP, chave mestra por Docker secret, guia de hardening, imagem assinada com cosign), SRV-02 (desktop pareado alterna entre "este computador" e "minha VPS"), ROT-04 (rotinas 24/7 com API key por padrão e aviso para assinatura), SRV-03 (bot do próprio usuário por long polling, lista de IDs numéricos, aprovações com botões, limites de 1 msg/s e 20 MB, recusa de segredos, modelo de política de privacidade do bot).

**Critério de saída (demo):** subir numa VPS limpa seguindo só o guia, com `docker compose up`; entrar com senha e TOTP; desligar o computador do Jean e ver uma rotina rodar; pedir uma tarefa pelo Telegram, aprovar uma ação pelo botão e receber o resultado; uma conta do Telegram fora da lista é recusada e registrada; teste de segurança da QA sem achado alto aberto.

**Riscos:** VPS com kernel < 7.1 → sandbox `Partial` no contêiner (o nível depende do kernel do host, S-03); o guia de instalação diz como ver o nível e o painel o mostra.

**Por que não antes:** o modo servidor expõe agentes que rodam comandos na internet; ele entra quando permissões, sandbox e portão de políticas (M2, M3) já estão testados.

## M8. Release 0.1 pública

**Objetivo:** primeira versão instalável e documentada, pronta para o pedido à SignPath.

Escopo: build verificável pelo GitHub Actions a partir de tag (RNF-OSS-03), instalador NSIS, `.deb`, `.rpm` e AppImage com checksums e assinatura Sigstore, atualizador com chave Ed25519, política de privacidade no instalador e na primeira abertura, desinstalador que oferece apagar os dados, interface em pt-BR e en, acessibilidade das telas principais, guia de instalação desktop e VPS, página "Code signing policy" (RNF-OSS-05), revisão final de QA e de segurança.

**Site do projeto (decisão do Jean, 2026-12-03):** site estático hospedado na VPS do Jean (ou na Cloudflare Pages), com o que o app faz, guias, política de privacidade e a página "Code signing policy". O botão de download aponta para as Releases do GitHub, sem espelhar os arquivos na VPS: os binários continuam saindo só do CI (RNF-OSS-03, exigência da SignPath), a banda não pesa na VPS e o site não registra quem baixa. O download nunca exige cadastro. O site não roda o app: o modo servidor (M7) é cada usuário na própria VPS.

**Critério de saída:** release 0.1 publicada no GitHub, instalada do zero em Windows 11, Ubuntu 24.04 e numa VPS, com as metas de desempenho do SRS §12 medidas e publicadas nas notas da release; no Windows 11 real (dual boot do Jean), memória ociosa da casca com WebView2 e matriz do canvas do S-01 medidas, o que fecha as medições por proxy do M0.

**Depois do M8:** pedido à SignPath Foundation (RNF-OSS-07: o projeto já publicado e mantido); a partir da aprovação, o instalador do Windows sai assinado.

## Pós-MVP (ordem por RICE)

1. EST-06 skills e EST-07 criar agente por conversa.
2. CUS-04 uso real e cota dos provedores, onde houver API oficial.
3. WF-05 templates e WF-06 sub-fluxos e nós de equipe.
4. HUB-04 OAuth com PKCE (depois de revisar termos e verificação de app de cada provedor).
5. AppContainer no Windows (spike S-03b) para tirar o "isolamento parcial".
6. BIB-05 sincronização desktop ↔ VPS.
7. Interface na Cloudflare Pages (SRS D10: mesmo domínio registrável da VPS).
8. macOS.

Fora do roadmap: WhatsApp (SRV-04, bloqueado por política), app mobile, qualquer recurso pago ou servidor do projeto.

## Como o trabalho é executado

- **Um marco por vez no caminho crítico;** M4 pode correr em paralelo ao M3. No máximo 4 agentes trabalhando ao mesmo tempo; fila em `~/OpenBot/Shared/optimuslyss/fila.md`.
- **Fluxo por marco:** o Arquiteto quebra o marco em tarefas atômicas (a partir do SRS) → o Designer de UX entrega telas e microcopy das histórias do marco → engenheiros implementam, cada um no seu worktree e branch → a QA revisa com a suíte completa uma vez por branch → PR com base na `main` → o Jean mescla.
- **Testes de quem implementa:** só `cargo fmt --check`, `cargo clippy` e `cargo test -p <crate alterado>`, e no `web/` só lint, typecheck e testes de unidade dos arquivos alterados. Suíte completa, build de instaladores e testes de ponta a ponta só na revisão da QA.
- **Revisão de políticas** antes de ligar cada CLI novo e antes do M7.
- **Revisão de LGPD** (Staff Privacy & LGPD Officer) antes do M7: o modo servidor e o Telegram passam a tratar mensagens e arquivos que podem conter dados de terceiros.

## Métricas por marco

| Marco | O que medir |
|---|---|
| M1 | Tempo da instalação até a primeira resposta (meta da ativação: ≤ 10 min); precisão do custo estimado contra a fatura do provedor (≤ 10%) |
| M3 | Tarefas de equipe concluídas sem intervenção; recusas do portão de políticas (esperado: só nos testes) |
| M5 | % de lotes do agente mantidos pelo usuário (meta: ≥ 70%); fps do canvas no Linux e no Windows |
| M7 | Disponibilidade da instância na VPS do Jean por 2 semanas; tentativas recusadas no Telegram e no login |
| M8 | Metas do SRS §12; issues abertas por usuários externos nas 4 primeiras semanas |

Sem telemetria (PRD 4.2): as medições vêm do uso do Jean, de testes automatizados e de pesquisa voluntária.

## Decisões do Jean que afetam o plano

Em 2026-12-16 o Jean aceitou as recomendações das quatro primeiras (SRS Q8–Q11): Claude isolado das configurações do usuário; `agy` sem `/dev/pts`, rotulado parcial; Codex com `CODEX_HOME` próprio do app (condicionado à medição no M3); buscas amplas pelos mais novos. Segue aberta só a do identificador do app.

| Decisão | Prazo | Opções (recomendação do relatório) | Efeito no plano |
|---|---|---|---|
| Claude isolado das configurações do usuário (S-03, risco 1) | antes do M3 | (a) `--setting-sources project,local`, perdendo hooks, plugins e permissões do usuário no app; (b) `--settings` com `env` que zere a URL da API; (c) aceitar e avisar. Recomendado: (a) + (b) | Muda a regra 2 da §8.3 do SRS; esforço já no M3 |
| Terminal do `agy`: parcial ou devpts privado (S-03, risco 2) | antes do M3 | (a) sem `/dev/pts`, shell do `agy` desligado; (b) com `/dev/pts`, rotulado; (c) devpts privado em namespace próprio, 1 a 2 dias | (c) soma +0,5 ao M3 e tira a lacuna `SharedTerminals` |
| Codex: `CODEX_HOME` próprio ou hash da configuração (S-03, risco 3) | estudar no M3 | `CODEX_HOME` do app (a configuração do usuário fica de fora e a raiz gravável deixa de ser a dele) ou hash de `config.toml` e `hooks.json` antes e depois, que pede exceção à regra 1(b) da §8.3 | Pode tirar a lacuna `WritableConfigRoot`; cabe no M3 revisado |
| Ordem "mais novos primeiro" nas buscas amplas (S-05, risco 4) | antes do M4 | Aceitar `rowid DESC` quando a consulta casa com ≥ 10% dos pedaços, com aviso para refinar; ou só pedir uma busca mais específica | Nenhum esforço a mais; muda o comportamento da BIB-03 |
| Identificador do app, hoje `io.github.optimuslyss.desktop` em `apps/desktop/tauri.conf.json` | antes do M8 (não muda depois da release: pastas de dados e atualizador dependem dele) | **Decidido em 2026-12-16:** o Jean criou a org `optimuslyss` e transferiu o repositório para ela; o id `io.github.optimuslyss.desktop` fica | Nenhum |
