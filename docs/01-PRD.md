# Optimuslyss: Product Requirements Document (PRD)

| Campo | Valor |
|---|---|
| Status | Proposto (fase 1, revisão do Jean) |
| Versão | 0.4, 2026-12-03 (0.4: divergências e perguntas do SRS fechadas; 0.2: revisão do Jean — biblioteca de referências, estúdio de projetos, modo servidor na VPS, decisões da seção 10; 0.3: parecer de políticas `05-PARECER-POLITICAS.md`) |
| Dono | GPM |
| Documentos ligados | `00-ANALISE-OPENBOT.md`, `02-SRS.md` (Arquiteto), `03-MAPA-DE-FLUXO.md` (Arquiteto), `04-ROADMAP-MVP.md` |

Convenções: números marcados como **meta** são alvos a validar, não medições. Estimativas RICE são hipóteses do GPM, a revisar depois das primeiras entrevistas e da telemetria.

---

## 1. Problema

Quem trabalha com IA hoje usa vários provedores ao mesmo tempo (assinatura do Claude, do ChatGPT, do Gemini, chaves de API, modelos locais). Cada um tem seu app, seu CLI, seu painel de uso e sua memória. Isso gera quatro dores:

1. **Fragmentação.** Não dá para montar uma equipe em que cada papel usa o melhor modelo para a tarefa (arquiteto num, programador noutro, revisor num terceiro) sem colar texto entre janelas.
2. **Automação cara de montar.** Ferramentas de workflow visual exigem montar nó a nó à mão. O usuário sabe descrever o que quer em português, mas não tem quem desenhe o fluxo por ele.
3. **Custo invisível.** Não há uma visão única de quanto cada agente, modelo e workflow gastou, nem de quanto resta de cota em cada provedor.
4. **Referências que não se reaproveitam.** O usuário junta design systems (`DESIGN.md`) com animações ou paletas de que gosta, prompts que funcionam e scripts úteis, mas eles ficam espalhados. Na hora de começar ou adaptar um projeto, não há onde escolher "as animações daquele, as cores deste" e entregar isso pronto ao agente.
5. **Não dá para ver o trabalho.** Com vários agentes em vários projetos (de código ou não), falta uma visão de quem está fazendo o quê, em qual projeto, com qual resultado. E quando o computador desliga, tudo para.

A referência mais próxima, o OpenBot, resolve bem "agentes persistentes com CLIs locais" e já tem um canvas de workflows que o agente edita por operações em lote (ver `00-ANALISE-OPENBOT.md`). Mas (a) não é open source (PolyForm Noncommercial: proíbe uso comercial), (b) é Electron com cerca de 570 mil linhas e um único event loop no processo principal, pesado em memória, e (c) foi feito para quem já vive em CLIs de código, não para quem quer automação visual com custo controlado. O espaço livre é: **aberto de verdade, leve, com o canvas e o custo como centro da experiência**, não como recurso secundário.

## 2. Visão

> Um estúdio local, aberto e gratuito onde você vê seus agentes trabalhando em cada projeto, de código ou não, monta equipes com os modelos que já paga, descreve uma automação e vê o agente desenhá-la no canvas, e reaproveita sua biblioteca de referências em cada projeto novo. O mesmo estúdio pode rodar 24/7 na sua VPS e atender pelo Telegram ou WhatsApp.

Princípios de produto:
- **Local primeiro.** Arquivos, credenciais e execução ficam na máquina do usuário: o desktop ou a VPS dele. Não existe nuvem nossa.
- **Roda onde você quiser.** O mesmo núcleo roda como app desktop ou como servidor na VPS do usuário (24/7), acessado pelo navegador e por canais de mensagem.
- **Gratuito e sem modelo de negócio.** Nenhum plano pago, nenhuma conta obrigatória, nenhum servidor central mantido pelo projeto.
- **Traga seus provedores.** Nenhum modelo é obrigatório; o app não revende tokens.
- **O agente opera a interface.** Tudo que o usuário faz no canvas, o agente também faz, com as mesmas regras e com desfazer.
- **Permissão explícita.** Nenhum agente lê ou escreve fora das pastas liberadas.
- **Aberto de verdade.** Licença aprovada pela OSI, build verificável, binário assinado pela SignPath Foundation.

## 3. Personas

| Persona | Quem é | O que quer | Dor principal |
|---|---|---|---|
| **P1 Dev solo** (primária) | Desenvolvedor independente que já usa Claude Code, Codex ou Gemini CLI no terminal | Uma equipe de agentes que planeja, codifica e revisa, cada um no melhor modelo, sem trocar de janela | Fragmentação e custo invisível |
| **P2 Automatizador** | Usa n8n, Make ou Zapier; sabe lógica, não quer programar | Descrever uma automação e receber o fluxo pronto, editável | Montar nós à mão é lento |
| **P3 Líder de equipe pequena** | Tech lead ou dono de agência com 2 a 10 pessoas | Bibliotecas de prompts, DESIGN.md e fluxos padronizados e sincronizados entre máquinas | Contexto espalhado, sem controle de gasto |
| **P4 Contribuidor OSS** (secundária) | Dev Rust/TS que quer estender o app | Arquitetura clara, plugins/MCP, build reproduzível | Projetos "abertos" com licença restrita |

Fora do público-alvo no MVP: usuários sem nenhum conhecimento técnico, empresas que exigem SSO/SAML e auditoria corporativa, macOS (planejado depois).

## 4. Objetivos e métricas de sucesso

### 4.1 North Star
**Execuções de workflow ou tarefas de agente concluídas com sucesso por usuário ativo por semana.** Mede valor entregue, não só abertura do app.

