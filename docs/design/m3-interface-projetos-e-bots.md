# Design do M3: temas, bots e os modos Projetos e Bots

| Campo | Valor |
|---|---|
| Status | Aprovado pelo Jean em 2026-12-26 |
| Data | 2026-12-26 |
| Dono | Atlas |
| Base | `01-PRD.md` (PRJ-01 a PRJ-04, HUB-06), `design/m1-primeiro-agente.md` (§11 tokens), `design/m2-estudio-de-agentes.md` (§6.3 avatares), `arquitetura/m3-plano.md` (§9), `seguranca/ameacas-m2.md` (A-02, A-05, A-06) |
| Muda | `m3-plano.md` §9.1 e §9.2 (de quem é a pasta de trabalho) e Q8 dentro de projeto (§6.4 daqui) |

Referência de organização: a Orca (MIT), estudada pela captura e pela documentação públicas. Serve para a estrutura da tela; marca, ícones e código são nossos. Não contém material do OpenBot.

## 1. O que o Jean pediu

1. Interface mais bonita, com temas claros e escuros à escolha.
2. Bots mais suaves: geometrias 3D simétricas e assimétricas no lugar das pelúcias.
3. Dois modos de organizar o trabalho:
   - **Projetos:** pasta ou repositório, com várias sessões em worktrees, usando direto um modelo conectado, sem precisar de bot.
   - **Bots:** grupos de bots ou um bot sozinho, em conversa que trabalha onde ele quiser, inclusive dentro de um projeto.
4. Numa sessão de projeto: **conversa + arquivos alterados com diff**.
5. **O agente faz commit no worktree**, com o `git` normal, sem ferramenta especial.
6. **Worktree finalizado vira Pull Request para a `main`.**

**Fora deste desenho:** terminal, editor de código, navegador embutido, abas e painéis divididos, comentários em linha do diff, revisão e merge do PR dentro do app, app mobile.

**Seria um fracasso se:** uma sessão alterasse arquivos de outro worktree; o app apagasse trabalho não salvo; a aba Projetos aparecesse na `main` sem o núcleo por trás; a memória passasse da meta do SRS §12.2 (300 MB, no máximo 10 MB a mais no marco).

## 2. Abordagens

**De quem é a pasta de trabalho**

| | Como é | Troca | |
|---|---|---|---|
| A | A pasta é do bot (`m3-plano` §9.1 como está) | Menos código, mas a permissão vale para o bot inteiro: uma sessão mexe no worktree de outra | recusada |
| **B** | **A pasta é da sessão** | Mexe nas permissões do núcleo e exige revisão de segurança; isola cada worktree e serve aos dois modos | **escolhida pelo Jean em 2026-12-26** |

**Como o agente faz commit num worktree** (testado em 2026-12-26 num repositório descartável, com `bwrap`)

| | Como é | Resultado do teste | |
|---|---|---|---|
| 1 | `git worktree`, com partes do `.git` do projeto graváveis | Commit passa, mas com erro de `packed-refs.lock` a cada vez; o rebase deixa o repositório preso num `cherry-pick`; apagar branch falha. O agente ainda consegue mover a `main` | recusada |
| 2 | `git worktree`, com o `.git` inteiro gravável | Não testada: um comando do agente poderia apagar o histórico de todos os branches ou plantar um programa na configuração | recusada |
| **3** | **Clone leve por sessão** (`git clone --shared`), e o app leva os commits ao projeto | Commit, amend, stash, merge, rebase e apagar branch sem erro; hook do projeto roda; `main`, configuração e objetos do projeto ficam fora do alcance | **escolhida (Atlas)** |

A tela continua dizendo "worktree": é uma pasta própria com branch próprio. A diferença é que ela não aparece em `git worktree list`.

**Como desenhar os bots:** 3D ao vivo (gasta memória e GPU em cada lista), imagens geradas por IA (difícil manter 16 iguais em luz e material) ou **imagens renderizadas no Blender por script** (peso igual ao de hoje, reproduzível, autoria nossa). Escolha do Atlas: Blender.

## 3. Entregas