### 4.2 KPIs

| KPI | Definição | Meta MVP (90 dias após o lançamento público) |
|---|---|---|
| Ativação | % de instalações que conectam 1 provedor **e** rodam 1 agente com sucesso em até 10 min | ≥ 60% |
| Co-criação no canvas | % dos workflows salvos em que o agente criou ou editou ao menos 1 nó | ≥ 50% |
| Aceite das edições do agente | % dos lotes de edição do agente no canvas mantidos (não desfeitos) pelo usuário | ≥ 70% |
| Equipes multiagente | % de usuários ativos com uma equipe de 2+ provedores diferentes | ≥ 25% |
| Precisão de custo | Diferença entre o custo estimado e o custo real informado pelo provedor, quando disponível | ≤ 10% |
| Retenção W4 | % de usuários ativos na semana 4 após a instalação | ≥ 30% |
| Estabilidade | Sessões sem crash | ≥ 99,5% |
| Comunidade | Contribuidores externos com PR mesclado | ≥ 5 |

**O MVP não tem telemetria** (não há servidor do projeto para receber dados; SRS Q1). Os KPIs são medidos por pesquisa voluntária, por issues e discussões do GitHub e por números locais que o usuário escolher compartilhar; as metas abaixo valem como referência, com o tamanho da amostra sempre informado.

### 4.3 Guardrails (não podem piorar)
- Zero incidente de segredo vazado em log, export ou sincronização.
- Zero acesso de agente fora das pastas permitidas: garantido para as ferramentas do app e para CLIs no Linux (Landlock); no Windows, CLIs rodam com "isolamento parcial" rotulado na tela até o AppContainer (SRS D2).
- Memória ociosa do app ≤ 300 MB, e cada marco no máximo 10 MB acima do anterior (**meta** revista em 2026-12-22, SRS §12.2; era 250 MB).

## 5. Escopo: os módulos

IDs: `PRJ` (estúdio de projetos), `HUB` (provedores), `EST` (estúdio de agentes), `WF` (workflows), `CUS` (custos), `ROT` (rotinas), `BIB` (biblioteca de referências), `SRV` (modo servidor e canais). Critérios de aceite no formato Dado / Quando / Então. Prioridade: **M** = MVP, **P** = pós-MVP.

### 5.0 PRJ: Estúdio de projetos (a tela principal)

**PRJ-01 (M) Projetos.** Como P1, quero criar projetos (de código ou não: um site, uma pesquisa, um conteúdo) e ligar a cada um uma pasta, agentes e referências da biblioteca.
- Um projeto tem nome, pasta no disco, descrição, agentes participantes e referências da biblioteca (BIB-06).
- As permissões de pasta dos agentes (EST-04) já vêm preenchidas com a pasta do projeto.

**PRJ-02 (M) Ver os agentes trabalhando.** Como P1, quero abrir um projeto e ver quais agentes estão trabalhando nele, em quê, e o que já entregaram.
- Para cada agente: estado (livre, trabalhando, esperando aprovação, com erro), tarefa atual, último passo em tempo real, tokens e custo da tarefa.
- Uma linha do tempo do projeto mostra tarefas, arquivos alterados, execuções de workflow e mensagens entre agentes, com filtro por agente.
- Uma visão geral lista todos os projetos com quantos agentes estão ativos em cada um e o que espera o usuário (aprovações, perguntas, erros).

**PRJ-03 (M) Pedir uma solução.** Como P2, quero escrever o que preciso no projeto e deixar o agente coordenador dividir o trabalho entre a equipe (HUB-06).
- O pedido vira tarefas visíveis na linha do tempo; o usuário pode pausar, cancelar ou reatribuir cada uma.

**PRJ-04 (M) Aprovar e revisar.** Pedidos de aprovação (ações destrutivas, EST-04) aparecem numa caixa única por projeto e em notificação; aprovar ou recusar no desktop, no navegador ou no canal de mensagem (SRV-03).

### 5.1 HUB: Hub universal de provedores e modelos

**HUB-01 (M) Conectar por API key.** Como P1, quero colar uma API key de um provedor para usar seus modelos.
- Dado que colei uma chave válida, quando salvo, então o app testa a chave com uma chamada barata, mostra "conectado" e lista os modelos disponíveis.
- A chave nunca fica em texto claro: é cifrada com uma chave mestra guardada no cofre do sistema operacional (Windows Credential Manager, Secret Service no Linux) e nunca aparece em arquivo de texto, log ou export (SRS ADR-08, divergência D1 aceita).
- Chave inválida mostra o erro do provedor em linguagem simples e não salva nada.
- Provedores no MVP: Anthropic, OpenAI, Google Gemini, OpenRouter e qualquer endpoint compatível com a API da OpenAI.

**HUB-02 (M) Usar modelos locais.** Como P1, quero usar Ollama e LM Studio sem configurar nada.
- Dado que o Ollama ou o LM Studio está rodando na porta padrão, quando abro o hub, então o app o detecta e lista os modelos instalados.
- Posso informar host e porta manualmente.
- Modelos locais aparecem com custo R$ 0 no painel de custos.

**HUB-03 (M) Usar o CLI que já tenho logado.** Como P1, quero usar minha assinatura do Claude Code, Codex, OpenCode ou Antigravity (AGY) sem gerar API key.
- Dado que o CLI está instalado e logado, quando abro o hub, então o app mostra o CLI como "detectado" com a versão.
- O app executa o **CLI oficial, sem modificação, como processo filho** (ou via ACP quando o termo do provedor permitir). O app **nunca** lê, copia, guarda, sincroniza ou exporta arquivos ou variáveis de credenciais dos CLIs (ex.: `~/.claude/.credentials.json`, `~/.codex/auth.json`), nem falsifica identidade de cliente ou cabeçalhos. A regra é imposta no núcleo Rust (`05-PARECER-POLITICAS.md`, pergunta 2).
- **Claude por assinatura:** só pelo binário `claude` oficial (modo não interativo com saída JSON); nada de Agent SDK nem adaptador ACP com login claude.ai. O app **não dispara** o login do Claude: mostra como entrar (rodar `claude` no terminal e usar `/login`) e um botão "já entrei, verificar". Com API key da Anthropic, Agent SDK e ACP estão liberados.
- **Codex e Antigravity:** o app pode disparar o login do próprio CLI (fluxos documentados, inclusive device code).
- Ao ligar cada CLI, o app mostra o termo do provedor em uma frase, com link e data de leitura, e avisa que o risco de limitação ou suspensão da conta é do usuário.
- **No MVP o app não instala CLIs:** só detecta o que o usuário instalou e mostra o link do instalador oficial (exigência da SignPath, RNF-OSS-09).
- CLIs no MVP (decisão do Jean, 2026-12-03): **Claude Code, Codex, OpenCode e Antigravity (AGY)**. Os demais ("e etc.": Gemini CLI, Cursor, Copilot, Kimi…) entram por um adaptador ACP genérico, sem código específico, à medida que forem testados.
- Cada CLI só é ligado depois da revisão dos termos do provedor (seção 9).

**HUB-04 (P) Entrar com OAuth.** Como P2, quero conectar Google, GitHub e outros com "Entrar com…".
- Usa OAuth 2.0 com PKCE e redirect para um deep link do app ou loopback local; nada de client secret embutido no binário.
- Tokens no cofre do SO, com renovação automática e botão "desconectar" que revoga no provedor quando a API permitir.
- Cada integração OAuth só entra depois de conferirmos os termos e a verificação de app exigida pelo provedor.

**HUB-05 (M) Trocar de modelo por agente e por tarefa.** Como P1, quero escolher modelo e nível de raciocínio por agente e trocar a qualquer momento.
- A troca vale a partir da próxima mensagem; o histórico continua.
- O catálogo de modelos (nome, janela de contexto, preço por token) vem de um arquivo de catálogo versionado e atualizável sem nova versão do app.
- O catálogo também traz, por provedor e por caso de uso (desktop, servidor 24/7, canal de mensagem), o estado dos termos (permitido, incerto, bloqueado), a fonte e a data; o app aplica os bloqueios e mostra os avisos sem precisar de nova versão.

**HUB-06 (M) Montar uma equipe multiagente.** Como P1, quero montar uma equipe com papéis em provedores diferentes (ex.: arquiteto num modelo, programador noutro, revisor num terceiro).
- Dado uma equipe com 3 agentes de 3 provedores, quando envio uma tarefa ao coordenador, então ele delega, cada agente responde no seu modelo e o resultado volta consolidado.
- Cada passo mostra qual agente e qual modelo agiu, os tokens e o custo.
- Se um provedor cair, o passo falha com mensagem clara e a equipe oferece "tentar de novo" ou "trocar o modelo deste agente".
- Limite configurável de agentes rodando ao mesmo tempo por assinatura de CLI (padrão 2, escolha do produto); acima dele, os pedidos esperam na fila e a tela mostra quantos estão rodando e o limite.
- Um CLI de assinatura entra na equipe como **agente** que executa a tarefa, nunca como endpoint de modelo para outro agente (termos do Antigravity, cláusula 6(b)).

### 5.2 EST: Estúdio de criação e personalização de agentes

**EST-01 (M) Identidade.** Como P1, quero dar ícone, nome, descrição e papel ao agente.
- Ícone por emoji, upload de imagem ou avatar gerado; papel é texto livre com sugestões (arquiteto, programador, revisor…).

**EST-02 (M) Instruções e system prompt.** Como P1, quero editar regras e instruções persistentes de cada agente.
- Editor em Markdown com pré-visualização; o texto é guardado como arquivo (`AGENTS.md` da pasta do agente) para poder ser versionado e lido por CLIs.
- Mostra quantos tokens as instruções ocupam na janela do modelo escolhido.

**EST-03 (M) Memória isolada por agente.** Como P1, quero que cada agente tenha suas memórias, sem misturar com as de outro.
- O agente salva, busca, corrige e apaga memórias; o usuário vê, edita e apaga todas numa tela.
- Um agente não lê a memória de outro, a não ser por uma biblioteca compartilhada explícita (BIB).
- Memórias marcadas como "essenciais" entram sempre no contexto; as demais entram por busca. O limite de cada uma aparece na tela.

**EST-04 (M) Permissões de pastas e arquivos.** Como P1, quero escolher exatamente quais pastas o agente lê e quais ele edita.
- Permissões separadas: ler, escrever, executar comandos.
- A checagem acontece no núcleo Rust, não na interface: um pedido do agente fora da lista é negado e registrado, mesmo que a interface esteja comprometida.
- Por padrão, um agente novo só enxerga a própria pasta de trabalho.
- Ações destrutivas (apagar, sobrescrever fora da pasta do agente, rodar comando de rede) podem exigir confirmação, configurável por agente.

**EST-05 (M) Servidores MCP.** Como P1, quero ligar servidores MCP (locais por stdio e remotos por HTTP) a cada agente.
- Cadastro único de servidores MCP; cada agente escolhe quais usa.
- O app inicia, para e reinicia servidores locais e mostra o status e o log de cada um.
- Segredos dos servidores (headers, env) ficam no cofre do SO.