| | Entrega | Depende de | Vai para a `main` |
|---|---|---|---|
| 1a | Temas e refino visual | nada | assim que passar |
| 1b | Os 16 sólidos | nada | assim que passar |
| 2 | Modos Projetos e Bots e painel de alterações, com dados simulados | 1a | **só junto da 3** |
| 3 | Núcleo: projetos, sessões e worktrees (substitui a fatia (j)) | PRs #80 e #81 | depois da revisão de segurança |
| 4 | Grupos na tela | fatia (t) do M3 | com a (t) |

Um PR por entrega. Os PRs #80 e #81 mexem em `SettingsPage.tsx`, `MessageView.tsx`, `ModelPicker.tsx` e nos textos; a 1a entra depois deles ou faz rebase.

## 4. Entrega 1: aparência

### 4.1 Temas

| Tema | Tipo | Caráter |
|---|---|---|
| **Névoa** | claro | cinza frio, destaque petróleo (o claro de hoje) |
| **Papel** | claro | neutro quente, destaque azul-tinta |
| **Grafite** | escuro | cinza azulado, destaque petróleo claro (o escuro de hoje) |
| **Carbono** | escuro | quase preto, sem matiz, destaque gelo |
| **Noite** | escuro | azul-marinho, destaque azul-céu |

- Em Configurações → Aparência: **Sistema / Claro / Escuro**, e abaixo o tema claro e o tema escuro preferidos. "Sistema" alterna entre os dois.
- Cada opção é um cartão com uma miniatura da interface pintada com os tokens daquele tema. É um grupo de rádio, navegável por teclado, com o nome sempre visível.
- `Prefs.theme` continua igual e ganha `lightTheme` (padrão `nevoa`) e `darkTheme` (padrão `grafite`). Quem já usa o app não percebe mudança. Valor desconhecido volta ao padrão.
- O tema vira `data-theme` no `<html>`; a classe `dark` continua. `public/theme.js` aplica a mesma regra antes da primeira pintura.

Tokens novos (OKLCH; Névoa e Grafite ficam como estão em `index.css`):

| Token | Papel | Carbono | Noite |
|---|---|---|---|
| `--background` | `0.978 0.006 85` | `0.145 0 0` | `0.2 0.028 268` |
| `--surface` | `0.995 0.003 85` | `0.185 0 0` | `0.235 0.032 268` |
| `--surface-sunken` | `0.95 0.009 85` | `0.115 0 0` | `0.17 0.026 268` |
| `--border` | `0.9 0.01 85` | `0.26 0 0` | `0.32 0.035 268` |
| `--border-strong` | `0.61 0.014 75` | `0.5 0 0` | `0.55 0.035 268` |
| `--foreground` | `0.25 0.012 60` | `0.95 0 0` | `0.93 0.012 265` |
| `--muted-foreground` | `0.47 0.016 65` | `0.71 0 0` | `0.74 0.028 265` |
| `--primary` | `0.47 0.13 262` | `0.9 0.025 230` | `0.78 0.1 245` |
| `--primary-foreground` | `0.99 0 0` | `0.17 0 0` | `0.18 0.028 268` |
| `--accent-soft` | `0.94 0.025 262` | `0.27 0.012 230` | `0.31 0.06 260` |
| `--ring` | `0.54 0.15 262` | `0.8 0.05 230` | `0.73 0.12 245` |
| `--success` / `-soft` | `0.46 0.1 155` / `0.95 0.03 155` | `0.78 0.13 155` / `0.24 0.04 155` | `0.79 0.12 160` / `0.28 0.045 165` |
| `--warning` / `-soft` | `0.49 0.1 65` / `0.95 0.04 85` | `0.83 0.12 80` / `0.25 0.04 80` | `0.83 0.11 80` / `0.29 0.04 75` |
| `--destructive` / `--danger-soft` | `0.5 0.17 27` / `0.95 0.025 27` | `0.71 0.16 25` / `0.24 0.05 25` | `0.74 0.13 20` / `0.28 0.055 15` |

Sombra e véu dos diálogos: os mesmos do tema claro ou escuro atual.

Contraste medido (WCAG): menor par de texto entre 5,47 e 5,84 nos cinco temas (mínimo 4,5); menor borda de campo ou anel entre 3,11 e 3,56 (mínimo 3). Um teste lê `index.css` e repete a conta em todos os temas, para uma cor nova não quebrar a regra.

### 4.2 Refino visual

- **Moldura:** coluna lateral no tom afundado; o conteúdo é um painel elevado, com raio de 10 px e borda fina.
- **Listas:** linha com avatar de 32 px, título e uma segunda linha menor (quem responde e quando). Hoje é uma linha só, com avatar de 20 px.
- **Conversa:** mensagem do usuário em balão à direita; resposta do bot sem caixa, na largura de leitura de 760 px.
- **Compositor:** cartão único com raio de 14 px, controles embaixo e enviar como botão redondo.
- Continuam: fontes do sistema, tempos de movimento e `prefers-reduced-motion` do M1, no máximo um botão primário por tela.

### 4.3 Bots: 16 sólidos com olhos

> Ajuste do Jean em 2026-12-26, ao ver a primeira versão sem rosto: os bots precisam de olhos e de algo que chame atenção, como os bots atuais (Grok Bot, Dots da OpenAI).

Corpo: sólido com quinas bem arredondadas, um brilho suave do alto à esquerda, vista de três quartos, fundo transparente. Sem braços, boca nem objetos.

**Olhos:** grandes, redondos, de desenho animado, com pupila escura e ponto de luz. Cada forma tem os seus: alguns com pálpebra baixa, outros com um olho maior, e o prisma torcido tem um só. São uma camada da interface por cima do corpo, por isso ficam brancos com qualquer cor e se mexem:

| Estado | Olhos |
|---|---|
| parado | piscam e olham em volta de vez em quando |
| trabalhando | semicerrados, indo de um lado ao outro |
| espera você | arregalados |
| arquivado | fechados |

O estado sempre aparece também em texto ou ícone. Entre um movimento e outro nada roda: um único temporizador serve todos os bots da tela, e ele não age com a janela escondida nem com `prefers-reduced-motion`.

Evitar: dois olhos em forma de pílula clara num círculo escuro. É o ícone do Grok Bot, alvo de um processo aberto em 2026-11-26. O OpenBot não foi consultado (sala limpa).

| Simétricos | id | | Assimétricos | id |
|---|---|---|---|---|
| Esfera | `generalist` | | Gota inclinada | `writer` |
| Octaedro | `architect` | | Onda (bloco torcido) | `designer` |
| Cubo | `developer` | | Esfera cortada e deslocada | `researcher` |
| Cilindro | `reviewer` | | Duas esferas fundidas | `translator` |
| Prisma hexagonal | `analyst` | | Seixo | `support` |
| Cápsula | `tester` | | Prisma torcido | `ops` |
| Toro | `coordinator` | | Discos desencontrados | `teacher` |
| Icosaedro | `security` | | Arco com esfera | `assistant` |

- **Os ids não mudam.** Um bot existente mantém a cor escolhida e recebe a forma nova sem migração. No seletor, o nome passa a ser o da forma; a sugestão por papel continua.
- Continuam brancos no arquivo e pintados pela cor livre do usuário, uma vez por cor, em `web/src/lib/paint.ts` (máscara e mistura em cada ladrilho passavam da meta de memória do SRS §12.2). O ladrilho perde a borda e ganha um fundo com a cor do bot bem diluída.
- Script em `scripts/avatars/render.py` (Blender em segundo plano), versionado. WebP de 128 px, até 8 KB cada e 80 KB no conjunto; CC0; `public/avatars/README.md` reescrito.
- **Folha:** os 16 em 20, 32 e 64 px, em tema claro e escuro, para o Jean conferir. A 20 px, as 16 silhuetas precisam ser distinguíveis.

## 5. Entrega 2: os dois modos

### 5.1 Barra lateral

> Ajuste do Jean em 2026-12-26: o rail de ícones não agradou. Entre quatro protótipos (doca, bot guia, ilha e coluna única), ele escolheu a **coluna única**. O rail do desenho M1 §4.1 e §4.2 deixa de existir; o desenho abaixo é de antes e mostra só a lista.

- **Uma coluna só, de 304 px:** a lista da seção em cima e as seções embaixo, numa fila de ícones. A seção aberta cresce e mostra o nome; as outras têm o nome no tooltip e para leitor de tela. Aprovações pendentes aparecem como número em Conversas.
- **Movimento:** ao trocar de seção, a pílula cresce e a lista nova entra pelo lado em que o ícone dela está. Com movimento reduzido, troca direto.
- **Toda seção tem lista:** Custos mostra os períodos; Configurações, as partes (Aparência, Modelos e agentes, Auditoria).
- **Abaixo de 1100 px** a coluna inteira vira gaveta. O botão de abrir fica no cabeçalho de todas as telas e leva o número de aprovações pendentes.
- **Limite conhecido:** cabem 6 seções. Biblioteca, Workflows e Rotinas vão pedir uma segunda fila ou um "mais".
- A vaga do seletor de instância (SRV-02, M7), que era o topo do rail, fica para decidir no M7. O símbolo do app aparece na coluna da primeira abertura.