**EST-06 (P) Skills.** Como P1, quero criar e ligar skills (procedimentos reutilizáveis em Markdown, com scripts opcionais) a agentes.
- Uma skill é uma pasta com `SKILL.md`; o agente carrega a skill sob demanda, não sempre.
- Skills podem ser exportadas e importadas como arquivo.

**EST-07 (P) Criar agente por conversa.** Como P2, quero descrever o agente que preciso e receber o rascunho preenchido para revisar antes de salvar.

### 5.3 WF: Workflow Builder interativo com co-criação por IA

**WF-01 (M) Canvas de nós.** Como P2, quero montar automações arrastando nós.
- Tipos de nó no MVP: gatilho manual, gatilho cron, gatilho webhook, agente (prompt + agente escolhido), chamada de ferramenta MCP, condição (if), laço (para cada item), transformação (template/JSONPath), HTTP, ler/escrever arquivo, saída/notificação.
- Conexões tipadas: o app impede ligar saída e entrada incompatíveis e explica o motivo.
- Zoom, minimapa, seleção múltipla, copiar/colar, desfazer/refazer, auto-organizar.
- **Meta de desempenho:** canvas com 300 nós e 400 conexões rolando e arrastando a 60 fps numa máquina de referência definida no SRS.

**WF-02 (M) O agente lê e edita o canvas (diferencial).** Como P2, quero pedir em português "quando chegar um e-mail com anexo PDF, resuma e salve na pasta X" e ver o agente montar o fluxo na tela.
- O agente escolhido recebe ferramentas para **ler** o fluxo, **criar**, **conectar**, **alterar** e **remover** nós, e **validar** o fluxo.
- As edições do agente aparecem em tempo real, destacadas, como um lote; o usuário aceita, desfaz o lote inteiro com um clique ou pede ajuste.
- As ferramentas do agente obedecem às mesmas regras de validação da interface; uma edição inválida volta ao agente com o erro para ele corrigir.
- Se o usuário e o agente editam o mesmo nó ao mesmo tempo, a edição do usuário vence e o agente é avisado.
- O agente não executa o fluxo sozinho: todo pedido de execução vindo do agente abre uma aprovação do usuário (SRS D8).

**WF-03 (M) Executar e depurar.** Como P2, quero rodar o fluxo e ver o que entrou e saiu de cada nó.
- Cada nó mostra status (aguardando, rodando, ok, erro), duração, entrada, saída, tokens e custo.
- Posso rodar a partir de um nó com os dados da última execução.
- Erros mostram a causa e o nó; o agente pode ser chamado para "explicar e corrigir este erro".

**WF-04 (M) Versões.** Como P3, quero salvar versões do fluxo e voltar a uma anterior.
- Cada fluxo é um arquivo JSON legível, com versão do esquema, guardado na biblioteca (BIB) e exportável.

**WF-05 (P) Templates.** Como P2, quero começar de um template e importar/exportar fluxos.

**WF-06 (P) Sub-fluxos e nós de equipe.** Um nó pode chamar outro fluxo ou uma equipe multiagente inteira (HUB-06).

### 5.4 CUS: Monitoramento de custos, tokens e quotas

**CUS-01 (M) Registro de uso.** Todo pedido a um modelo registra provedor, modelo, agente, workflow, tokens de entrada, saída, cache e raciocínio, e duração.
- O registro é local; sobe para a VPS só se o usuário ligar a sincronização.

**CUS-02 (M) Custo estimado.** Como P1, quero ver quanto gastei por dia, provedor, modelo, agente e workflow.
- O custo usa a tabela de preços do catálogo (HUB-05) com a data da tabela visível.
- Uso por assinatura (CLI logado) aparece em tokens e, quando o próprio CLI informar, em "% da cota"; senão "não disponível". Nunca inventa valor em dinheiro (SRS D5).
- Moeda configurável (BRL, USD), com a cotação e a data da cotação visíveis. *(M1 mostra só USD; BRL com cotação fica para depois do M1, porque exige um serviço externo de câmbio. Decisão de 2026-12-17.)*

**CUS-03 (M) Orçamentos e alertas.** Como P3, quero definir um limite de gasto por agente, workflow ou mês e ser avisado.
- Avisos em 80% e 100%; ao chegar a 100%, pausar ou só avisar, por escolha do usuário.
- Ao bater na cota de um provedor, o app nunca troca de conta para continuar.

**CUS-04 (P) Uso real e cota do provedor.** Quando o provedor tiver API de uso, saldo ou limites, o painel mostra o valor real ao lado do estimado e a cota restante. Cada integração lista de onde vem o dado; sem fonte oficial, o painel diz "não disponível" em vez de estimar.

### 5.5 ROT: Central de rotinas e agendamentos

**ROT-01 (M) Rotina por cron.** Como P1, quero que um agente ou workflow rode num horário (ex.: todo dia às 8h).
- Editor de cron com texto legível ("toda segunda às 9h") e fuso horário do usuário.
- Histórico de execuções com status, duração, custo e saída.

**ROT-02 (M) Evento de arquivo.** Rodar quando um arquivo for criado ou alterado numa pasta permitida, com filtro por padrão de nome e controle de rajada (debounce).

**ROT-03 (M) Webhook.** Rodar quando uma URL receber um POST assinado, com token por rotina. No desktop, só em `127.0.0.1` (serviços externos precisam de túnel do usuário); no modo servidor, pela URL da VPS. Rotinas disparadas por webhook nunca usam assinatura de CLI, só API key ou modelo local (SRS D7, D11).