```
┌────┬───────────────────────────┐      ┌───────────────────────────┐
│    │ [ Projetos │ Bots ]    +  │      │ [ Projetos │ Bots ]    +  │
│ C  │ ▾ optimuslyss          +  │      │ GRUPOS                    │
│ o  │   ◐ Corrigir login        │      │ ▾ ◆◆◆ Revisão             │
│ n  │     fix-login · Claude    │      │     PR do cofre           │
│ v  │   ? Rever cofre           │      │ BOTS                      │
│ e  │     main · Revisora       │      │ ▾ ● Assistente            │
│ r  │ ▸ ateliesys            2  │      │     Ideias para o site    │
│ s  │                           │      │ ▾ ■ Revisora              │
│ a  │                           │      │     Rever cofre           │
│ s  │                           │      │       optimuslyss · main  │
└────┴───────────────────────────┘      └───────────────────────────┘
```

- Os dois modos são **duas vistas da mesma lista de sessões**. Uma sessão de bot dentro de um projeto aparece nas duas; uma sessão só com modelo aparece só em Projetos.
- O modo é um par de abas acima da lista, no lugar do título "Conversas", e é lembrado. A aba escondida mostra quantas sessões esperam você.
- Estados, sempre ícone + texto para leitor de tela: trabalhando, espera você, terminou (não visto), falhou, parado.
- Dentro de cada projeto ou bot, mais recentes primeiro. Abaixo de 1100 px a lista vira gaveta, como hoje.
- Modelo direto usa um ícone neutro e o nome por escrito: o `CONTRIBUTING` proíbe logo de provedor.

### 5.2 Nova sessão de projeto

```
Nova sessão em optimuslyss
Onde    (•) Novo worktree   ( ) Pasta do projeto   ( ) Worktree existente
Branch  [ fix-login        ]  a partir de  [ main ▾ ]
Quem    [ Modelo │ Bot │ Grupo ]   [ Claude Code · Sonnet ▾ ]
                                              [ Criar sessão ]
```

- Padrão: novo worktree. Pasta sem git: só "Pasta do projeto", com a frase "Esta pasta não usa git: sem worktree e sem lista de alterações".
- Pasta com outra sessão trabalhando: aviso antes de criar, sem impedir.
- Adicionar projeto abre o seletor de pasta do sistema e a confirmação nativa.

### 5.3 Configurações do projeto

Nome, pasta, bots autorizados, "Confio neste projeto" (§6.4) e se o **modelo direto** pode rodar comandos. São os controles da aba Permissões do M2, sem a parte de pastas. Fora desse diálogo, comandos começam desligados, como num bot novo (SRS §11.3); ao adicionar o projeto, o diálogo traz "Pode rodar comandos e fazer commit" já marcado, e a confirmação nativa diz isso. Um bot usa as próprias regras de comando; se os comandos dele estiverem desligados, a sessão avisa que ele não faz commit e leva à permissão.

### 5.4 Conversa + alterações

```
┌ lista ┬ Corrigir login   fix-login ───────┬ Alterações  3   +16 −5  ↻ ┐
│       │                                   │ comparado com main        │
│       │  (conversa)                       │ M total.ts        +2 −4 ▾ │
│       │                                   │   4   if (promo) {        │
│       │                                   │ − 5     return a          │
│       │                                   │ + 5     return b          │
│       │ [ compositor ]                    │ A total.test.ts   +12   ▸ │
└───────┴───────────────────────────────────┴───────────────────────────┘
```