**ROT-04 (M) Rotinas 24/7.** Rotinas de uma instância no modo servidor (SRV-01) rodam com o computador do usuário desligado, com o mesmo editor, histórico e controles.
- Uma rotina roda na instância onde foi criada, com os arquivos, CLIs e credenciais daquela máquina; o app nunca move credenciais sozinho de uma instância para outra.
- **No modo servidor, rotinas usam API key por padrão.** Assinatura de Claude ou Codex só entra por escolha explícita, depois do aviso "este provedor recomenda API key para automação" e da opção de trocar. O Antigravity permite uso headless e não precisa do aviso (`05-PARECER-POLITICAS.md`, pergunta 2).

**ROT-05 (M) Controle.** Pausar, retomar, rodar agora, ver próxima execução; falhas repetidas pausam a rotina e avisam.

### 5.6 BIB: Biblioteca de referências

Propósito: guardar referências reutilizáveis (design systems em `DESIGN.md`, prompts, scripts, templates de workflow e de documentos) para **adaptar a projetos novos**. Exemplo do Jean: um `DESIGN.md` tem animações ótimas, outro tem a paleta de cores desejada; o usuário quer combinar "as animações daquele com as cores deste" no site novo, e o agente deve achar e usar essas partes sem o usuário colar nada.

**BIB-01 (M) Pastas e tipos.** Como P1, quero organizar design systems, prompts, scripts e templates em pastas, com visualização própria de cada tipo.
- A biblioteca é uma pasta comum no disco (o usuário pode abrir no editor ou no Obsidian).
- Tipos no MVP: design system (`DESIGN.md` e tokens), prompt, script, template de workflow, documento modelo (ex.: `PRD.md`).
- Cada item tem nome, tags, descrição curta e origem (ex.: o site de onde o design system foi extraído).
- Um design system mostra uma pré-visualização das cores, tipografia e, quando houver, das animações descritas.

**BIB-06 (M) Combinar referências num projeto.** Como P1, quero escolher partes de várias referências (ex.: "animações" do design system A e "cores" do B) e ligá-las a um projeto (PRJ-01).
- O usuário marca seções de um `DESIGN.md` (cores, tipografia, espaçamento, animações, componentes) e o projeto guarda a combinação como referências, sem copiar os arquivos.
- O agente do projeto recebe a combinação como contexto e cita de qual referência veio cada decisão.
- O agente pode gerar o `DESIGN.md` do projeto a partir da combinação; o resultado é um arquivo novo no projeto, e a biblioteca fica intacta.
- Se uma referência mudar depois, o projeto avisa e o usuário escolhe atualizar ou manter.

**BIB-07 (M) Salvar na biblioteca.** Como P1, quero salvar na biblioteca um arquivo de um projeto (ou pedir ao agente que salve) para reaproveitar depois, com tags e descrição sugeridas pelo agente.

**BIB-02 (M) Versões.** Cada arquivo tem histórico; posso comparar duas versões e restaurar uma. Agentes que editam um arquivo geram uma versão com o nome do agente.

**BIB-03 (M) Agentes consultam a biblioteca.** O agente busca por texto e por significado (índice semântico local) e cita o arquivo usado.
- O índice é local; embeddings por modelo local ou por provedor escolhido, com o custo registrado em CUS.
- O usuário define quais partes da biblioteca cada agente pode ler (mesma regra de EST-04).

**BIB-04 (M) Referência em conversa e em nó.** Posso mencionar um arquivo (`@DESIGN.md`) numa mensagem ou num nó de workflow e o conteúdo entra no contexto.

**BIB-05 (P) Sincronização.** A biblioteca sincroniza entre o desktop e a instância da VPS do mesmo usuário, com resolução de conflito visível.

### 5.7 SRV: Modo servidor na VPS e canais de mensagem

**SRV-01 (M) Rodar na VPS 24/7.** Como P1, quero instalar o Optimuslyss na minha VPS (Docker) e acessá-lo pelo navegador, para os agentes trabalharem com meu computador desligado.
- O mesmo núcleo do desktop roda sem janela (headless) e serve a mesma interface web.
- Instalação documentada com um `docker compose up`, HTTPS e um usuário administrador criado na primeira abertura.
- Login obrigatório na interface web (senha forte + segundo fator); nenhuma porta de administração aberta sem autenticação.
- Segredos cifrados em repouso na VPS (não há cofre do SO num servidor sem interface); a chave mestra fica fora do banco.
- CLIs (HUB-03) podem ser instalados pelo usuário e logados na VPS pelo fluxo de login de cada CLI (ex.: device code); nunca copiando o login do desktop. Mesmo padrão de API key do ROT-04.

**SRV-02 (M) Desktop conectado à VPS.** Como P1, quero abrir no desktop a instância da VPS e alternar entre "este computador" e "minha VPS", vendo projetos e agentes de cada uma.

**SRV-03 (M) Telegram.** Como P1, quero conversar com meus agentes pelo Telegram: pedir tarefas, receber resultados e aprovar ações (PRJ-04).
- Conexão por um bot do próprio usuário (token do BotFather), guardado como segredo.
- Só os usuários do Telegram de uma lista de permitidos falam com os agentes, identificados pelo **ID numérico** (não pelo @nome, que muda); qualquer outro recebe recusa e o caso fica registrado.
- A lista só aceita contas do dono da instância. Se o dono liberar outra pessoa, os agentes que ela aciona rodam só com API key, nunca com assinatura de CLI.
- Cada conversa ou grupo fica ligado a um agente ou projeto; arquivos e imagens enviados vão para a pasta do projeto.
- Aprovações de ações destrutivas aparecem com botões e expiram.
- Respeita os limites do Telegram: no máximo 1 mensagem por segundo por conversa (com fila) e arquivos até 20 MB pela API comum, com aviso; no modo servidor, opção de usar o servidor local da Bot API para arquivos maiores.
- O app traz um modelo curto de política de privacidade do bot, que o usuário liga ao bot pelo BotFather.
- A configuração avisa que o canal não tem criptografia de ponta a ponta; mensagens que parecem senhas ou chaves são recusadas e apagadas.
- Mensagens do Telegram nunca são usadas para treinar ou ajustar modelos.