- A lista mostra o que mudou desde o ponto em que o branch saiu da base: commits, alterações não commitadas e arquivos novos. Na pasta do projeto, compara com o último commit.
- Clicar no arquivo abre o diff ali mesmo, em uma coluna, com sinal `+`/`−` além da cor. Sem realce de sintaxe nesta versão, para não trazer dependência.
- O cabeçalho do painel mostra os commits da sessão e se já chegaram ao projeto.
- Atualiza quando o agente altera arquivo, no fim do turno e pelo botão ↻. Não há vigia de arquivos.
- Arquivo binário ou diff acima de 2.000 linhas: mostra só a contagem e o caminho.
- O painel abre e fecha pelo cabeçalho, e o estado é lembrado. Abaixo de 1400 px ele alterna com a conversa em vez de dividir a tela.
- Vazio: "Nada alterado ainda". Pasta sumida: "A pasta desta sessão não existe mais", com o caminho e a opção de remover a sessão.

### 5.5 Apagar sessão

Apagar a conversa e remover o worktree são escolhas separadas. O diálogo diz quantos arquivos não commitados e quantos commits fora da base existem. O padrão é **manter a pasta**. O diálogo também avisa se há commits que ainda não chegaram ao projeto. O branch do projeto nunca é apagado pelo app.

### 5.6 Finalizar: abre o Pull Request

- Toda sessão em worktree tem o botão **Finalizar**. O diálogo mostra a base (o branch padrão do repositório, em geral `main`), os commits que vão, o título (o da sessão) e a descrição (a lista de commits), editáveis.
- Confirmar mostra, no diálogo do sistema, os commits que vão sair, e então envia o branch e abre o PR. Se a sessão estiver em outro branch, o app recusa: o que está na tela não seria o que sai. A sessão passa a mostrar "PR #12" com o link e continua utilizável: finalizar de novo envia os commits novos para o mesmo PR.
- Com arquivos não commitados, o diálogo avisa que eles não vão e oferece voltar para pedir o commit ao agente. Sem nenhum commit, o botão explica por que não há o que enviar.
- Só o dono publica: o agente não tem ferramenta para isso. O merge continua no GitHub.
- Falta o `gh`, falta login ou o `origin` não é do GitHub: a tela diz qual dos três e o que fazer. O branch continua no projeto; nada se perde.

## 6. Entrega 3: o núcleo

### 6.1 Modelo

Migration nova, `0005` (a `0004` já está na `main`):

- **`workspaces`**: `id`, `project_id`, `kind` (`root` ou `worktree`), `path` (único entre as não removidas), `branch`, `base_ref`, `base_sha`, `published_sha`, `pr_number`, `pr_url`, `created_at`, `removed_at`.
- **`threads.workspace_id`**, nulo para as conversas de hoje. `threads.project_id` já existe.
- **`agents.kind`** (`bot` ou `direct`). Cada projeto tem uma linha `direct`, invisível nas listas, sem persona, memória nem MCP. Ela existe porque `tasks`, aprovações, custo e auditoria apontam para um agente; assim "Sempre" numa sessão com modelo direto vale só naquele projeto.
- `agent_projects` (criada na `0004`, ainda sem uso) passa a guardar que o dono autorizou aquele bot naquele projeto.

### 6.2 Regras que não podem quebrar (cada uma com teste)

1. Com `workspace_id`, a pasta do turno vem **só** da sessão gravada no núcleo: nunca do bot, nem de um parâmetro da interface.
2. A sessão lê e altera apenas a própria pasta. As outras pastas liberadas ao bot **não** valem dentro do projeto. Memória, instruções e MCP do bot continuam valendo.
3. Dois worktrees do mesmo projeto não se enxergam pelas ferramentas de arquivo, pelo `shell_run` nem pelos CLIs.
4. Pasta sumida, trocada por link ou removida: o turno é recusado (`workspace_missing`). Nunca cai na pasta do bot.
5. A pasta de uma sessão não muda depois de criada. Remover worktree com turno rodando é recusado (`workspace_busy`).
6. Aprovação e auditoria registram a sessão e a pasta.
7. Conversa sem `workspace_id` se comporta exatamente como hoje.
8. O agente faz commit, amend, merge e rebase no próprio worktree sem erro, e nenhum comando dele move outro branch nem grava no `.git` do projeto.

Pontos do código que hoje usam `agent.workdir` num turno: `oly-core/src/chat.rs`, `cli_turn.rs` e, para MCP, `mcp.rs` (este continua com a pasta do bot). O `CoreToolHost` já recebe `work_dir` de fora.

### 6.3 Git

- Usa o `git` instalado na máquina; não entra biblioteca nova. Sem git instalado, o projeto abre como pasta comum.
- **Criar:** clone leve em `~/optimuslyss/worktrees/<projeto>/<nome>`, fora da pasta de dados do app, que é negada aos agentes. Os objetos são compartilhados com o projeto, só para leitura (no teste, 140 KB por sessão num repositório de 29 MB). O `origin` aponta para o endereço real, e os hooks do projeto são copiados. Uma referência em `refs/optimuslyss/` segura os commits da base, para o `git gc` do projeto não apagar o que a sessão usa.
- **Commit do agente:** pelo `git` do terminal dele. Nome e e-mail vêm da configuração do dono, passados por variável de ambiente. Os hooks do projeto rodam dentro do isolamento da sessão. O commit sai sem assinatura GPG ou SSH, porque os agentes não alcançam as chaves.
- **Levar ao projeto:** no fim de cada turno, o app traz o branch da sessão para o repositório do projeto, em dois passos e por um arquivo: lê a sessão onde o projeto não pode ser gravado e grava o projeto sem ler a sessão. Sem commit novo, o projeto não ganha branch. Só sobrescreve se o branch ainda estiver onde o app deixou (`published_sha`). Se alguém o moveu, ou se ele está aberto na pasta do projeto, o git recusa: nada se perde e o painel explica o que fazer.
- **Finalizar:** o app envia o branch da sessão a partir do repositório do projeto e abre o PR pelo `gh` instalado, com o login do dono. Esses dois comandos são os únicos com rede e credenciais. Rodam só depois do clique e ficam na auditoria. O envio parte de um repositório vazio do app, que só empresta os objetos do projeto, para o endereço `https://github.com/<dono>/<repositório>`, com o login do `gh`: nem a configuração da sessão nem a do projeto escolhem programa ou destino. O envio nunca é forçado: se o branch remoto andou por fora, para e avisa. O número do PR fica em `workspaces.pr_number` e `pr_url`.
- **Pasta do projeto** (sessão sem worktree): o commit vai direto para o `.git` dela, como em qualquer pasta liberada do M2.
- Os comandos do próprio app rodam no `oly-sandbox`, sem rede, com hooks, `fsmonitor`, diff externo e `textconv` desligados: a configuração de um repositório pode executar programas (A-06).
- O nome do branch é validado pelo próprio git e nunca começa com `-`. A base é uma referência local. Arquivos do Git LFS vêm só como ponteiro (na pasta do projeto, aparecem como alterados) e submódulos não são baixados.
- Nomes de arquivo e conteúdo do diff são dados não confiáveis: texto puro na tela, com caracteres de controle e de direção visíveis.
- Testado sob o Landlock do app, com repositório `shallow` e com projeto dentro de um worktree do git. Falta testar no Windows.
- Se a pasta do projeto já é um worktree do git, o agente não faz commit nela, porque o `.git` fica em outro repositório: use um worktree do app.

### 6.4 Segurança: o que muda

- **Repositório é conteúdo de fora.** O M2 trata a pasta de trabalho do bot como limpa; numa sessão de projeto ela conta como não confiável. Efeito: depois de ler o repositório, todo comando pede confirmação, e "Sempre" não se aplica.
- **"Confio neste projeto"**, desligado por padrão e com confirmação nativa, trata o conteúdo da pasta como limpo e devolve o "Sempre". Vale para modelos por API e locais. Nas sessões por CLI todo comando continua pedindo, porque o app não vê o que o CLI leu (`m3-plano` §6.1).
- **O repositório não configura nenhum CLI.** Testado em 2026-12-26 com um repositório armadilha (`scripts/cli-trap.py`, a rodar de novo a cada versão nova de um CLI). Sem proteção, abrir uma sessão já executa código do repositório, sem cartão:

  | CLI | O que rodava | Como fica em projeto |
  |---|---|---|
  | Claude Code | hooks de `.claude/settings.json` | `--setting-sources` vazio e `disableAllHooks` |
  | Codex | servidor MCP de `.codex/config.toml` | pasta marcada `untrusted` por `-c projects={…}` |
  | OpenCode | plugins de `.opencode/` | `OPENCODE_DISABLE_PROJECT_CONFIG=1` |
  | Antigravity | carrega `.agents/plugins`; não achamos como desligar | bloqueado em projeto (`cli_not_in_projects`) |

  O modelo é instruído a ler `CLAUDE.md` e `AGENTS.md` por conta própria, como conteúdo de fora.