**SRV-04 (bloqueado por política) WhatsApp.** Fora do roadmap enquanto a cláusula 4.7 ("AI Providers") dos termos do WhatsApp Business restringir assistentes de IA de uso geral. Volta a ser avaliado se: (1) a Meta publicar exceção para uso pessoal, (2) a suspensão da cláusula pelo CADE no Brasil virar decisão final, ou (3) o projeto obtiver resposta escrita da Meta. Se voltar: só pela Cloud API oficial, desligado por padrão, "experimental, por sua conta e risco", com app, portfólio e segundo número do próprio usuário, só respondendo dentro da janela de 24 h, com aviso da cláusula e do custo. **Nunca** bibliotecas não oficiais (Baileys, whatsapp-web.js), nem como plugin da comunidade (`05-PARECER-POLITICAS.md`, pergunta 3).

## 6. Priorização (RICE)

Escala: Reach = % estimado dos usuários ativos que usam no trimestre; Impact 0,25 a 3; Confidence 50 a 100%; Effort em pessoa-semanas (estimativa do GPM, a refinar com o Arquiteto). Score = R × I × C / E.

| Item | Reach | Impact | Confidence | Effort | RICE | Fase |
|---|---|---|---|---|---|---|
| HUB-01 API key + HUB-02 locais | 90 | 3 | 100% | 3 | 90,0 | MVP |
| EST-01..04 agente com permissões | 90 | 2 | 90% | 4 | 40,5 | MVP |
| CUS-01/02 uso e custo estimado | 80 | 1 | 90% | 2 | 36,0 | MVP |
| PRJ-01..04 estúdio de projetos | 90 | 2 | 80% | 4 | 36,0 | MVP |
| BIB-01/02/04/07 biblioteca de referências | 70 | 2 | 80% | 2 | 56,0 | MVP |
| BIB-06 combinar referências num projeto | 60 | 2 | 70% | 3 | 28,0 | MVP |
| WF-02 agente edita o canvas | 60 | 3 | 70% | 5 | 25,2 | MVP |
| SRV-01/02 modo servidor na VPS | 50 | 3 | 70% | 5 | 21,0 | MVP |
| SRV-03 Telegram | 40 | 2 | 80% | 2 | 32,0 | MVP |
| WF-01/03/04 canvas e execução | 60 | 2 | 80% | 6 | 16,0 | MVP |
| HUB-03 CLIs logados | 70 | 2 | 60% | 4 | 21,0 | MVP |
| ROT-01/02/03/05 rotinas locais | 50 | 2 | 80% | 3 | 26,7 | MVP |
| HUB-06 equipe multiagente | 50 | 2 | 70% | 4 | 17,5 | MVP |
| EST-05 MCP | 50 | 2 | 80% | 3 | 26,7 | MVP |
| CUS-03 orçamentos | 40 | 1 | 80% | 1 | 32,0 | MVP |
| BIB-03 busca semântica | 40 | 2 | 60% | 3 | 16,0 | MVP |
| EST-06 skills | 30 | 1 | 80% | 2 | 12,0 | Pós |
| CUS-04 uso real do provedor | 40 | 1 | 50% | 3 | 6,7 | Pós |
| HUB-04 OAuth | 30 | 1 | 50% | 4 | 3,8 | Pós |
| ROT-04 rotinas 24/7 (vem com o SRV-01) | 40 | 2 | 70% | 1 | 56,0 | MVP |
| SRV-04 WhatsApp oficial | 30 | 1 | 50% | 3 | 5,0 | Bloqueado |
| BIB-05 sync desktop ↔ VPS | 20 | 1 | 60% | 5 | 2,4 | Pós |
| Interface web na Cloudflare Pages | 10 | 0,5 | 50% | 2 | 1,3 | Pós |

Leitura: o WF-02 tem RICE médio mas é o diferencial do produto, então entra no MVP mesmo com esforço alto. O modo servidor entra no MVP porque o Jean quer os agentes 24/7 e porque reaproveita o mesmo núcleo; por isso a interface precisa ser web desde o começo. A interface hospedada na Cloudflare perde importância: no modo servidor, a própria VPS serve a interface. OAuth, WhatsApp e sincronização ficam depois.

## 7. Requisitos não funcionais

### 7.1 Segurança
- **RNF-SEG-01** Segredos no cofre do SO (desktop) ou cifrados em repouso com chave mestra fora do banco (modo servidor); nunca em texto claro em banco, arquivo de configuração, log, export, telemetria ou mensagem de canal.
- **RNF-SEG-07** Modo servidor: nenhuma rota sem autenticação além do login e dos webhooks assinados; limite de tentativas no login; canais de mensagem só aceitam remetentes da lista de permitidos; mensagens de canal são dados não confiáveis (RNF-SEG-04) e não concedem permissões.
- **RNF-SEG-02** Toda checagem de permissão (arquivo, comando, rede, MCP) no núcleo Rust; a webview é tratada como não confiável. Comandos IPC com allowlist (capabilities do Tauri v2) e validação de argumentos.
- **RNF-SEG-03** Content Security Policy restrita na webview; sem carregar código remoto.
- **RNF-SEG-04** Saídas de ferramentas, páginas web e arquivos lidos pelo agente são dados não confiáveis: a arquitetura deve reduzir injeção de prompt (ex.: rotular origem, nunca dar permissão nova por conteúdo lido).
- **RNF-SEG-05** Registro de auditoria local de ações de agente (arquivo escrito, comando rodado, nó do canvas alterado).
- **RNF-SEG-06** Atualizações assinadas e verificadas antes de instalar.

### 7.2 Desempenho (metas a confirmar no SRS)
- Metas detalhadas e máquina de referência no SRS §12. Resumo: abertura a frio ≤ 2 s (p95); memória ociosa ≤ 300 MB somando núcleo e webview, **sem** processos de CLI e MCP (mostrados à parte); instalador NSIS, `.deb` e `.rpm` ≤ 30 MB; AppImage maior (embute GTK e WebKitGTK, medir no spike S-02) (SRS D3, D4).
- Canvas: ver WF-01.
- Streaming da resposta do modelo na tela com atraso ≤ 100 ms sobre o recebido do provedor.

### 7.3 Confiabilidade e dados
- Filas e execuções sobrevivem a crash e reinício (persistência transacional).
- Migrações de banco nunca perdem dados; o app faz backup antes de migrar.
- Funciona offline com modelos locais.

### 7.4 Privacidade e LGPD
- Sem telemetria no MVP. Se um dia existir, desligada por padrão, opt-in, com a lista do que é enviado e botão para desligar. As únicas saídas de rede do app são as escolhidas pelo usuário (provedores, Telegram) e a busca do catálogo e das atualizações nas releases públicas do GitHub, declarada na política e desligável.
- Política de privacidade exibida no instalador (exigência da SignPath, ver 7.6).
- Exportar e apagar todos os dados de uma instância (desktop ou VPS).
- O projeto não mantém servidor central: não há conta nossa nem dado do usuário em servidor do projeto. Telemetria opt-in, se existir, vai para um destino documentado.

### 7.5 Plataformas, idioma e acessibilidade
- Windows 10 22H2+ x64 e Linux x64 (AppImage, .deb e .rpm; Ubuntu 22.04+, Debian 12+, Fedora 40+, WebKitGTK ≥ 2.42) no MVP; macOS depois.
- Interface em português do Brasil e inglês desde o início.
- Navegação por teclado e leitor de tela nas telas principais; o canvas tem alternativa em lista para leitor de tela.

### 7.6 Licença, open source e SignPath Foundation
Requisitos lidos em <https://signpath.org/terms> em 2026-12-03 (só a seção "Code of conduct" está marcada como rascunho; a página não tem data nem versão, então reconferir antes de pedir). Detalhes em `05-PARECER-POLITICAS.md`, pergunta 5.
- **RNF-OSS-01** Licença aprovada pela OSI, **sem licença dupla comercial** em nenhum componente, e nenhum componente proprietário no pacote assinado.
- **RNF-OSS-02** **Sala limpa em relação ao OpenBot:** o OpenBot é PolyForm Noncommercial. Podemos estudar ideias e desenho; não podemos copiar, traduzir nem adaptar código, textos, ícones ou testes dele. Toda PR declara que não contém material do OpenBot; contribuições usam **DCO** (`Signed-off-by` em cada commit, verificado no CI). A cópia de referência do OpenBot fica **fora** da pasta do projeto e das permissões dos agentes que implementam; prompts e textos de interface são escritos do zero; o SRS cita a seção da `00` de onde veio cada ideia aproveitada.
- **RNF-OSS-03** Binários gerados por build automatizado a partir do repositório público (scripts de build e CI fazem parte do código verificado). Nome e versão do produto iguais em todos os artefatos.
- **RNF-OSS-04** MFA obrigatório para todos os membros no GitHub e na SignPath; papéis de autor, revisor e aprovador definidos; toda PR de fora revisada; cada release aprovada manualmente para assinatura.
- **RNF-OSS-05** Página "Code signing policy" no site e nas releases, com a frase de atribuição exigida, os membros e seus papéis, e a política de privacidade.
- **RNF-OSS-06** Sem coleta de dados para sistemas não escolhidos pelo usuário sem aviso, política exibida na instalação e opção de desligar; sem alterar configuração do sistema sem aviso; com desinstalador.
- **RNF-OSS-07** O projeto precisa já estar publicado na forma que será assinada e ativamente mantido antes do pedido: a primeira release sai **sem assinatura** e o pedido à SignPath vem depois.
- **RNF-OSS-08** Dependências auditadas por licença no CI (`cargo-deny` no Rust e um verificador no npm); bloquear PolyForm, BUSL, SSPL, "Commons Clause" e pacotes sem licença.
- **RNF-OSS-09** O pacote assinado não inclui nenhum CLI de provedor; CLIs proprietários (Claude Code, Antigravity) nunca são distribuídos pelo projeto.
- **RNF-OSS-10** Ícones, fontes e outros ativos só com licença OSI ou domínio público (ex.: Lucide/ISC, fontes OFL-1.1); nenhum CC-BY; logos de provedores só depois de conferir a marca.
- **RNF-OSS-11** WebView2 no Windows: usar o runtime do sistema ou o instalador oficial baixado, nunca embutir o instalador offline; confirmar com a SignPath.
- **RNF-OSS-12** Imagem Docker do modo servidor assinada com Sigstore/cosign e com checksums publicados (a SignPath não cobre contêineres).
- Não confirmado: se a SignPath cobre Linux além de Windows (a página só cita MSI e DLL). No Linux, o plano é publicar checksums e assinatura GPG/Sigstore das releases.