- **Commit sem cartão.** Num worktree com isolamento total, `git add` e `git commit` não pedem confirmação se o projeto **não tem hooks**. Eles rodam presos ao repositório da sessão, com hooks e `fsmonitor` desligados, então nada que o agente tenha escrito é executado. Com hooks no projeto, o commit pede cartão, porque um hook pode chamar um script do repositório; aprovado, os hooks rodam. Só vale para os modelos por API e locais. O shell de um CLI tem rede e o login dele, então ali o commit pede cartão como qualquer comando.
- **O primeiro comando já pede.** Num projeto não confiável, o turno começa como contaminado: até um `git status` pode executar o que o repositório manda.
- **Projeto confiável não lava conteúdo de fora.** O que uma conversa contaminada grava na pasta fica marcado. Confiar de novo limpa a marca.
- **`.git` como arquivo** só vale se o lugar que ele nomeia aponta de volta para a pasta. Sem isso, uma pasta baixada poderia abrir qualquer outra do computador.
- **Hooks por referência.** A sessão usa os hooks do projeto no lugar deles, sem copiar.
- **Endereço do `origin`** chega à sessão sem usuário nem token.
- **Limite conhecido:** os objetos do git são compartilhados. Uma sessão não altera o trabalho de outra, mas consegue ler commits que já estão no projeto, inclusive os de outras sessões.
- **O agente não faz push:** exige rede e as credenciais do dono, que são negadas aos agentes. Quem publica é o app, no Finalizar (§5.6).

### 6.5 Comandos

`project.create`, `project.list`, `project.update`, `project.archive`, `session.create {project_id, place, who}`, `workspace.list`, `workspace.changes`, `workspace.diff {path}`, `workspace.finish {title, body}`, `workspace.remove`. O `chat.send` não muda: a sessão já existe quando a primeira mensagem sai. `thread.list` passa a devolver projeto, branch e quem responde. Linha do tempo, visão geral e caixa única seguem o `m3-plano` §9.1.

## 7. Entrega 4: grupos

- "Grupo" na tela é a `team` do plano: um coordenador e de 1 a 8 membros. A conversa é com o coordenador; as tarefas dos membros aparecem dentro dela.
- Num projeto, o grupo inteiro trabalha no worktree da sessão, em **fila: um membro por vez na mesma pasta**. Tarefas só de leitura em paralelo ficam para depois.
- Fora de projeto, cada membro usa a própria pasta, como no plano.

## 8. Perguntas em aberto

Nenhuma. O commit pelo agente foi decidido pelo Jean em 2026-12-26.

## 9. Pronto quando

- **1a:** os 5 temas funcionam com Sistema, Claro e Escuro, sem piscar ao abrir; o teste de contraste passa; quem já usava o app vê o tema de antes.
- **1b:** folha pronta para o Jean conferir (ele pediu a troca direto na `main` em 2026-12-26); tamanhos dentro do limite; bots existentes com a mesma cor.
- **2:** os dois modos, a nova sessão e o painel funcionam com dados simulados, por teclado e com `axe` limpo; textos em pt-BR e en.
- **3:** as 8 regras da §6.2 e o repositório armadilha com teste automatizado; revisão de segurança sem achado alto; memória ociosa medida contra a meta.
- **4:** grupo com três bots conclui uma tarefa num worktree sem dois membros escreverem ao mesmo tempo.
- **Demo:** dois worktrees do mesmo projeto trabalhando em paralelo, um com o Claude direto e outro com um bot, cada um fazendo os próprios commits, que aparecem no repositório do projeto; finalizar cada um abre o próprio PR; e cada painel mostrando só as próprias alterações.

## 10. Decisões do Atlas, para conferir

- 2 temas claros e 3 escuros, com os nomes da §4.1.
- Os modos substituem o título "Conversas" na lista; o rail continua com Agentes, Provedores, MCP, Custos e Configurações.
- Dentro de um projeto, as outras pastas liberadas ao bot não valem.
- Projeto começa como não confiável, então pede mais confirmações.
- Worktree feito como clone leve, em `~/optimuslyss/worktrees`; o app nunca apaga branch do projeto.
- `git add` e `git commit` sem cartão num worktree com isolamento total e projeto sem hooks.
- Diff em uma coluna, sem realce de sintaxe.
- Membros de um grupo entram em fila na pasta que dividem.