## 8. Fora de escopo do MVP
macOS; app mobile (o celular entra pelo Telegram e pelo navegador); SSO/SAML; qualquer recurso pago, plano, conta central ou revenda de tokens (o projeto é gratuito e sem modelo de negócio); instância na VPS acessando arquivos do desktop; edição colaborativa do mesmo canvas por várias pessoas; vários usuários na mesma instância; Computer Use (controle da tela).

## 9. Riscos e dependências

| Risco | Impacto | Mitigação | Dono |
|---|---|---|---|
| Copiar código do OpenBot por engano invalida a licença e a SignPath | Alto | Sala limpa (RNF-OSS-02); cópia de referência fora da pasta do projeto e do alcance dos agentes; DCO; revisão de PR | GPM + QA |
| Termos dos provedores proíbem usar a assinatura (login do CLI) fora do app oficial | Alto | Só executar o CLI oficial como processo filho; nunca reusar tokens; revisar termos de cada provedor antes de ligar | Trust & Policy |
| OAuth do Google exige verificação de app para escopos sensíveis | Médio | OAuth só pós-MVP; começar por API key | Trust & Policy |
| CLIs de terceiros mudam formato sem aviso | Médio | Preferir ACP; testes de contrato por versão do CLI; lista de versões bloqueadas | Arquiteto |
| Canvas pesado na webview do Linux (WebKitGTK) com desempenho pior que no Windows (WebView2) | Médio | Protótipo de desempenho na M1 antes de fechar a biblioteca de canvas | Frontend |
| Injeção de prompt via arquivo ou ferramenta leva o agente a sair das permissões | Alto | Checagem no Rust; confirmação de ações destrutivas; auditoria | QA & Security |
| SignPath recusa o projeto (aceite é discricionário) | Médio | Cumprir 7.6 desde o primeiro commit; plano B: publicar sem assinatura com checksums | GPM |
| Escopo grande para um dev só | Alto | MVP cortado (seção 6), marcos pequenos no roadmap | GPM |
| Instância na VPS exposta na internet com agentes que rodam comandos | Alto | RNF-SEG-07; HTTPS e segundo fator obrigatórios; padrão de permissões restrito; guia de hardening | Arquiteto + QA & Security |
| WhatsApp: cláusula 4.7 ("AI Providers") da Meta restringe assistentes de IA; suspensa pelo CADE no Brasil, mas o caso segue; cobrança de mensagens de atendimento acima de 1.000/mês desde 1º/10/2026; exige segundo número | Alto | SRV-04 bloqueado por política; Telegram no MVP | Trust & Policy |
| Termos da Anthropic proíbem "automated or non-human means" com assinatura, exceto via API key; uso 24/7, rotinas e Telegram com assinatura ficam incertos | Alto | API key por padrão no modo servidor (ROT-04, SRV-01); Claude por assinatura só pelo binário oficial; avisos por provedor; estado dos termos no catálogo (HUB-05) | Trust & Policy |

## 10. Decisões (Jean, 2026-12-03)

1. **Licença: Apache-2.0.**
2. **Negócio: nenhum.** O app é totalmente gratuito, sem plano pago, sem margem e sem serviço hospedado pelo projeto. A VPS é sempre do próprio usuário.
3. **CLIs do MVP:** Claude Code, Codex, OpenCode e Antigravity (AGY); demais pelo adaptador ACP genérico.
4. **Repositório:** https://github.com/optimuslyss/optimuslyss (público, criado em 2026-12-03 em `77mdias` e transferido para a organização `optimuslyss` em 2026-12-16; a org exige autenticação em dois fatores). MFA ativo na conta do GitHub, confirmado pelo Jean em 2026-12-03 (RNF-OSS-04; na SignPath, ativar ao criar a conta lá).
5. **Canais:** só Telegram. WhatsApp **bloqueado por política** (SRV-04), confirmado pelo Jean em 2026-12-03.
6. **Termos dos provedores** (parecer de 2026-12-03, `05-PARECER-POLITICAS.md`, sem revisão de advogado): aplicados em HUB-03, HUB-05, HUB-06, CUS-03, ROT-04, SRV-01, SRV-03 e 7.6.
7. **Mobile:** sem app por enquanto.
8. **Divergências do SRS (§16), decididas pelo GPM em 2026-12-03:** D1, D3, D4, D5, D6, D7, D8, D9, D10 e D11 aceitas como o SRS propõe e já refletidas neste PRD. D2 segue a recomendação do SRS (Windows com "isolamento parcial" rotulado e confirmação extra; AppContainer pós-MVP).
9. **Perguntas do SRS (§17) com a recomendação do Arquiteto adotada como padrão:** Q1 sem telemetria no MVP; Q2 webhook nunca usa assinatura; Q3 ver D2; Q4 sim; Q5 permitir com aceite, bloquear só com hash divergente; Q6 distribuições da 7.5; Q7 catálogo e atualizações nas releases do GitHub não contam como servidor do projeto. O Jean pode mudar qualquer uma.

## 11. Glossário
- **ACP (Agent Client Protocol):** protocolo aberto para um app conversar com agentes de código (CLIs) de forma padronizada.
- **MCP (Model Context Protocol):** protocolo aberto para dar ferramentas e dados a modelos de IA.
- **Cofre do SO:** armazenamento de senhas do sistema (Credential Manager no Windows, Secret Service/libsecret no Linux).
- **RICE:** Reach × Impact × Confidence ÷ Effort, para priorizar.
- **Sala limpa:** desenvolver sem acesso ao código de terceiros que não pode ser copiado, só a descrições de ideias.
