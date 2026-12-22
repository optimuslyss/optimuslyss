# Design do M2: estúdio de agentes e permissões

| Campo | Valor |
|---|---|
| Status | Proposto (revisão do Jean) |
| Data | 2026-12-17 |
| Dono | Design (Lyra) |
| Para | Frontend (implementação), QA (estados e fluxos, seção 13), Arquitetura e Backend (o que o contrato precisa, seção 15), Atlas (geração dos avatares, seção 6.3) |
| Base | `01-PRD.md` v0.4 (EST-01 a EST-05, PRJ-04, 7.1, 7.5), `02-SRS.md` (ADR-06, ADR-07, ADR-09, §5 esquema, §7.2, §7.6, §10.1, §11.1, §11.3), `04-ROADMAP-MVP.md` M2, `spikes/S-03-landlock.md`, `design/m1-primeiro-agente.md` (linguagem visual, tokens, componentes) |

Este documento descreve **como o M2 é sentido e usado**. Quem implementa não deve precisar inventar comportamento: se algo não está aqui, é lacuna, e vai para a seção 15 ou 16.

Ele **continua** o design do M1: mesmos princípios (M1 §2), tokens (M1 §11), componentes (M1 §12), convenção de chaves i18n (M1 §5), regras de leitor de tela (M1 §6) e de movimento (M1 §10). Só o que é novo ou muda está aqui.

Não contém material do OpenBot. Nada foi consultado dele (sala limpa, RNF-OSS-02).

---

## 1. Escopo

**Dentro do M2:**
- Rail ganha **Agentes** e **MCP**; registro de auditoria fica em Configurações e dentro de cada agente.
- Lista de agentes, criar, duplicar, arquivar e desarquivar; o agente padrão invisível do M1 vira um agente de verdade.
- Identidade (EST-01): avatar (conjunto de avatares gerados, emoji ou imagem própria), nome, papel, descrição, modelo padrão.
- Instruções (EST-02): editor de `AGENTS.md` em texto simples com pré-visualização e contagem de tokens.
- Memória (EST-03): ver, buscar, criar, editar, fixar como essencial, mover para pesquisável, apagar; orçamento das essenciais; aviso de compactação na conversa.
- Permissões (EST-04): pastas para ler e para editar, comandos, quando pedir confirmação, nível de isolamento visível.
- Aprovação de ação dentro da conversa; ação negada visível na conversa e na auditoria.
- Auditoria filtrável (RNF-SEG-05).
- MCP (EST-05): cadastro único de servidores stdio e HTTP, ligar por agente e por ferramenta, status, log, ferramentas expostas, erros.
- Conversa: escolher o agente, passos de ferramenta dentro da resposta.
- Configurações: modelo utilitário (a compactação depende dele, SRS §8.4 "regra de tipo").
- Conjunto inicial de 16 avatares (CC0), com o prompt de cada um.

**Fora do M2** (não desenhar, não implementar): skills (EST-06), criar agente por conversa (EST-07), projetos e caixa única de aprovações (PRJ, M3), equipes, CLIs logados, biblioteca, aprovação pelo Telegram, excluir agente de vez. Ideias na seção 14.

### Critério de saída do marco, traduzido em telas

| Demo do roadmap | Onde acontece |
|---|---|
| Criar um agente com ícone e instruções em `AGENTS.md` | 5.2 Novo agente → 5.4 Perfil (avatar) → 5.5 Instruções |
| Ele lembra uma memória essencial em outra conversa | 5.6 Memória (fixar como essencial) → 5.10 nova conversa, passo "Usou 3 memórias essenciais" |
| Não vê a memória de outro agente | 5.6 cabeçalho "Só {{agent}} lê estas memórias"; teste de QA na seção 13 |
| Pedir para ler fora da pasta liberada: negado e registrado | 5.10.3 passo "Negado" na conversa → 5.9 Auditoria filtrada por "Negado" |
| Uma ação destrutiva pede confirmação | 5.8 Cartão de aprovação na conversa |
| Servidor MCP local liga, com status e log, e o agente usa uma ferramenta dele | 5.11 MCP (Iniciar, status, Log, Ferramentas) → 5.7 MCP do agente → 5.10.3 passo de ferramenta MCP |
| Kernel abaixo do 7.1 mostra "isolamento parcial" | 5.7.4 Isolamento, e o selo no cabeçalho do agente |

---

## 2. Princípios desta especificação

Os cinco do M1 continuam valendo. Acrescentam-se:

1. **Seguro por padrão, sem sermão.** O agente novo só vê a própria pasta. Toda permissão ampliada é um ato consciente (confirmação nativa do sistema, SRS §11.3), mas a interface nunca assusta: diz o que pode acontecer em uma frase e segue.
2. **Pedir pouco, pedir bem.** Aprovação só para o que é destrutivo (SRS §11.3). Ações parecidas no mesmo turno viram **um** pedido. "Sempre neste agente" existe e diz exatamente o que cobre.
3. **Negado não é erro.** Uma recusa da política aparece como fato calmo, com o motivo e o caminho para liberar, não como alarme vermelho.
4. **O agente tem rosto, a interface continua quieta.** O avatar é o único elemento ilustrado do app. Ele dá personalidade; o resto segue denso e neutro.
5. **Cada tela custa memória.** A folga é de ~6 MB (roadmap M1). Nenhuma dependência nova de interface no M2: controles nativos (`<input type="checkbox|radio">`, `<select>`, `<textarea>`, `<details>`) estilizados como no M1, e os Radix que já estão no `package.json`. Cada rota nova carrega por `import()` sob demanda. Avatares são arquivos, nunca embutidos no JavaScript. Medir a memória ociosa depois de cada tela (roadmap M2).

---

## 3. Fluxos

### 3.1 Da criação à demo (caminho feliz e exceções)

```mermaid
flowchart TD
  START["Rail: Agentes"] --> LIST["5.1 Lista de agentes"]
  LIST -->|"Novo agente (Ctrl+Shift+N na lista)"| NEW["5.2 Diálogo Novo agente:<br/>avatar, nome, papel, modelo"]
  NEW -->|"Criar"| PROFILE["5.4 Agente: aba Perfil"]
  NEW -->|"sem provedor"| NOPROV["Aviso: adicione um provedor<br/>(link Provedores)"]
  PROFILE --> INSTR["5.5 Aba Instruções:<br/>escrever AGENTS.md, Salvar"]
  INSTR --> PERMS["5.7 Aba Permissões"]
  PERMS -->|"Adicionar pasta"| PICK["Seletor de pasta do sistema"]
  PICK --> NATIVE{"Confirmação nativa<br/>(amplia permissão)"}
  NATIVE -->|"Permitir"| PERMS
  NATIVE -->|"Cancelar"| PERMS
  PERMS --> MCP["5.7 Aba MCP: ligar servidor"]
  MCP --> CHAT["5.10 Nova conversa com o agente"]
  CHAT --> TURN["Turno do agente"]
  TURN -->|"ferramenta dentro da permissão"| STEP["Passo de ferramenta (ok)"]
  TURN -->|"fora da permissão"| DENY["Passo 'Negado' + auditoria"]
  TURN -->|"ação destrutiva"| APPR["5.8 Cartão de aprovação"]
  APPR -->|"Aprovar uma vez"| STEP
  APPR -->|"Sempre neste agente"| NATIVE2{"Confirmação nativa"}
  NATIVE2 -->|"Permitir"| STEP
  NATIVE2 -->|"Cancelar"| APPR
  APPR -->|"Negar"| DENIED["Passo 'Negado por você' + auditoria"]
  APPR -->|"expirou"| EXP["Cartão 'Expirou' + agente segue sem a ação"]
  DENY -->|"Liberar esta pasta…"| PERMS
  STEP --> DONE["Resposta pronta"]
  DENIED --> DONE
```

### 3.2 Ciclo de vida de um pedido de aprovação

Nomes de estado genéricos; o contrato pode renomear (seção 15, C-14).

```mermaid
stateDiagram-v2
  [*] --> pending: núcleo pede aprovação (turno pausa)
  pending --> approved_once: Aprovar uma vez
  pending --> confirming_always: Sempre neste agente
  confirming_always --> approved_always: confirmação nativa aceita
  confirming_always --> pending: confirmação nativa cancelada
  pending --> denied: Negar
  pending --> expired: passou o prazo
  pending --> cancelled: usuário parou a resposta (Esc / Parar)
  approved_once --> [*]
  approved_always --> [*]
  denied --> [*]
  expired --> [*]
  cancelled --> [*]
```

| Estado | Cartão mostra | Leitor de tela |
|---|---|---|
| `pending` | Pedido completo com 3 botões e prazo | anúncio assertivo uma vez: `a11y.approval.requested` |
| `confirming_always` | Botões desabilitados, "Confirme na janela do sistema…" | nada (a janela nativa tem foco) |
| `approved_once` / `approved_always` | Cartão recolhe para uma linha: ícone `Check`, "Aprovado por você" (+ "sempre neste agente") e hora | `a11y.approval.approved` |
| `denied` | Linha: ícone `Ban`, "Negado por você" e hora | `a11y.approval.denied` |
| `expired` | Linha: ícone `Clock`, "Expirou sem resposta; o agente seguiu sem fazer isso" | `a11y.approval.expired` |
| `cancelled` | Linha: "Cancelado: a resposta foi parada" | nada |

### 3.3 Ciclo de vida de um servidor MCP local (stdio)

```mermaid
stateDiagram-v2
  [*] --> stopped
  stopped --> starting: Iniciar / um agente precisou dele
  starting --> running: respondeu ao initialize e listou ferramentas
  starting --> failed: saiu, não respondeu em 30 s ou resposta inválida
  running --> stopped: Parar / ocioso por 10 min (se "iniciar sob demanda")
  running --> restarting: processo caiu
  restarting --> running: voltou
  restarting --> failed: caiu 3 vezes em 1 min
  failed --> starting: Iniciar de novo
```

Servidor HTTP: `unknown` (nunca testado) → `checking` → `reachable` (N ferramentas) | `unreachable` | `auth_failed`.

---

## 4. Navegação e arquitetura de informação

### 4.1 Rail

| Grupo | Item | Ícone (Lucide) | Rota | Novo no M2 |
|---|---|---|---|---|
| Topo: trabalho | Conversas | `MessagesSquare` | `/chat/:threadId?` | badge com pedidos de aprovação pendentes |
| Topo: trabalho | **Agentes** | `SquareUser` | `/agents/:agentId?/:tab?` | sim |
| Base: sistema | Provedores | `PlugZap` | `/providers/:providerId?` | |
| Base: sistema | **MCP** | `Blocks` | `/mcp/:serverId?` | sim |
| Base: sistema | Custos | `Coins` | `/costs` | |
| Base: sistema | Configurações | `Settings` | `/settings/:section?` | seção `audit` (auditoria) e `utility` (modelo utilitário) |

- `:tab` do agente: `profile` (padrão), `instructions`, `memory`, `permissions`, `mcp`, `activity`. A aba faz parte da rota para que links levem direto (ex.: "Liberar esta pasta…" abre `permissions`).
- O roteador de hash do M1 (`web/src/lib/router.ts`) ganha esses casos; continua sem TanStack Router (mesmo atalho registrado no código).
- **Badge do rail**: círculo `--radius-full` 16 px, fundo `--primary`, número em `--primary-foreground` `--text-xs`, no canto superior direito do ícone de Conversas. O nome acessível do item vira "Conversas, 2 aprovações pendentes" (`nav.chat.pending_one/_other`). Sem badge com zero.
- O título da janela ganha prefixo com pendências: "(2) Revisar contrato · Optimuslyss".

### 4.2 Agente: abas

```
┌────┬──────────────────────┬───────────────────────────────────────────────────────┐
│ ◇  │ Agentes          [+] │ [av] Revisora                [Nova conversa] [⋯]      │
│    │ [Buscar agentes…   ] │      Revisora de código · Claude Sonnet · ◐ parcial   │
│ Con│ ──────────────────── │ ───────────────────────────────────────────────────── │
│ Age│ [av] Assistente      │ Perfil  Instruções  Memória  Permissões  MCP  Ativid. │
│    │      Generalista     │ ═════                                                 │
│    │▸[av] Revisora        │                                                       │
│    │      Revisão de cód. │   (conteúdo da aba, largura máx. 760 px)              │
│    │ [av] Pesquisador     │                                                       │
│    │      Pesquisa        │                                                       │
│ ── │                      │                                                       │
│ Pro│ ▸ Arquivados (2)     │                                                       │
│ MCP│                      │                                                       │
│ Cus│                      │                                                       │
│ Cfg│                      │                                                       │
└────┴──────────────────────┴───────────────────────────────────────────────────────┘
```

- Cabeçalho do agente: avatar 40 px, nome (`--text-xl` 600), linha de metadados (`--text-sm`, `--muted-foreground`): papel · modelo padrão · selo de isolamento (só quando comandos estão ligados, 5.7.4). Botão primário **Nova conversa**; menu `⋯` (`DropdownMenu`): Duplicar, Arquivar (ou Desarquivar), Abrir pasta do agente.
- Abas: `role="tablist"` feito à mão (sem `@radix-ui/react-tabs`), botões `role="tab"`, `aria-selected`, `aria-controls`; setas ←/→ movem entre abas, Home/End vão às pontas, ativação manual (Enter/Espaço) para não carregar dados ao passar. Aba ativa: texto `--foreground` 500 + traço inferior de 2 px `--primary`; inativas `--muted-foreground`. Abaixo de 720 px a lista de abas rola na horizontal, com a ativa sempre visível (`scrollIntoView({block:"nearest"})`).
- Abas com alteração não salva mostram um ponto `•` depois do nome e o texto oculto "alterações não salvas". Sair da aba ou do agente com algo não salvo abre `ConfirmDialog` (5.12).

### 4.3 Responsivo

Igual ao M1 §4.3: lista vira `Sheet` abaixo de 1100 px, rail sem rótulos abaixo de 720 px, alvos de 44 px com `pointer: coarse`. Específico do M2:
- Tabela da auditoria: abaixo de 720 px cada linha vira um bloco de duas linhas (quando · decisão / ação · recurso); a ordem de leitura não muda.
- Log do MCP: rola dentro do próprio contêiner, nunca a página; linhas longas quebram (`white-space: pre-wrap`, `overflow-wrap: anywhere`).
- Cartão de aprovação: botões em linha a partir de 480 px, empilhados abaixo, com "Negar" por último.

### 4.4 Regiões e ordem de foco

Agentes e MCP seguem Provedores do M1: rail → lista → cabeçalho → abas → painel da aba. `F6` passa por `nav "Principal"`, `nav "Agentes"` (ou `"Servidores MCP"`), `main`. Na conversa, um pedido de aprovação pendente vira uma região extra alcançável por `F6`, entre a conversa e o compositor.

---

## 5. Telas

Convenção do M1 §5: chaves `area.tela.elemento`, interpolação `{{nome}}`, plurais `_one`/`_other`, só pt-BR aqui. Nomes de agente, servidor, ferramenta, provedor e modelo nunca são traduzidos. Caminhos aparecem em `--font-mono`, com a pasta pessoal abreviada para `~` e corte no meio quando não cabem (`~/projetos/…/componentes`), com o caminho inteiro em `title` e no nome acessível.

### 5.0 Migração do agente padrão do M1

**Objetivo:** quem já conversou no M1 não perde nada e descobre os agentes sem tutorial.

- Na primeira abertura depois da atualização, o núcleo transforma o agente padrão invisível em um agente visível (C-1):
  - nome: "Assistente" (pt-BR) ou "Assistant" (en), conforme o idioma no momento da migração. Daí em diante é dado do usuário, não é traduzido.
  - papel: "Generalista" / "Generalist"; avatar `generalist` (6.3); descrição vazia.
  - modelo padrão: o último modelo usado no M1 (`settings`), com o nível de raciocínio dele.
  - instruções: `AGENTS.md` vazio criado na pasta dele.
  - permissões: o padrão de agente novo (só a própria pasta, sem comandos).
  - todas as conversas do M1 passam a pertencer a ele, cada uma mantendo o modelo que tinha.
- Banner `info` no topo da lista de conversas, uma vez, dispensável (`settings.ui.m2_intro_seen`):
  - `chat.m2intro.body` → "Suas conversas agora são com o agente **Assistente**. Dê instruções, memórias e pastas a ele, ou crie outros agentes."
  - `chat.m2intro.open` → "Abrir agente" (vai para `/agents/<id>/profile`)
  - `chat.m2intro.dismiss` → "Fechar aviso"
- Se a migração falhar, o app continua com o comportamento do M1 e mostra `errors.agent_migration_failed` (seção 9) em Agentes; Conversas continua funcionando.

### 5.1 Lista de agentes

**Objetivo:** achar e abrir um agente em segundos; criar um novo sem sair do lugar.

Coluna de lista (280 px), `nav aria-label="Agentes"`:
- Cabeçalho: título "Agentes" (`agents.list.title`) + `IconButton` `Plus` "Novo agente" (`agents.list.new`).
- Campo de busca (aparece a partir de 8 agentes; abaixo disso não ajuda): `agents.list.search` → "Buscar agentes", filtra por nome e papel, sem acento e sem caixa, na hora (lista local).
- Item: avatar 32 px + nome (`--text-base` 500, uma linha com reticências) + papel (`--text-xs` `--muted-foreground`). Item ativo: fundo `--accent-soft`, `aria-current="page"`. Item com pedido de aprovação pendente: ponto `--primary` de 8 px à direita e texto oculto "aprovação pendente".
- Ordem: alfabética pelo nome (`Intl.Collator` do idioma). Sem arrastar para reordenar.
- Rodapé: `<details>` "Arquivados ({{count}})" (`agents.list.archived`), fechado por padrão; itens arquivados em `--muted-foreground` com avatar a 60% de opacidade e o texto "arquivado" no nome acessível. Some quando não há arquivados.
- `↑`/`↓` entre itens (M1 §7).

| Estado | Visual | Texto |
|---|---|---|
| Carregando | 4 linhas `Skeleton` (círculo 32 + duas barras) | `agents.list.loading` → "Carregando agentes…" (oculto, `role="status"`) |
| Vazio | Não acontece: sempre existe ao menos um agente (a migração ou o primeiro uso cria o Assistente; arquivar o último é bloqueado, 5.3) | — |
| Busca sem resultado | Texto centralizado | `agents.list.noMatch` → "Nenhum agente com “{{query}}”." |
| Erro ao carregar | `Banner danger` na coluna + "Tentar de novo" | `errors.<code>` (seção 9) |

Área de conteúdo sem agente escolhido (rota `/agents`): abre o primeiro da lista. Em largura < 1100 px, sem escolha, abre a gaveta.

### 5.2 Novo agente (diálogo)

**Objetivo:** criar em menos de 30 s com o mínimo; o resto se ajusta depois.

`Dialog` (M1), largura máx. 560 px. Título `agents.new.title` → "Novo agente".

```
┌─ Novo agente ────────────────────────────────────── [x] ┐
│  ┌────┐                                                  │
│  │ av │  [Trocar avatar]                                 │
│  └────┘                                                  │
│  Nome *                                                  │
│  [ Revisora                                        ]     │
│  Papel                                                   │
│  [ Revisora de código                              ]     │
│  [Arquiteto] [Programador] [Revisor] [Pesquisador] …     │
│  Modelo padrão                                           │
│  [ Claude Sonnet · Anthropic                     ▾ ]     │
│                                                          │
│  O agente começa vendo só a própria pasta.               │
│  Você libera outras pastas depois, em Permissões.        │
│                                     [Cancelar] [Criar]   │
└──────────────────────────────────────────────────────────┘
```

- **Avatar**: começa com um avatar do conjunto escolhido pelo papel (6.3, tabela "papel sugerido"); sem papel, `generalist`. "Trocar avatar" abre 5.4.1. Trocar o papel troca o avatar sugerido **só enquanto** o usuário não escolheu um avatar à mão.
- **Nome**: obrigatório, 1–60 caracteres depois de aparar espaços. Pode repetir nome de outro agente (o avatar e o papel distinguem); se repetir, aviso suave abaixo do campo: `agents.new.nameTaken` → "Já existe um agente com esse nome. Pode continuar, mas fica mais difícil distinguir os dois."
- **Papel**: texto livre, até 60 caracteres. Abaixo, até 8 sugestões como botões `sm` `secondary` (`agents.roles.*`, lista na 6.3); clicar preenche o campo. Não é `datalist` (o WebKitGTK mostra mal) nem combobox.
- **Modelo padrão**: o `ModelPicker` do M1 (mesmo componente, popover com `cmdk`), pré-escolhido com o último modelo usado. Sem nenhum provedor: o campo vira o texto `agents.new.noProvider` → "Adicione um provedor antes de conversar com o agente." com link "Ir para Provedores"; criar continua possível (o agente fica sem modelo).
- **Nota de segurança** (`--text-sm`, `--muted-foreground`, ícone `FolderLock`): `agents.new.safeDefault` → "O agente começa vendo só a própria pasta. Você libera outras pastas depois, em Permissões."
- Botões: `agents.new.cancel` → "Cancelar", `agents.new.create` → "Criar" (primário). `Enter` no campo de nome cria.
- Ao criar: fecha, navega para `/agents/<id>/instructions` (o próximo passo natural) e anuncia `a11y.agents.created` → "Agente {{name}} criado."

| Estado | Comportamento |
|---|---|
| Criando | Botão "Criar" em carregamento (M1 `Button loading`), diálogo `busy` |
| Nome vazio ao enviar | `aria-invalid` + `agents.new.nameRequired` → "Dê um nome ao agente." e foco no campo |
| Erro do núcleo | `Banner danger` dentro do diálogo com `errors.<code>`; nada foi criado; campos mantidos |

### 5.3 Duplicar, arquivar, desarquivar

**Duplicar** (menu `⋯` → `agents.menu.duplicate` → "Duplicar"):
- Copia avatar, papel, descrição, modelo, instruções (`AGENTS.md`), regras de confirmação e servidores MCP ligados. Nome: "{{name}} (cópia)" (`agents.duplicate.name`), com número se já existir ("(cópia 2)").
- **Não copia memórias** (isolamento, EST-03) nem conversas.
- **Permissões além do padrão**: copiar é ampliar, então o núcleo pede a confirmação nativa listando as pastas e comandos (5.7.6). Se o usuário cancelar a janela nativa, o agente é criado só com o padrão e um `Banner info` avisa: `agents.duplicate.grantsSkipped` → "A cópia foi criada só com a própria pasta. Libere as outras em Permissões, se precisar."
- Abre a cópia em Perfil com o nome selecionado para renomear.

**Arquivar** (`agents.menu.archive` → "Arquivar"):
- `ConfirmDialog` (foco inicial em Cancelar):
  - título `agents.archive.title` → "Arquivar {{name}}?"
  - corpo `agents.archive.body` → "O agente sai das listas e não recebe mensagens novas. As conversas, memórias e instruções ficam guardadas, e você pode desarquivar quando quiser."
  - botões "Cancelar" / "Arquivar" (`secondary`, não destrutivo: nada se perde).
- Se houver uma resposta em curso desse agente, o corpo ganha: `agents.archive.busy` → "Há uma resposta em curso; ela será parada."
- **Último agente ativo**: o item do menu fica desabilitado com o motivo em `Hint`: `agents.archive.last` → "Precisa haver pelo menos um agente ativo para conversar."
- Agente arquivado: cabeçalho mostra `Badge` "Arquivado"; abas em somente leitura (campos `readOnly`, botões de salvar ocultos); botão primário vira **Desarquivar** (`agents.menu.unarchive`). Conversas dele aparecem na lista com o rótulo "arquivado" e o compositor é trocado pela linha `chat.archived` → "{{name}} está arquivado. Desarquive para continuar esta conversa." com botão "Desarquivar".

### 5.4 Aba Perfil (EST-01)

**Objetivo:** quem é o agente, num formulário curto.

Campos, de cima para baixo: Avatar (64 px + "Trocar avatar"), Nome, Papel (com sugestões, como 5.2), Descrição (`<textarea>` 3 linhas, até 280 caracteres, contador `{{n}}/280` só a partir de 240), Modelo padrão (`ModelPicker`) e Nível de raciocínio (o mesmo controle do compositor do M1; some se o modelo não tem níveis), Pasta do agente (somente leitura, mono, com botão `ghost` "Abrir pasta" → gerenciador de arquivos do sistema).

- `agents.profile.description.hint` → "Uma frase sobre o que ele faz. Aparece na lista e ajuda você a escolher o agente certo."
- `agents.profile.model.hint` → "Conversas novas começam com este modelo. Dentro de uma conversa você ainda pode trocar."
- `agents.profile.workdir.label` → "Pasta do agente" · `agents.profile.workdir.hint` → "As instruções (AGENTS.md) moram aqui. O agente sempre pode ler e editar esta pasta."
- **Salvar**: barra fixa no rodapé do painel só quando há alteração (`agents.profile.save` → "Salvar", `agents.profile.discard` → "Descartar"); `Ctrl+S` salva. Salvou: `role="status"` "Perfil salvo." (`a11y.agents.saved`).
- Erros por campo como no M1 (`aria-describedby` + `aria-invalid`).

#### 5.4.1 Trocar avatar (diálogo)

`Dialog` 560 px, título `avatar.title` → "Avatar de {{name}}". Três abas (mesmo padrão de abas de 4.2):

```
┌─ Avatar de Revisora ─────────────────────────────── [x] ┐
│ Avatares   Emoji   Imagem                                │
│ ═════════                                                │
│ [av][av][av][av][av][av][av][av]                         │
│ [av][av][av][av][av][av][av][av]                         │
│  Arquiteta  …   (nome do avatar ao focar)                │
│                                                          │
│ Prévia:  [64] [40] [32] [20]                             │
│                                    [Cancelar] [Usar]     │
└──────────────────────────────────────────────────────────┘
```

- **Avatares**: grade 8 × 2 de 56 px (alvo 56, imagem 48), `role="radiogroup"` com `aria-label` "Avatares"; cada um `role="radio"`, nome acessível = nome do avatar ("Arquitetura", "Revisão"…, 6.3). Setas movem, Espaço escolhe. Selecionado: anel 2 px `--primary` + ícone `Check` 12 px no canto (não só cor).
- **Emoji**: grade de 24 emojis sugeridos (`🧭 🛠️ 🔍 📚 ✍️ 🎨 📊 🧪 🗂️ 🌐 💬 🛡️ ⚙️ 🎓 📅 🧩 🔭 📐 🧮 📝 🗺️ 🔧 💡 🌱`) e o campo `avatar.emoji.custom` → "Ou cole um emoji" (aceita **um** grafema; validação com `Intl.Segmenter`; outro texto → `avatar.emoji.invalid` → "Cole só um emoji."). O emoji é desenhado sobre um quadrado `--surface-sunken` com o raio do avatar, em 60% do tamanho. O nome acessível do avatar emoji é o nome do agente (o emoji é `aria-hidden`).
- **Imagem**: botão "Escolher imagem…" (seletor de arquivo do sistema; no navegador, `<input type="file">`), aceita PNG, JPEG e WebP até 5 MB. A imagem é cortada no quadrado central e reduzida pelo núcleo para 256 × 256 WebP (C-3); a prévia mostra o corte. Sem editor de recorte no M2.
  - `avatar.image.choose` → "Escolher imagem…" · `avatar.image.hint` → "PNG, JPEG ou WebP, até 5 MB. Usamos o centro da imagem, em quadrado."
  - erros: `avatar.image.tooBig` → "A imagem passa de 5 MB. Escolha uma menor." · `avatar.image.badType` → "Esse arquivo não é PNG, JPEG nem WebP." · `avatar.image.unreadable` → "Não foi possível ler essa imagem. Ela pode estar corrompida."
- **Prévia** nos quatro tamanhos de uso (64, 40, 32, 20) para o usuário ver como fica na lista e na conversa.
- Botões "Cancelar" / "Usar este avatar" (`avatar.use`).

**Componente `AgentAvatar`** (novo, seção 12): quadrado com `--radius-md` (6 px; 4 px abaixo de 24 px), borda 1 px `--border` (garante o contorno no tema escuro), `<img>` com `loading="lazy"`, `decoding="async"`, `width`/`height` fixos (sem salto de layout), `alt=""` quando o nome do agente está ao lado e `alt={name}` quando aparece sozinho. Falha ao carregar ou sem avatar: **monograma** (primeira letra do nome, maiúscula, `--text-sm` 600) em `--foreground` sobre `--surface-sunken`. Tamanhos: 20, 24, 32, 40, 64.

### 5.5 Aba Instruções (EST-02)

**Objetivo:** escrever e manter o `AGENTS.md` com o menor peso possível.

```
┌───────────────────────────────────────────────────────────────┐
│ Instruções                       [Editar | Pré-visualizar]    │
│ ~/.local/share/optimuslyss/agents/revisora/AGENTS.md  [Abrir] │
│ ┌───────────────────────────────────────────────────────────┐ │
│ │ # Como revisar                                            │ │
│ │ - Comece pelos testes.                                    │ │
│ │ - Aponte o arquivo e a linha.                             │ │
│ │                                                           │ │
│ └───────────────────────────────────────────────────────────┘ │
│ ≈ 1.240 tokens · 0,6% da janela do Claude Sonnet (200 mil)    │
│                                      [Descartar] [Salvar]     │
└───────────────────────────────────────────────────────────────┘
```

- **Editor**: `<textarea>` nativo, `--font-mono` `--text-sm` (Markdown é texto; mono ajuda a alinhar listas e código), altura que cresce com o conteúdo até a área visível e depois rola, `spellcheck` ligado, `wrap="soft"`. `Tab` insere dois espaços; `Esc` e depois `Tab` saem do campo (dito na dica oculta `instructions.editor.a11yHint`, ligada por `aria-describedby`: "Tab insere espaços. Para sair do editor, aperte Esc e depois Tab."). Sem realce, sem barra de formatação, sem editor de terceiros.
- **Pré-visualizar**: `ToggleGroup` feito com dois `<input type="radio">` (padrão do período em Custos, M1). Renderiza com o `Markdown` da conversa (já carregado: peso zero), com as mesmas regras de segurança (M1 §5.6.7: sem HTML, sem imagem remota, links `javascript:` viram texto). `Ctrl+Shift+P` alterna.
- **Caminho** do arquivo em mono + botão `ghost` "Abrir pasta". Mostra que é um arquivo de verdade (ADR-06): dá para versionar e outros programas leem.
- **Contagem de tokens**: enquanto digita, estimativa local (caracteres ÷ 4, arredondada para dezenas) com "≈"; ao salvar, o número exato do núcleo para o modelo padrão (C-4), sem "≈". Texto `instructions.tokens` → "≈ {{tokens}} tokens · {{percent}} da janela do {{model}} ({{window}})". Sem modelo: "≈ {{tokens}} tokens".
  - Acima de 10% da janela: o texto ganha ícone `TriangleAlert` `--warning` e `instructions.tokens.heavy` → "Instruções longas ocupam espaço em toda mensagem e encarecem cada resposta. Considere mover detalhes para memórias pesquisáveis."
- **Vazio** (arquivo vazio ou inexistente): no lugar do editor, texto `instructions.empty.body` → "Instruções dizem ao agente como trabalhar: tom, regras, o que evitar. Ele lê este texto no começo de toda conversa." e dois botões: "Escrever do zero" (`instructions.empty.blank`) e "Começar com um roteiro" (`instructions.empty.template`), que preenche:
  ```
  # Papel
  (o que este agente faz, em uma ou duas frases)

  # Como trabalhar
  - 

  # O que evitar
  - 
  ```
  (texto escrito para o Optimuslyss; o en tem a versão própria em `instructions.template`).
- **Salvar**: como 5.4 (barra só com alteração, `Ctrl+S`). Salvar grava o arquivo pelo núcleo; "Descartar" volta ao conteúdo do disco.
- **Arquivo mudou fora do app** (C-5): ao focar a aba ou ao salvar, se o arquivo no disco não é mais o que foi carregado:
  - sem alteração local: recarrega sozinho e anuncia `instructions.reloaded` → "As instruções foram atualizadas a partir do arquivo."
  - com alteração local: `Banner warning` `instructions.conflict.body` → "O AGENTS.md mudou fora do app depois que você começou a editar." com "Usar o do disco" (descarta o seu) e "Manter o meu" (sobrescreve o disco). Nenhum dos dois é o padrão.
- **Limite**: 64 KiB (C-4). Passou: `instructions.tooLarge` → "As instruções passam de 64 KB. Encurte o texto para salvar." e salvar desabilitado.

| Estado | Visual |
|---|---|
| Carregando | `Skeleton` bloco de 8 linhas |
| Erro ao ler | `Banner danger` com `errors.file_unreadable` e "Tentar de novo" |
| Salvando | Botão em carregamento; editor continua editável |
| Erro ao salvar | `Banner danger` com `errors.<code>`; o texto continua no editor, nada se perde |

### 5.6 Aba Memória (EST-03)

**Objetivo:** ver e corrigir o que o agente lembra, e entender por que umas memórias contam sempre e outras não.

```
┌───────────────────────────────────────────────────────────────┐
│ 🔒 Só a Revisora lê estas memórias. Outros agentes não.        │
│                                                               │
│ Essenciais                                 820 de 1.500 tokens │
│ O agente lê sempre, em toda conversa.  ▓▓▓▓▓▓▓▓░░░░░░  [?]     │
│ ┌───────────────────────────────────────────────────────────┐ │
│ │ O Jean prefere respostas curtas e em português.           │ │
│ │ você · fixada · 12 dez                 [Editar] [⋯]       │ │
│ ├───────────────────────────────────────────────────────────┤ │
│ │ Testes deste repositório rodam com pnpm test.             │ │
│ │ agente · 14 dez                        [Editar] [⋯]       │ │
│ └───────────────────────────────────────────────────────────┘ │
│                                                               │
│ Pesquisáveis (128)                        [Buscar…         ]   │
│ O agente procura quando precisa.                               │
│ ┌───────────────────────────────────────────────────────────┐ │
│ │ O cliente X usa o fuso de Lisboa.                         │ │
│ │ agente · 2 dez                         [Editar] [⋯]       │ │
│ └───────────────────────────────────────────────────────────┘ │
│                         [Carregar mais]                       │
│                                          [+ Nova memória]     │
└───────────────────────────────────────────────────────────────┘
```

**Faixa de isolamento** (topo, `--text-sm`, ícone `Lock`, sem cor de alerta): `memory.isolation` → "Só {{agent}} lê estas memórias. Outros agentes não."

**Explicação essencial × pesquisável.** Cada seção tem uma linha de subtítulo e um botão `?` (`IconButton` `CircleHelp`, "Como funciona a memória") que abre um `Popover` com:
- `memory.help.title` → "Essenciais e pesquisáveis"
- `memory.help.core` → "**Essenciais**: o agente lê sempre, no começo de toda conversa. Use para o que ele não pode esquecer: como você gosta de trabalhar, regras fixas, nomes. Como entram em toda mensagem, ocupam espaço e custam tokens, por isso há um limite."
- `memory.help.recall` → "**Pesquisáveis**: ficam guardadas e o agente procura quando o assunto aparece. Não há limite de quantidade, mas ele pode não achar uma se a conversa não der a pista."
- `memory.help.who` → "O agente cria e corrige memórias sozinho durante a conversa. Memórias que você fixa, ele não altera."

**Orçamento das essenciais**: texto `memory.core.budget` → "{{used}} de {{budget}} tokens" (`tabular-nums`) + barra fina (4 px, `aria-hidden`, cor `--primary`; acima de 100% a parte excedente em `--warning` com padrão de listras diagonais, para não depender de cor). O valor do orçamento é editável num link `memory.core.budget.edit` → "Mudar limite" (`Popover` com `<input type="number">` de 200 a 8.000, passo 100; padrão 1.500, SRS §10.1).
- **Acima do limite** (C-6): `Banner warning` `memory.core.over` → "As essenciais passam do limite em {{over}} tokens. As que não couberem ficam de fora da próxima conversa. Mova alguma para pesquisável ou aumente o limite." As memórias que ficariam de fora levam o rótulo `memory.core.excluded` → "fica de fora" (ícone `EyeOff` + texto).

**Item de memória** (`<li>` numa `<ul>` por seção):
- Corpo (até 1.000 caracteres, SRS §5), `--text-base`, quebra normal; acima de 4 linhas, corta com "Mostrar tudo" (`<details>`).
- Metadados `--text-xs` `--muted-foreground`: autor (`memory.author.agent` → "agente" / `memory.author.user` → "você"), "fixada" quando `user_locked` (ícone `Pin` + texto), data relativa curta (M1 `format.ts`), "editada" se mudou depois de criada.
- Ações: `Editar` (`ghost sm`) e menu `⋯`: "Tornar essencial" / "Tornar pesquisável", "Fixar (o agente não altera)" / "Soltar", "Apagar".
- **Editar** é na própria linha: o texto vira `<textarea>` com o conteúdo, contador `{{n}}/1000` a partir de 900, "Cancelar" e "Salvar"; `Ctrl+Enter` salva, `Esc` cancela. Editar uma memória do agente a marca como fixada por você (o agente passa a não alterar), e a linha diz isso: `memory.edit.locksHint` → "Ao salvar, ela fica fixada: o agente não altera o que você corrigiu."
- **Apagar**: sem diálogo para um item (é reversível por 10 s): a linha some e entra no lugar a faixa `memory.deleted` → "Memória apagada." com "Desfazer" (`memory.undo`) por 10 s; o apagar só vai ao núcleo depois disso ou ao sair da tela (C-7). O foco vai para o "Desfazer"; depois do prazo, para o item seguinte.
- **Mover entre seções**: a linha sai de uma lista e entra na outra; o foco fica no botão `⋯` da linha na nova posição; `role="status"`: `a11y.memory.movedCore` → "Movida para essenciais." / `a11y.memory.movedRecall` → "Movida para pesquisáveis."

**Nova memória**: botão `secondary` "Nova memória" (`memory.new`) abre, no topo da seção Pesquisáveis, a mesma edição em linha com um `<input type="checkbox">` "Essencial (o agente lê sempre)". Criada pelo usuário = autor "você", fixada.

**Busca** (só nas pesquisáveis; as essenciais são poucas e já estão à vista): campo `memory.search` → "Buscar nas memórias", começa a partir de 2 letras, espera 200 ms depois da última tecla, usa a mesma busca do agente (FTS5, C-8), destaca os termos com `<mark>` (fundo `--accent-soft`, texto `--foreground`). `Ctrl+F` foca o campo nesta aba. Resultado: `role="status"` "{{count}} memórias encontradas". Paginação "Carregar mais" (50 por vez), sem rolagem infinita.

| Estado | Visual / texto |
|---|---|
| Carregando | `Skeleton` de 3 linhas por seção |
| Sem essenciais | `memory.core.empty` → "Nenhuma memória essencial. Fixe aqui o que o agente deve lembrar sempre." |
| Sem pesquisáveis | `memory.recall.empty` → "O agente ainda não guardou nada. Ele cria memórias durante as conversas, ou você cria em “Nova memória”." |
| Busca sem resultado | `memory.search.none` → "Nada encontrado para “{{query}}”." |
| Erro | `Banner danger` + "Tentar de novo" |
| Agente arquivado | Tudo em leitura; "Nova memória", Editar e `⋯` ocultos |
| Memória alterada pelo agente enquanto a tela está aberta (evento C-9) | A linha atualiza no lugar; se estava em edição, não sobrescreve: mostra abaixo `memory.changedWhileEditing` → "O agente mudou esta memória enquanto você editava. Ao salvar, vale o seu texto." |

#### 5.6.1 Aviso de compactação (na conversa)

A compactação é do contexto da conversa, não da memória, mas é onde o usuário percebe "o agente esqueceu". Por isso fica junto do assunto memória e aparece na conversa (5.10):

- **Antes**: no cabeçalho da conversa, à direita do modelo, um medidor só aparece a partir de 60% da janela: `chat.context.meter` → "Contexto {{percent}}" com `Hint` `chat.context.meterHint` → "Quanto da janela do modelo esta conversa já ocupa. Em 75%, o app resume o começo da conversa para continuar."
- **Quando acontece**: divisor na conversa, como o "modelo trocado" do M1: ícone `FoldVertical` + `chat.compacted` → "Conversa resumida para caber na janela do modelo. As memórias essenciais continuam inteiras." e `<details>` "Ver resumo" com o texto do resumo (C-10). `role="status"`: "Conversa resumida."
- **Freio** (2 resumos seguidos sem ganhar 20%, SRS §10.1): erro do turno `errors.compaction_stalled` (seção 9) com ações "Nova conversa" e "Trocar modelo".
- **Sem modelo utilitário**: a compactação fica desligada; no lugar do medidor a 75%, `Banner info` uma vez por conversa: `chat.context.noUtility` → "Esta conversa está perto do limite do modelo e não há modelo utilitário para resumi-la." com "Escolher modelo utilitário" (vai a 5.13).

### 5.7 Aba Permissões (EST-04)

**Objetivo:** dizer em uma olhada o que o agente pode tocar, e ampliar com consciência.

```
┌───────────────────────────────────────────────────────────────┐
│ Pastas                                                        │
│ O agente só lê e edita o que está nesta lista.                │
│ ┌───────────────────────────────────────────────────────────┐ │
│ │ ~/…/agents/revisora   [padrão]      ☑ Ler  ☑ Editar   🔒  │ │
│ │ ~/projetos/site       [você]        ☑ Ler  ☐ Editar  [⋯]  │ │
│ │ ~/Documentos/notas    [você]        ☑ Ler  ☐ Editar  [⋯]  │ │
│ └───────────────────────────────────────────────────────────┘ │
│ [+ Adicionar pasta]                                           │
│                                                               │
│ Comandos                                                      │
│ [ ] Pode rodar comandos no terminal                           │
│     Rodar sem perguntar:  pnpm test ×   git status ×  [+]     │
│     Isolamento: ◐ parcial  [Por quê?]                         │
│                                                               │
│ Pedir confirmação antes de                                    │
│ ☑ Apagar arquivos                                             │
│ ☑ Editar arquivos fora da pasta do agente                     │
│ ☑ Rodar comando fora da lista acima                           │
│ ☑ Rodar comando que usa a internet                            │
└───────────────────────────────────────────────────────────────┘
```

#### 5.7.1 Pastas

- Tabela real (`<table>`, `<caption>` oculta "Pastas que o agente pode acessar", `<th scope="col">` Pasta / Origem / Ler / Editar / Ações).
- **Pasta do agente**: primeira linha, sempre ler e editar, caixas desabilitadas, ícone `Lock` com `Hint` `perms.folder.own` → "A pasta do agente está sempre liberada: as instruções moram nela." Não pode ser removida.
- **Origem** (`Badge neutral`): `perms.origin.default` → "padrão", `perms.origin.user` → "você", `perms.origin.project` → "projeto" (só a partir do M3; o rótulo já existe).
- **Ler / Editar**: `<input type="checkbox">` com rótulo visível. "Editar" implica "Ler": marcar Editar marca Ler; desmarcar Ler desmarca Editar. Cada caixa tem nome acessível completo: "Editar ~/projetos/site".
- **Ações** `⋯`: "Remover pasta" (`perms.folder.remove`), "Abrir no gerenciador de arquivos".
- **Adicionar pasta** (`perms.folder.add` → "Adicionar pasta"): seletor de pasta do sistema → nova linha com **Ler** marcado e **Editar** desmarcado (o mínimo) → confirmação nativa (5.7.6). No navegador (modo servidor, M7) não há seletor: abre um campo de caminho absoluto (`perms.folder.pathLabel` → "Caminho da pasta").
- Pasta já na lista: o núcleo junta; a interface avisa `perms.folder.exists` → "Essa pasta já está na lista." e destaca a linha.
- Pasta dentro de outra já liberada: aceita (pode ter permissão diferente, ex.: ler o projeto, editar só `src`); a mais específica vale (C-11). Hint na linha: `perms.folder.nested` → "Dentro de {{parent}}: vale a regra desta linha."
- Pasta recusada pelo núcleo (lista de negação embutida: credenciais de CLI, pastas do sistema, a própria pasta de dados do app, SRS §8.3) → `errors.path_forbidden` com o motivo. Pasta que não existe mais: linha com `StatusLabel error` "não encontrada" e ação "Remover".
- **Reduzir** (desmarcar, remover) vale na hora, sem confirmação, com `role="status"` `perms.saved` → "Permissões atualizadas." **Ampliar** (adicionar, marcar Editar) passa pela confirmação nativa.

#### 5.7.2 Comandos

- `<input type="checkbox" role="switch">` (padrão do interruptor do M1) `perms.exec.toggle` → "Pode rodar comandos no terminal". Desligado por padrão. Ligar é ampliar → confirmação nativa.
- Ligado, aparece "Rodar sem perguntar" (`perms.exec.allowlist`): lista de padrões como fichas (`Badge` + botão `X` com nome "Remover {{pattern}}") e um campo para adicionar (`perms.exec.addPattern` → "Comando, ex.: pnpm test"). Padrão é o começo do comando, palavra por palavra (`git status` casa `git status -s`, não `git push`) (C-12). Hint: `perms.exec.allowlistHint` → "Comandos que começam assim rodam direto. Os outros pedem confirmação, se a opção abaixo estiver ligada."
- Adicionar padrão é ampliar → confirmação nativa. Padrões vazios ou só com `*` são recusados: `perms.exec.patternTooBroad` → "Esse padrão libera qualquer comando. Escreva pelo menos o nome do programa."
- Os comandos rodam com a pasta do agente como pasta atual e enxergam só as pastas da lista acima (sandbox, ADR-07). Texto fixo: `perms.exec.scope` → "Os comandos só enxergam as pastas da lista acima."

#### 5.7.3 Pedir confirmação antes de

Quatro `<input type="checkbox">`, todos marcados por padrão (SRS §11.3):

| Chave | pt-BR |
|---|---|
| `perms.approve.delete` | Apagar arquivos |
| `perms.approve.writeOutside` | Editar arquivos fora da pasta do agente |
| `perms.approve.execUnlisted` | Rodar comando fora da lista acima |
| `perms.approve.execNetwork` | Rodar comando que usa a internet |

- Desmarcar é ampliar → confirmação nativa. Marcar vale na hora.
- Nota fixa abaixo (`perms.approve.taint`): "Mesmo desmarcado, o app pede confirmação quando a conversa acabou de ler conteúdo de fora (uma página, um servidor MCP remoto), porque esse conteúdo pode tentar enganar o agente." (SRS §11.1, T1.)
- As regras criadas por "Sempre neste agente" (5.8) aparecem aqui embaixo, numa lista `perms.approve.rules` → "Liberado por você em aprovações", cada uma com texto ("Apagar arquivos em ~/projetos/site/tmp") e botão "Remover".

#### 5.7.4 Isolamento

Só aparece com comandos ligados (sem comandos, o núcleo confere cada acesso de arquivo e o nível não muda nada para o usuário). Linha com `StatusLabel` + botão `ghost sm` "Por quê?" que abre um `<details>` em linha (não popover: o texto é longo e precisa ser lido por inteiro).

| Nível (genérico) | Selo | Texto curto | "Por quê?" |
|---|---|---|---|
| `full` | `ShieldCheck` + `perms.isolation.full` → "Isolamento completo" | `perms.isolation.full.short` → "Os comandos não alcançam nada fora das pastas liberadas." | `perms.isolation.full.why` → "O sistema (Landlock, kernel {{kernel}}) impede que os comandos abram arquivos fora da lista e que peçam a outros programas para agir por eles." |
| `partial` | `ShieldHalf` + `perms.isolation.partial` → "Isolamento parcial" (`--warning`) | `perms.isolation.partial.short` → "Os comandos não abrem arquivos fora das pastas, mas ainda podem pedir a outro programa que faça isso." | por motivo (C-13): `perms.isolation.partial.kernel` → "Seu kernel é o {{kernel}}. O isolamento completo exige o 7.1 ou mais novo: antes dele, um comando pode falar com programas que já estão rodando na sua sessão (como o D-Bus) e pedir que eles ajam fora das pastas. Atualizar o kernel resolve." · `perms.isolation.partial.container` → "O app roda num contêiner cujo kernel ({{kernel}}) é anterior ao 7.1." |
| `unavailable` | `ShieldOff` + `perms.isolation.none` → "Sem isolamento do sistema" (`--warning`) | `perms.isolation.none.short` → "O app confere cada arquivo que o agente pede, mas os comandos rodam sem barreira do sistema." | `perms.isolation.none.windows` → "No Windows, o app limita os comandos com um Job Object, que não impede o acesso a arquivos. Ligue comandos só para agentes em que você confia." · `perms.isolation.none.oldKernel` → "Seu kernel ({{kernel}}) não tem Landlock." |

- Não bloqueia nada (roadmap: "rotular sempre; não bloquear").
- O mesmo selo (só ícone + palavra: "parcial", "sem isolamento") aparece na linha de metadados do cabeçalho do agente quando comandos estão ligados e o nível não é `full`. Em `full` não aparece (sem ruído quando está tudo bem).
- Ao ligar comandos num nível que não é `full`, a confirmação nativa inclui a frase curta do nível (5.7.6).

#### 5.7.5 Estados da aba

| Estado | Visual |
|---|---|
| Carregando | `Skeleton` de tabela (3 linhas) e de duas seções |
| Salvando uma mudança | a caixa alterada fica `aria-busy` e desabilitada até o núcleo responder (< 200 ms esperado; sem spinner) |
| Confirmação nativa aberta | a aba inteira fica `inert` com a faixa `perms.confirming` → "Confirme na janela do sistema…" |
| Confirmação cancelada | volta ao estado anterior, `role="status"` `perms.cancelled` → "Nada mudou." |
| Erro | `Banner danger` + valor anterior restaurado |
| Navegador sem confirmação nativa (modo servidor antes do M7) | ampliar fica desabilitado com `perms.nativeOnly` → "Ampliar permissões só pelo app no computador." Reduzir funciona |
| Agente arquivado | tudo em leitura |

#### 5.7.6 Confirmação nativa (ampliar)

Janela do sistema (plugin de diálogo do Tauri, já usado no M1 para `provider.remove`). O texto é montado **pelo núcleo** a partir do pedido (a webview não escolhe o que a janela diz; C-15). Modelo de texto, para o núcleo traduzir:

- Título: `native.grant.title` → "Ampliar permissões de {{agent}}?"
- Corpo, uma linha por mudança:
  - `native.grant.read` → "Ler {{path}}"
  - `native.grant.write` → "Editar {{path}}"
  - `native.grant.exec` → "Rodar comandos no terminal ({{isolation}})"
  - `native.grant.pattern` → "Rodar sem perguntar: {{pattern}}"
  - `native.grant.noApproval` → "Não pedir confirmação para: {{what}}"
- Botões: `native.grant.allow` → "Permitir" / `native.grant.cancel` → "Cancelar" (padrão: Cancelar).

### 5.8 Cartão de aprovação (na conversa)

**Objetivo:** decidir em 5 s, com o que importa à vista, e não ser perguntado de novo à toa.

Aparece **dentro da resposta do agente**, no ponto em que ele parou, como um passo especial (5.10.3). Não é diálogo modal: o usuário pode rolar, ler o contexto e até trocar de conversa; o turno espera.

```
┌─ ◆ A Revisora quer apagar 3 arquivos ───────────────────────────┐
│ Onde     ~/projetos/site/tmp                                    │
│          cache-01.json, cache-02.json, build.log                 │
│ Por quê  "Limpar arquivos temporários antes do build."          │
│ Risco    ▲ Médio · apagar não dá para desfazer pelo app          │
│                                                                  │
│ [Aprovar uma vez] [Sempre em ~/projetos/site/tmp] [Negar]        │
│ Expira às 14:32 se ninguém responder.                            │
└──────────────────────────────────────────────────────────────────┘
```

Estrutura (`<section aria-labelledby>` com `h4`, borda 1 px `--border-strong`, borda esquerda 3 px `--primary`, fundo `--surface`):

- **Título** (`approval.title.<action>`), verbo + objeto, com o nome do agente:

| Ação (genérica, C-14) | Chave | pt-BR |
|---|---|---|
| `delete` | `approval.title.delete` | {{agent}} quer apagar {{count}} arquivo(s) (`_one`: "um arquivo") |
| `write_outside` | `approval.title.writeOutside` | {{agent}} quer editar {{count}} arquivo(s) fora da pasta dele |
| `exec_unlisted` | `approval.title.exec` | {{agent}} quer rodar um comando |
| `exec_network` | `approval.title.execNetwork` | {{agent}} quer rodar um comando que usa a internet |
| `mcp_tool` (com aprovação por contaminação) | `approval.title.mcp` | {{agent}} quer usar {{tool}} de {{server}} |

- **Onde** (`approval.where`): pasta em mono; até 5 arquivos listados, depois "e mais {{count}}" (`approval.more`) que abre `<details>` com a lista inteira. Comando: a linha de comando inteira em bloco mono, quebrando, nunca cortada (é o que vai rodar), e a pasta onde roda.
- **Por quê** (`approval.why`): o motivo que o agente deu, entre aspas, em itálico, com o rótulo oculto "motivo dado pelo agente (pode não ser verdade)". Sem motivo: linha omitida. Nunca o texto do agente define o título, o onde ou o risco (vêm do núcleo).
- **Risco** (`approval.risk`): ícone + palavra + uma frase do porquê. Calculado pelo núcleo (C-14):

| Nível | Ícone | Texto | Exemplos de frase |
|---|---|---|---|
| `low` | `Circle` | `approval.risk.low` → "Baixo" | "Dentro da pasta do agente." |
| `medium` | `TriangleAlert` (`--warning`) | `approval.risk.medium` → "Médio" | `approval.risk.reason.noUndo` → "apagar não dá para desfazer pelo app" · `approval.risk.reason.unlisted` → "comando fora da lista liberada" |
| `high` | `OctagonAlert` (`--destructive`) | `approval.risk.high` → "Alto" | `approval.risk.reason.outside` → "fora da pasta do agente" · `approval.risk.reason.network` → "pode enviar seus arquivos para a internet" · `approval.risk.reason.taint` → "a conversa acabou de ler conteúdo de fora, que pode ter instruído o agente" |

- **Botões** (nunca há botão padrão; Enter sem foco num botão não faz nada):
  - `approval.once` → "Aprovar uma vez" (`primary`)
  - `approval.always` → "Sempre em {{scope}}" (`secondary`). O escopo é **o mais estreito que cobre o pedido** (C-14): a pasta (não a pasta pai), o padrão do comando (o programa + subcomando, ex.: `pnpm test`), a ferramenta MCP. O rótulo diz o escopo; se não couber, `approval.always.short` → "Sempre neste agente…" e o escopo vai na confirmação nativa. Passa pela confirmação nativa (é ampliar). Some quando o risco é `high` por contaminação (`taint`): isso não pode virar regra.
  - `approval.deny` → "Negar" (`ghost`, por último).
- **Prazo**: `approval.expires` → "Expira às {{time}} se ninguém responder." (hora local, não contagem regressiva: nada pisca). Prazo vem do núcleo (C-14).
- **Vários pedidos no mesmo turno**: o núcleo junta ações do mesmo tipo no mesmo turno num único cartão (o "3 arquivos" acima) (C-14). Pedidos de tipos diferentes ficam um embaixo do outro; o turno espera todos.
- **Não cansar**: ações dentro da permissão e fora da lista de confirmação nunca pedem (5.7.3); "Sempre" lembra a decisão; o mesmo pedido negado não volta no mesmo turno (o núcleo responde "negado" ao agente sem perguntar de novo, C-14); a lista do cartão é curta e o detalhe fica atrás de `<details>`.

**Onde mais aparece:**
- Badge no item Conversas do rail e ponto na conversa da lista e no agente (4.1, 5.1).
- Na conversa aberta com pedido fora da área visível: pílula fixa acima do compositor `approval.jump` → "Pedido de aprovação ↑" que rola até o cartão e põe o foco no título dele (mesma posição e estilo do "Ir ao fim" do M1).
- `Ctrl+Shift+A` leva ao pedido pendente mais antigo, em qualquer tela (abre a conversa).
- Notificação do sistema quando a janela não está em foco: fica para o M3 junto da caixa única (PRJ-04); no M2, o título da janela com "(1)" basta (C-16, pergunta 4).

**Acessibilidade do cartão:**
- Quando chega, anúncio **assertivo** uma vez, numa região `aria-live="assertive"` separada (a única do app): `a11y.approval.requested` → "{{agent}} pede aprovação: {{title}}. Ctrl+Shift+A para ir até o pedido." O foco **não** se move sozinho (o usuário pode estar digitando).
- Ao chegar com `Ctrl+Shift+A` ou pela pílula, o foco vai para o `h4` do cartão (`tabindex="-1"`), não para um botão (evita aprovar por reflexo com Enter).
- Os botões têm nome completo: "Aprovar uma vez: apagar 3 arquivos em ~/projetos/site/tmp".
- Ao decidir, o foco vai para o resumo de uma linha que substitui o cartão.

### 5.9 Auditoria

**Objetivo:** responder "o que este agente fez?" e "o que foi barrado?" sem ler log técnico.

Duas entradas para o **mesmo componente** `AuditView`:
- Aba **Atividade** do agente (`/agents/<id>/activity`): filtro de agente fixo e oculto.
- **Configurações → Auditoria** (`/settings/audit`): todos os agentes, com filtro de agente.

```
┌───────────────────────────────────────────────────────────────────────┐
│ [Hoje|7 dias|30 dias|Tudo]  Decisão [Tudo ▾]  Tipo [Tudo ▾]  [Buscar…] │
│                                                       [Exportar…]      │
│ ┌──────┬──────────┬──────────────────┬────────────────────┬─────────┐ │
│ │ 14:02│ Revisora │ Ler arquivo      │ ~/Documentos/x.pdf │ ⊘ Negado│ │
│ │      │          │ fora das pastas liberadas            [Ver conv.]│ │
│ │ 13:58│ Revisora │ Apagar 3 arquivos│ ~/projetos/site/tmp│ ✓ Aprovado por você │
│ │ 13:55│ você     │ Ampliou permissões│ Revisora: editar …│ ✓ Feito │ │
│ └──────┴──────────┴──────────────────┴────────────────────┴─────────┘ │
│                          [Carregar mais]                              │
│ Guardado por 180 dias. Registro íntegro.                              │
└───────────────────────────────────────────────────────────────────────┘
```

- **Filtros** (todos no estado da URL, para links como "Ver na auditoria" caírem já filtrados):
  - Período: `ToggleGroup` de rádios (Hoje, 7 dias, 30 dias, Tudo) — mesmo do painel de Custos.
  - Decisão: `<select>` `audit.filter.decision`: Tudo · Só negados (pela regra e por você) · Só aprovações · Erros.
  - Tipo: `<select>` `audit.filter.kind`: Tudo · Arquivos · Comandos · MCP · Memória · Permissões · Agentes.
  - Agente (só na versão de Configurações): `<select>` com os agentes, arquivados no fim.
  - Busca no recurso (caminho, comando, ferramenta), a partir de 3 letras, 300 ms depois da última tecla.
- **Tabela** (`<table>`, `<caption>` oculta "Registro de auditoria", `<th scope>`): Quando (hora; separadores de dia como linhas `<th scope="rowgroup">` "Hoje", "Ontem", "12 dez") · Quem (avatar 20 + nome do agente, ou "você", "o app") · Ação (frase humana, `audit.action.*`) · Recurso (mono, cortado no meio, inteiro no `title`) · Decisão.
- **Decisão** (ícone + texto sempre, C-17):

| Decisão (SRS `audit_log.decision`) | Ícone | pt-BR (`audit.decision.*`) |
|---|---|---|
| `allow` | `Check` | Permitido |
| `deny` | `Ban` (`--muted-foreground`) | Negado pela regra |
| `approved` | `UserCheck` | Aprovado por você |
| `denied_by_user` | `UserX` | Negado por você |
| `error` | `CircleAlert` (`--destructive`) | Erro |

- **Linha expandida** (clique ou Enter na linha; `aria-expanded` num botão que cobre a linha): motivo em linguagem simples (`audit.reason.*`, ex.: `audit.reason.outsideGrants` → "fora das pastas liberadas", `audit.reason.forbiddenPath` → "pasta protegida pelo app", `audit.reason.taint` → "pedido depois de ler conteúdo de fora"), hora exata com segundos e fuso, número do registro (`#{{seq}}`), e ações: "Ver conversa" (abre a conversa na resposta certa, C-17) e, para negados por pasta, "Liberar esta pasta…" (vai a Permissões com o caminho pré-preenchido; a confirmação nativa decide).
- **Ações humanas** (exemplos de `audit.action.*`): `fs.read` → "Ler arquivo", `fs.write` → "Editar arquivo", `fs.delete` → "Apagar arquivo", `exec` → "Rodar comando", `mcp.call` → "Usar ferramenta MCP", `mcp.start` → "Iniciar servidor MCP", `memory.save` → "Guardar memória", `memory.delete` → "Apagar memória", `grants.widen` → "Ampliou permissões", `grants.narrow` → "Reduziu permissões", `agent.archive` → "Arquivou agente". Ação desconhecida: o código cru em mono (nunca some).
- **Paginação**: "Carregar mais" (100 por vez, cursor), sem rolagem infinita.
- **Rodapé**: `audit.retention` → "Guardado por {{days}} dias." + estado da integridade (C-18): `audit.integrity.ok` → "Registro íntegro." (`ShieldCheck`) ou `Banner danger` `audit.integrity.broken` → "O registro foi alterado fora do app a partir do item #{{seq}}. Os itens depois dele não são confiáveis." Verificação sob demanda (botão "Verificar integridade"), não a cada abertura (custa leitura do banco inteiro).
- **Exportar…** (`audit.export`): seletor de arquivo do sistema para salvar; formato JSON Lines com os filtros atuais; conteúdo já redigido pelo núcleo (SRS §2.2). `role="status"` "Exportado {{count}} registros."

| Estado | Texto |
|---|---|
| Carregando | `Skeleton` de 6 linhas de tabela |
| Vazio sem filtro | `audit.empty` → "Nada registrado ainda. Quando o agente ler, editar, rodar algo ou for barrado, aparece aqui." |
| Vazio com filtro | `audit.emptyFiltered` → "Nada com esses filtros." + botão "Limpar filtros" |
| Erro | `Banner danger` + "Tentar de novo" |

### 5.10 Conversa: escolher o agente e ver o que ele fez

Muda pouco do M1 §5.6. O que muda:

#### 5.10.1 Escolher o agente

- **Nova conversa** (`Ctrl+N`) começa com o último agente usado. `Ctrl+Shift+N` abre a nova conversa já com o seletor de agente aberto.
- No cabeçalho da conversa, à esquerda do título: **chip do agente** (avatar 24 + nome + `ChevronDown`). Antes da primeira mensagem é um botão que abre um `Popover` com `cmdk` (igual ao seletor de modelo do M1): busca por nome e papel, item = avatar 24 + nome + papel, arquivados não aparecem. Escolher troca o agente e o modelo do compositor passa a ser o padrão dele.
- **Depois da primeira mensagem o agente fica fixo** na conversa (memória e permissões são dele). O chip vira link para o agente (`chat.agentLink` → "Abrir {{agent}}"). Quem quer outro agente abre outra conversa.
- O seletor de modelo do M1 continua: trocar vale para a conversa, e o item do modelo padrão do agente leva o rótulo `chat.model.agentDefault` → "padrão do agente".
- **Lista de conversas**: cada item ganha o avatar 20 do agente à esquerda do título. No topo da lista, `<select>` compacto `chat.list.filterAgent` → "Todos os agentes" / nome do agente (aparece só com 2 ou mais agentes ativos).
- **Estado vazio de conversa nova** (M1 5.1-C) mostra o avatar 64, o nome, o papel e a descrição do agente, e a frase `chat.empty.agent` → "Comece uma conversa com {{agent}}."

#### 5.10.2 Cabeçalho da resposta

O cabeçalho de cada resposta (M1: nome do modelo) passa a mostrar avatar 20 + nome do agente, e o modelo em `--muted-foreground` ao lado. O `h3` da mensagem vira "{{agent}} · {{model}}".

#### 5.10.3 Passos de ferramenta (`ToolStep`)

O agente nativo do M2 usa ferramentas (arquivos, comando, memória, MCP; SRS §7.6). Cada chamada aparece dentro da resposta, na ordem, como uma linha compacta entre os blocos de texto:

```
  ✓ Leu  ~/projetos/site/README.md                         ▸
  ✓ Rodou  pnpm test  · 4,2 s · saiu com 0                 ▸
  ⊘ Negado: ler ~/Documentos/contrato.pdf
     fora das pastas liberadas · [Ver na auditoria] [Liberar esta pasta…]
  ✓ Usou  search_issues  de github (MCP)                    ▸
  ◆ Guardou na memória: "Testes rodam com pnpm test"  [Ver]
```

- Linha: ícone de estado 14 px + verbo (`--text-sm` 500) + alvo (mono) + metadados (`--muted-foreground`). `▸` é um `<details>` com entrada e saída **truncadas** (primeiras 40 linhas ou 4 KB, com "Saída cortada; {{size}} no total"), já redigidas pelo núcleo.
- Estados (`step.status.*`): `running` (ícone `LoaderCircle`, verbo no gerúndio: "Lendo…", "Rodando…"), `done` (`Check`), `failed` (`CircleAlert`, mensagem curta do erro), `denied` (`Ban`, regra), `denied_by_user` (`UserX`), `waiting_approval` (vira o cartão 5.8).
- **Negado** sempre tem o motivo e duas ações: "Ver na auditoria" (abre 5.9 filtrada) e, se o motivo for pasta, "Liberar esta pasta…" (abre Permissões com o caminho; a confirmação nativa decide). `negado` usa `--muted-foreground`, não vermelho (princípio 3).
- **Memória**: "Guardou na memória", "Corrigiu memória", "Apagou memória", "Usou {{count}} memórias essenciais" (no topo da resposta, uma vez por conversa, com link "Ver" para a aba Memória).
- **MCP**: "Usou {{tool}} de {{server}}", com o selo `chat.step.mcpRemote` → "remoto" quando HTTP. Falha do servidor: `failed` com `errors.mcp_*` (seção 9).
- **Muitos passos**: a partir de 6 passos seguidos sem texto entre eles, junta num `<details>` `chat.steps.group` → "{{count}} passos" com o resumo do último visível.
- Leitor de tela: os passos **não** são anunciados (M1 §6). O status da conversa anuncia só `waiting_approval` (5.8) e o fim.

### 5.11 MCP: servidores (EST-05)

**Objetivo:** cadastrar uma vez, ver se está vivo, entender o erro sem abrir terminal.

Layout de Provedores do M1 (lista + detalhe). Lista (`nav aria-label="Servidores MCP"`): nome + transporte (`Badge` "local" para stdio, "remoto" para HTTP) + `StatusLabel`. Botão `Plus` "Adicionar servidor".

**Status** (`StatusLabel` do M1, ícone + texto):

| Estado genérico | `StatusLabel` | pt-BR (`mcp.status.*`) |
|---|---|---|
| `stopped` | `stopped` | Parado |
| `starting` / `checking` | `busy` | Iniciando… / Testando… |
| `running` / `reachable` | `ok` | Rodando · {{count}} ferramentas / Conectado · {{count}} ferramentas |
| `restarting` | `busy` | Reiniciando ({{attempt}} de 3) |
| `failed` | `error` | Com erro |
| `unreachable` | `error` | Sem resposta |
| `auth_failed` | `error` | Acesso recusado |
| `unknown` (HTTP nunca testado) | `stopped` | Não testado |

**Detalhe** (cabeçalho + seções empilhadas, não abas: são poucas e o usuário quer ver status e log juntos):

```
┌───────────────────────────────────────────────────────────────┐
│ github                  ● Rodando · 12 ferramentas            │
│ local · npx -y @modelcontextprotocol/server-github            │
│                          [Parar] [Reiniciar] [Editar] [⋯]     │
│ ───────────────────────────────────────────────────────────── │
│ Agentes que usam: [av] Revisora  [av] Assistente   (Gerenciar)│
│                                                               │
│ Ferramentas (12)                                              │
│ search_issues     Busca issues por texto                      │
│ create_issue      Cria uma issue                    ⚠ escreve │
│ …                                                             │
│                                                               │
│ Log                     [Só erros ☐] [Pausar] [Copiar] [Limpar]│
│ ┌───────────────────────────────────────────────────────────┐ │
│ │ 14:02:11 iniciado (pid 48211)                             │ │
│ │ 14:02:12 stderr: GitHub MCP Server running on stdio       │ │
│ └───────────────────────────────────────────────────────────┘ │
└───────────────────────────────────────────────────────────────┘
```

- **Ações** por estado: parado → "Iniciar" (`primary`); rodando → "Parar", "Reiniciar"; com erro → "Iniciar de novo" (`primary`) + "Ver log". HTTP: "Testar conexão". Sempre: "Editar"; `⋯` → "Remover servidor".
- **Linha de configuração**: transporte + comando e argumentos em mono (stdio) ou host da URL (HTTP; só o host e o caminho, nunca a query). Variáveis e cabeçalhos aparecem só pelo **nome**, com valor `••••` (segredo, regra do M1).
- **Erro** (estado `failed`, `unreachable`, `auth_failed`): `Banner danger` acima das seções com o texto da seção 9 (`errors.mcp_*`), a última linha de erro do processo em mono (`mcp.error.lastLine` → "Última mensagem do servidor:") e a ação.
- **Agentes que usam**: avatares + nomes (links); "Gerenciar" abre um `Popover` com caixas por agente (ligar aqui é o mesmo que na aba MCP do agente). Nenhum agente: `mcp.agents.none` → "Nenhum agente usa este servidor ainda."
- **Ferramentas**: lista (`<table>` nome mono · descrição) vinda do servidor; descrições são **dados não confiáveis** (RNF-SEG-04): mostradas como texto puro, inteiras (até 2 KiB, A-16), sem Markdown. Ferramentas que o servidor marca como de escrita/destrutivas (anotações MCP, C-19) levam `Badge` `⚠ escreve`. Sem ferramentas: `mcp.tools.none` → "O servidor não expõe ferramentas." Parado: `mcp.tools.stopped` → "Inicie o servidor para ver as ferramentas." (mostra a última lista conhecida, se houver, com "lista de {{time}}").
- **Log**: contêiner mono `--text-xs`, fundo `--surface-sunken`, altura 320 px, rola por dentro, `role="log"` com `aria-live="off"` (nada é lido sozinho) e `tabindex="0"`. Preso ao fim enquanto o usuário não rola para cima (mesma regra da conversa, M1 §5.6.5). Últimas 1.000 linhas (C-20). Linhas de stderr com prefixo `stderr:`; eventos do app (iniciado, saiu com código N, reiniciado) em `--muted-foreground`. Já redigido pelo núcleo (segredos do cofre nunca aparecem). "Só erros" filtra stderr e eventos de falha; "Pausar" congela a vista (a coleta continua); "Copiar" copia as linhas visíveis; "Limpar" limpa a vista. Vazio: `mcp.log.empty` → "Nada no log ainda."
- **Memória**: os processos dos servidores ficam fora da meta de memória ociosa e aparecem à parte (SRS §12.2): no detalhe, `mcp.memory` → "Usando {{mb}} MB" ao lado do status quando rodando (C-20).

#### 5.11.1 Adicionar ou editar servidor (diálogo)

`Dialog` 600 px. Título `mcp.add.title` → "Adicionar servidor MCP" / `mcp.edit.title` → "Editar {{name}}".

- **Tipo** (`<input type="radio">` em cartões, como o vendor do M1): `mcp.add.stdio` → "Local (programa no seu computador)" · `mcp.add.http` → "Remoto (URL)".
- **Nome** (obrigatório, único, 1–40 caracteres, letras, números, `-` e `_`; é o nome que o agente vê): `mcp.add.name.hint` → "Curto e sem espaços, ex.: github."
- **Local**:
  - Comando (`mcp.add.command` → "Comando", mono, ex.: `npx`): o programa, sem argumentos.
  - Argumentos (`mcp.add.args` → "Argumentos, um por linha", `<textarea>` mono): um por linha, para não haver dúvida de aspas e espaços.
  - Variáveis de ambiente (`mcp.add.env` → "Variáveis de ambiente"): linhas nome + valor, "Adicionar variável". **Todo valor é tratado como segredo** (vai para o cofre, EST-05): campo `type="password"` com "Mostrar" (`aria-pressed`), e depois de salvo vira `••••` + 4 últimos, como a API key do M1. Editar um servidor mostra os nomes e "Substituir valor".
  - Iniciar (`<input type="radio">`): `mcp.add.start.onDemand` → "Quando um agente precisar (para depois de 10 min sem uso)" (padrão; poupa memória) · `mcp.add.start.always` → "Sempre que o app abrir".
  - Nota fixa com ícone `TerminalSquare`: `mcp.add.stdio.warning` → "Este programa vai rodar no seu computador com as permissões do app. Só adicione servidores de fontes em que você confia." (C-21: o processo do servidor roda isolado?)
  - Botão: "Salvar e iniciar" (`primary`) → **confirmação nativa** com a linha de comando inteira (`native.mcp.title` → "Rodar este programa como servidor MCP?" + comando e argumentos) → inicia → fecha o diálogo e abre o detalhe com o log. Falha ao iniciar **não** desfaz o cadastro: o detalhe mostra o erro e o log (o usuário corrige em "Editar").
- **Remoto**:
  - URL (`mcp.add.url` → "URL do servidor"): exige `https://`; `http://` só para `localhost`/`127.0.0.1`, senão `mcp.add.url.insecure` → "Use https:// para servidores fora deste computador. Por http a conexão e o segredo viajam sem proteção." (bloqueia salvar).
  - Cabeçalhos (`mcp.add.headers` → "Cabeçalhos (ex.: Authorization)"): nome + valor, valores como segredo (mesma regra das variáveis).
  - Botão: "Testar e salvar" (padrão do M1 em Provedores): conecta, lista ferramentas; ok → salva e abre o detalhe; erro → fica no diálogo com o erro e `mcp.add.nothingSaved` → "Nada foi salvo."
- **Editar** um servidor em uso, rodando: salvar reinicia; o diálogo avisa `mcp.edit.restart` → "Salvar reinicia o servidor. Respostas em curso que usam ele podem falhar."
- **Remover**: `ConfirmDialog` `mcp.remove.title` → "Remover {{name}}?" · `mcp.remove.body` → "O servidor é parado e desligado de {{count}} agente(s): {{agents}}. Os segredos dele são apagados do cofre." · botão `destructive` "Remover".

#### 5.11.2 Aba MCP do agente

- Lista de todos os servidores cadastrados, cada um com `<input type="checkbox" role="switch">` "Usar neste agente" + `StatusLabel` + transporte.
- Ligado: `<details>` "Ferramentas ({{allowed}} de {{total}})" com uma caixa por ferramenta (todas marcadas por padrão; `tool_allow` do SRS §5). "Marcar todas" / "Desmarcar todas". A lista vem da última conhecida; servidor nunca iniciado: `mcp.agent.toolsUnknown` → "Inicie o servidor uma vez para escolher ferramentas. Até lá, todas ficam liberadas." com botão "Iniciar".
- Ligar um servidor é ampliar → confirmação nativa (`native.grant.mcp` → "Usar o servidor MCP {{server}} ({{count}} ferramentas)").
- Servidor remoto ligado: nota `mcp.agent.remoteTaint` → "Conteúdo deste servidor vem de fora: depois de usá-lo numa conversa, ações de risco pedem confirmação."
- Vazio: `mcp.agent.empty` → "Nenhum servidor MCP cadastrado." + botão "Adicionar servidor" (abre 5.11.1 e volta para cá).

### 5.12 Alterações não salvas

`ConfirmDialog` ao sair de Perfil ou Instruções com alteração (trocar de aba, de agente, de módulo, fechar a janela):
- `unsaved.title` → "Salvar as alterações?"
- `unsaved.body` → "Você mudou {{what}} de {{agent}} e ainda não salvou."
- Botões: "Salvar" (`primary`), "Descartar" (`ghost`), "Cancelar" (foco inicial).

Memória e Permissões salvam item a item, então nunca têm alteração pendente.

### 5.13 Configurações: modelo utilitário e auditoria

Duas seções novas em Configurações (M1 §5.8), mesmo formato:

- **Modelo utilitário** (`settings.utility.title`): `ModelPicker` filtrado a provedores por API e locais (SRS §8.4, regra de tipo), com "Nenhum" (`settings.utility.none`). Texto `settings.utility.hint` → "Usado para resumir conversas longas. Um modelo local ou barato basta. Sem ele, conversas que enchem a janela do modelo param com um aviso." Escolha confirmada em `role="status"`.
- **Auditoria** (`settings.audit.title`): o `AuditView` inteiro (5.9) na própria página, rota `/settings/audit`, e o campo de retenção `settings.audit.retention` → "Guardar por" `<select>` 30, 90, 180 (padrão), 365 dias.

---

## 6. Avatares

### 6.1 Direção visual

**Retratos geométricos de busto, ao estilo de cartaz suíço:** cada agente é uma figura de cabeça e ombros montada com 3 a 6 formas chapadas (círculos, retângulos, arcos), sem rosto realista: no máximo um ou dois traços (óculos, sobrancelha, linha de boca) para dar atitude. Cada papel tem **um objeto-atributo** grande e legível (o esquadro do arquiteto, a lupa do revisor) que identifica o papel mesmo a 24 px.

Por quê:
- Tem personalidade sem "cara de IA": nada de robô, circuito, brilho, gradiente, neon, olhos luminosos, partículas, rostos fotográficos ou 3D de plástico.
- Combina com o app: chapado, poucas cores, o petróleo como cor de assinatura, contorno nenhum, muito espaço.
- Lê em 20 px: silhueta forte e um objeto grande; sem detalhes finos que viram ruído.
- Comprime muito: áreas chapadas sem textura dão WebP de poucos KB.
- Neutro quanto a gênero, idade e etnia: pele em tons da paleta (não realistas), cabelos e roupas como formas; variedade de silhuetas entre os 16, sem estereótipo de papel.

### 6.2 Regras técnicas

| Item | Regra |
|---|---|
| Quantidade | 16 (um por papel da 6.3) |
| Composição | Quadrado 1:1; figura centralizada, ombros encostando na base, cabeça ocupando o terço do meio; 8% de margem livre em cima e dos lados; fundo chapado de **uma** cor da paleta |
| Paleta (sRGB) | Petróleo `#006A78` · Petróleo claro `#6DC4CE` · Névoa `#E0F2F6` · Grafite `#2A3138` · Papel `#EFEBE3` · Areia `#D8C9AE` · Terracota `#B4664B` · Ocre `#C69A3E` · Sálvia `#8FA88F`. Petróleo, Petróleo claro e Névoa vêm dos tokens `--primary`, `--primary` escuro e `--accent-soft`. Cada avatar usa no máximo 4 cores, sempre com Petróleo ou Grafite presente |
| Contraste | Figura contra o fundo ≥ 3:1 (objeto gráfico, WCAG 1.4.11) |
| Geração | Mestre 1024 × 1024 PNG, fora do repositório (pasta de trabalho do Atlas) |
| Entrega no repositório | 256 × 256 **WebP**, qualidade 80, sem metadados (EXIF/XMP removidos), sRGB, sem transparência. Meta ≤ 10 KB por arquivo, teto 16 KB; conjunto ≤ 160 KB |
| Caminho | `web/public/avatars/<id>.webp` (servido como arquivo; nunca importado no JS, para não ir para o pacote nem para a memória antes de aparecer) |
| Licença | Cada arquivo dedicado ao **domínio público pela CC0 1.0 Universal**. `web/public/avatars/LICENSE` com o texto da CC0 1.0 e `web/public/avatars/README.md` com: gerador e modelo usados, data, o prompt de cada arquivo (6.4), quem gerou, e a frase "Estes avatares foram gerados para o Optimuslyss e dedicados ao domínio público (CC0 1.0). Não contêm material do OpenBot nem de terceiros." Antes do commit, conferir nos termos do gerador que a saída pode ser dedicada ao domínio público (RNF-OSS-10; decisão do vault de 2026-12-16) e registrar o link dos termos no README |
| Pós-processo | Recortar ao quadrado, reduzir com filtro Lanczos, converter (`cwebp -q 80 -m 6 -metadata none`), conferir a 20 px e a 256 px nos temas claro e escuro, conferir que não há texto, letra, assinatura ou marca d'água |
| Revisão | Os 16 lado a lado numa grade: mesma espessura de forma, mesma altura de ombro, mesma escala de cabeça; refazer o que destoar |

### 6.3 O conjunto

| `id` | Nome do avatar (pt-BR / en) | Papel sugerido (`agents.roles.*`) | Fundo | Atributo |
|---|---|---|---|---|
| `generalist` | Generalista / Generalist | Generalista | Névoa | caneca e um bloco de notas |
| `architect` | Arquitetura / Architecture | Arquiteto | Papel | esquadro grande |
| `developer` | Programação / Development | Programador | Grafite | colchetes de código como broche e fone no pescoço |
| `reviewer` | Revisão / Review | Revisor | Areia | lupa grande na frente de um olho |
| `researcher` | Pesquisa / Research | Pesquisador | Sálvia | pilha de livros e uma luneta pequena |
| `writer` | Escrita / Writing | Escritor | Papel | caneta-tinteiro grande |
| `designer` | Design / Design | Designer | Névoa | três círculos de cor sobrepostos (paleta) |
| `analyst` | Análise de dados / Data analysis | Analista de dados | Areia | gráfico de barras de 3 barras |
| `tester` | Testes / Testing | Testador | Sálvia | prancheta com três marcas de verificação |
| `coordinator` | Coordenação / Coordination | Coordenador | Petróleo | bandeira pequena e um apito |
| `translator` | Tradução / Translation | Tradutor | Ocre (fundo) | dois balões de fala sobrepostos |
| `support` | Atendimento / Support | Atendimento | Névoa | headset |
| `security` | Segurança / Security | Segurança | Grafite | escudo simples |
| `ops` | Operações / Operations | Operações (DevOps) | Areia | chave inglesa e uma engrenagem |
| `teacher` | Ensino / Teaching | Professor | Papel | quadro pequeno com um triângulo desenhado |
| `assistant` | Agenda / Scheduling | Assistente pessoal | Sálvia | calendário de mesa |

As 8 sugestões mostradas sob o campo Papel (5.2) são: Programador, Revisor, Arquiteto, Pesquisador, Escritor, Designer, Analista de dados, Testador. As outras entram na mesma lista, com o campo filtrando enquanto o usuário digita (o papel continua texto livre).

### 6.4 Prompts de geração

Cada prompt abaixo está completo: estilo comum + assunto + restrições. Em inglês porque os geradores seguem melhor; cada um gera **um** arquivo. Se o gerador aceitar prompt negativo separado, mover o trecho "Avoid:" para lá.

```text
[generalist]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid mist pale blue background #E0F2F6. A calm person shown from the shoulders up, built from 4 to 6 simple flat shapes: circle head in sand tone #D8C9AE, short rounded hair as a single graphite #2A3138 shape, shoulders as a wide petrol teal #006A78 rounded rectangle. They hold a simple mug and a small notepad in front of the chest, drawn as plain rectangles in paper #EFEBE3. Face has only two small dot eyes, no other features. Centered, shoulders touching the bottom edge, generous empty margin above. Palette strictly limited to #006A78, #2A3138, #D8C9AE, #EFEBE3, #E0F2F6. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[architect]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid warm paper background #EFEBE3. A person from the shoulders up made of a few flat shapes: oval head in terracotta tone #B4664B, a neat graphite #2A3138 bob haircut as one shape, round glasses as two thin graphite circles, shoulders in petrol teal #006A78. A large drafting set square (right triangle with a triangular cutout) in ochre #C69A3E held diagonally beside the head, the dominant object. Minimal face: glasses and a short straight mouth line only. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #006A78, #2A3138, #B4664B, #C69A3E, #EFEBE3. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[developer]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid graphite background #2A3138. A person from the shoulders up made of a few flat shapes: round head in sand tone #D8C9AE, curly hair as a cluster of three overlapping petrol light #6DC4CE circles, shoulders in petrol teal #006A78. Simple headphones resting around the neck in paper #EFEBE3, and a large pin on the chest shaped like a pair of curly code brackets, in ochre #C69A3E. Face with two dot eyes and a small smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #2A3138, #006A78, #6DC4CE, #D8C9AE, #EFEBE3, #C69A3E. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, screens with code, neon, sparkles, glossy surfaces.

[reviewer]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sand background #D8C9AE. A person from the shoulders up made of a few flat shapes: oval head in paper tone #EFEBE3, hair pulled into a top bun as two graphite #2A3138 circles, shoulders in graphite. A large magnifying glass held in front of one eye: thick petrol teal #006A78 ring with a mist #E0F2F6 lens, the eye seen enlarged inside the lens as one bigger dot. One raised eyebrow line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #D8C9AE, #EFEBE3, #2A3138, #006A78, #E0F2F6. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[researcher]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sage green background #8FA88F. A person from the shoulders up made of a few flat shapes: round head in terracotta tone #B4664B, long straight hair as a graphite #2A3138 arch framing the face, shoulders in paper #EFEBE3. Held against the chest, a stack of three books as flat rectangles in petrol teal #006A78, ochre #C69A3E and paper, with a small brass-ochre spyglass lying on top. Face with two dot eyes only. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #8FA88F, #B4664B, #2A3138, #EFEBE3, #006A78, #C69A3E. Clean vector look, crisp edges, no outlines. Avoid: text, letters, titles on books, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[writer]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid warm paper background #EFEBE3. A person from the shoulders up made of a few flat shapes: oval head in sand tone #D8C9AE, a short side-swept fringe as one terracotta #B4664B shape, a simple scarf as two petrol teal #006A78 bands over graphite #2A3138 shoulders. A large fountain pen held upright beside the face, graphite body with an ochre #C69A3E nib, the dominant object. Face with closed, thoughtful eye lines. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #EFEBE3, #D8C9AE, #B4664B, #006A78, #2A3138, #C69A3E. Clean vector look, crisp edges, no outlines. Avoid: text, letters, handwriting, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[designer]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid mist pale blue background #E0F2F6. A person from the shoulders up made of a few flat shapes: round head in ochre tone #C69A3E, very short cropped hair as a graphite #2A3138 cap shape, shoulders in graphite with a petrol teal #006A78 collar. Next to the head, three large overlapping flat circles in petrol teal #006A78, terracotta #B4664B and sage #8FA88F, like a color swatch, the dominant object. Face with two dot eyes and a small smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #E0F2F6, #C69A3E, #2A3138, #006A78, #B4664B, #8FA88F. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, color blending, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[analyst]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sand background #D8C9AE. A person from the shoulders up made of a few flat shapes: oval head in paper tone #EFEBE3, short wavy hair as one terracotta #B4664B shape, square glasses as two thin graphite #2A3138 squares, shoulders in petrol teal #006A78. Held in front of the chest, a simple card showing a bar chart of three ascending flat bars in petrol teal, ochre #C69A3E and graphite on paper #EFEBE3, the dominant object. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #D8C9AE, #EFEBE3, #B4664B, #2A3138, #006A78, #C69A3E. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, axis labels, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[tester]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sage green background #8FA88F. A person from the shoulders up made of a few flat shapes: round head in sand tone #D8C9AE, a short ponytail as graphite #2A3138 circle plus small arc, shoulders in paper #EFEBE3. Held against the chest, a clipboard in petrol teal #006A78 with a paper #EFEBE3 sheet showing three bold check marks in graphite stacked vertically, the dominant object. Face with two dot eyes and a confident short mouth line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #8FA88F, #D8C9AE, #2A3138, #EFEBE3, #006A78. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, bugs or insects, circuits, neon, sparkles, glossy surfaces.

[coordinator]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid petrol teal background #006A78. A person from the shoulders up made of a few flat shapes: oval head in terracotta tone #B4664B, short tidy hair as one graphite #2A3138 shape, shoulders in paper #EFEBE3 with a graphite tie-like stripe. A small triangular pennant flag in ochre #C69A3E on a thin graphite pole held up beside the head, and a simple whistle on a cord at the neck in mist #E0F2F6. Face with two dot eyes and a calm mouth line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #006A78, #B4664B, #2A3138, #EFEBE3, #C69A3E, #E0F2F6. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[translator]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid ochre background #C69A3E. A person from the shoulders up made of a few flat shapes: round head in paper tone #EFEBE3, braided hair as a graphite #2A3138 shape falling over one shoulder, shoulders in petrol teal #006A78. Beside the head, two large overlapping rounded speech bubbles, one in paper #EFEBE3 and one in graphite, empty inside, the dominant object. Face with two dot eyes and a small open smile. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #C69A3E, #EFEBE3, #2A3138, #006A78. Clean vector look, crisp edges, no outlines. Avoid: text, letters, characters of any language, flags of countries, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[support]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid mist pale blue background #E0F2F6. A person from the shoulders up made of a few flat shapes: oval head in terracotta tone #B4664B, voluminous round hair as a large graphite #2A3138 circle behind the head, shoulders in sage #8FA88F. A simple headset over the head with a petrol teal #006A78 band, ear cup and a short microphone arm toward the mouth, the dominant object. Face with two dot eyes and a warm smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #E0F2F6, #B4664B, #2A3138, #8FA88F, #006A78. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.

[security]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid graphite background #2A3138. A person from the shoulders up made of a few flat shapes: round head in sand tone #D8C9AE, shaved head with a short beard as one terracotta #B4664B shape along the jaw, shoulders in petrol teal #006A78. A large plain heraldic shield in petrol light #6DC4CE with a simple paper #EFEBE3 vertical stripe, held in front of one shoulder, the dominant object. Face with two dot eyes and a straight mouth line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #2A3138, #D8C9AE, #B4664B, #006A78, #6DC4CE, #EFEBE3. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, padlocks with keyholes glowing, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, hooded hackers, circuits, binary code, neon, sparkles, glossy surfaces.

[ops]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sand background #D8C9AE. A person from the shoulders up made of a few flat shapes: oval head in ochre tone #C69A3E, a simple cap as a graphite #2A3138 half circle with a short brim, shoulders in petrol teal #006A78 like work overalls with a paper #EFEBE3 pocket. A large flat wrench crossing in front of a simple six-tooth gear, both in graphite and paper, beside the head, the dominant object. Face with two dot eyes and a small smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #D8C9AE, #C69A3E, #2A3138, #006A78, #EFEBE3. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, servers with lights, neon, sparkles, glossy surfaces.

[teacher]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid warm paper background #EFEBE3. A person from the shoulders up made of a few flat shapes: round head in terracotta tone #B4664B, grey-white short hair as a mist #E0F2F6 shape, half-moon reading glasses as two graphite #2A3138 arcs, shoulders in sage #8FA88F with a graphite cardigan edge. Beside the head, a small framed board in petrol teal #006A78 with a single simple triangle drawn on it in paper #EFEBE3 lines, the dominant object. Face with a gentle smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #EFEBE3, #B4664B, #E0F2F6, #2A3138, #8FA88F, #006A78. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, formulas, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, graduation caps, circuits, neon, sparkles, glossy surfaces.

[assistant]
Flat geometric bust portrait in Swiss poster style, square 1:1, solid sage green background #8FA88F. A person from the shoulders up made of a few flat shapes: oval head in paper tone #EFEBE3, a long bob haircut as one petrol teal #006A78 shape, shoulders in graphite #2A3138. Held beside the face, a desk calendar with two ring binders on top, an ochre #C69A3E header and a paper #EFEBE3 page with a simple grid of six blank squares, one square filled in terracotta #B4664B, the dominant object. Face with two dot eyes and a small smile line. Centered, shoulders on the bottom edge, empty margin above. Palette strictly #8FA88F, #EFEBE3, #006A78, #2A3138, #C69A3E, #B4664B. Clean vector look, crisp edges, no outlines. Avoid: text, letters, numbers, dates, logos, watermark, gradients, shadows, glow, texture, grain, 3D, photorealism, robots, circuits, neon, sparkles, glossy surfaces.
```

Se o gerador insistir em textura ou gradiente, pós-processar com posterização para as cores da paleta (quantização para a paleta fixa) antes de converter; isso também reduz o peso.

---

## 7. Atalhos de teclado

Acrescentam-se ao M1 §7 (mesmo diálogo `Ctrl+/`):

| Atalho | Ação | Onde | Chave |
|---|---|---|---|
| `Ctrl+Shift+N` | Nova conversa escolhendo o agente | qualquer tela | `shortcuts.newChatAgent` → "Nova conversa com outro agente" |
| `Ctrl+Shift+A` | Ir ao pedido de aprovação pendente mais antigo | qualquer tela | `shortcuts.approval` → "Ir ao pedido de aprovação" |
| `Ctrl+S` | Salvar | Perfil, Instruções | `shortcuts.save` → "Salvar" |
| `Ctrl+Shift+P` | Alternar editar / pré-visualizar | Instruções | `shortcuts.preview` → "Pré-visualizar instruções" |
| `Ctrl+F` | Focar a busca | Memória, Atividade, Auditoria | `shortcuts.search` → "Buscar" |
| `Ctrl+Enter` / `Esc` | Salvar / cancelar edição em linha | memória em edição | `shortcuts.inlineSave` → "Salvar edição" |
| `←` / `→`, `Home` / `End` | Mover entre abas | abas do agente e do avatar | — |
| `↑` / `↓` | Mover entre itens | listas de agentes e de servidores | — |

**Nenhum atalho aprova ou nega um pedido.** Aprovar exige foco num botão do cartão e Enter/Espaço ou clique (evita aprovar por reflexo). Nenhum atalho amplia permissão.

---

## 8. Acessibilidade (WCAG 2.1 AA), por tela

Vale tudo do M1 §8. Específico:

| Tela | Critérios |
|---|---|
| Lista de agentes | Avatar com `alt=""` (o nome está ao lado); item arquivado e item com aprovação pendente dizem isso em texto oculto; busca anuncia a contagem em `role="status"` |
| Novo agente / Perfil | Rótulo visível em todo campo; sugestões de papel são botões com nome "Usar papel {{role}}"; contador de caracteres anunciado só ao passar de 90% (`aria-live` educado) |
| Avatar | Grade `radiogroup` com setas; emoji `aria-hidden` e nome do agente como nome acessível; prévias com `alt` "Prévia em {{size}} pixels" |
| Abas do agente | Padrão ARIA de abas com ativação manual; painel `role="tabpanel"` com `aria-labelledby`; ponto de "não salvo" com texto oculto |
| Instruções | `textarea` com rótulo "Instruções (AGENTS.md)"; dica de saída do editor por `aria-describedby`; contagem de tokens em `role="status"` só ao salvar (não a cada tecla); pré-visualização com títulos rebaixados (M1 §5.6.7) |
| Memória | Duas `ul` com `aria-labelledby` nos títulos das seções; barra de orçamento `aria-hidden` com o texto "820 de 1.500 tokens" ao lado; excedente com listras e o texto "fica de fora"; "Desfazer" recebe o foco e o prazo de 10 s **pausa** enquanto ele tem foco ou o mouse está sobre a faixa (WCAG 2.2.1) |
| Permissões | Tabela com `<caption>` e `<th scope>`; cada caixa com o caminho no nome; interruptor `role="switch"`; aba `inert` durante a confirmação nativa; nível de isolamento com ícone + texto + explicação em `<details>` |
| Cartão de aprovação | Seção com `h4`; anúncio assertivo único; foco nunca vai sozinho e, quando vai, cai no título; botões com nome completo; risco com ícone + palavra; nada só por cor (borda esquerda é reforço) |
| Auditoria | `<table>` com `<th scope>` e grupos por dia; decisão com ícone + texto; linha expansível com `aria-expanded`; filtros com rótulo visível |
| Passos de ferramenta | Lista `ol` dentro da mensagem; `<details>` nativos; negado com texto, não só ícone |
| MCP | `StatusLabel` com texto; log `role="log"` com `aria-live="off"`, focável e rolável por teclado; segredos com "Mostrar" `aria-pressed`; diálogo `busy` durante o teste |

Testar com Orca (WebKitGTK) e NVDA (WebView2), como no M1.

---

## 9. Erros: o que houve e como resolver

Formato do M1 (`{code, message_key, params, retryable}`). Códigos **propostos**, a alinhar no contrato (C-22). Nenhum texto leva segredo; caminhos com `~`.

| `code` | Onde | Texto pt-BR (`errors.<code>`) | Ação |
|---|---|---|---|
| `agent_not_found` | agentes, conversa | Este agente não existe mais. | "Ver agentes" |
| `agent_archived` | conversa | {{agent}} está arquivado. Desarquive para continuar esta conversa. | "Desarquivar" |
| `agent_last_active` | arquivar | Precisa haver pelo menos um agente ativo para conversar. | — |
| `agent_migration_failed` | agentes | Não foi possível transformar o agente padrão em agente editável. Suas conversas continuam funcionando; tente de novo reabrindo o app. Se continuar, abra uma issue com o código {{code}}. | "Tentar de novo" |
| `agent_no_model` | conversa | {{agent}} não tem modelo padrão. Escolha um modelo para esta conversa ou no perfil do agente. | "Escolher modelo" |
| `file_unreadable` | instruções | Não foi possível ler {{path}}. Confira se o arquivo existe e se você tem permissão para abri-lo. | "Tentar de novo" |
| `file_write_failed` | instruções | Não foi possível salvar {{path}}. Confira se há espaço no disco e se a pasta permite escrita. O texto continua no editor. | "Tentar de novo" |
| `instructions_too_large` | instruções | As instruções passam de {{limit}}. Encurte o texto para salvar. | — |
| `memory_too_long` | memória | Uma memória tem no máximo 1.000 caracteres. Divida em duas. | — |
| `memory_not_found` | memória | Esta memória já foi apagada. | atualiza a lista |
| `path_forbidden` | permissões | O app não deixa agentes acessarem {{path}}: {{reason}}. | — |
| `path_not_found` | permissões | A pasta {{path}} não existe mais. | "Remover da lista" |
| `confirmation_cancelled` | permissões, aprovação | (não é erro na tela: `perms.cancelled` "Nada mudou.") | — |
| `confirmation_unavailable` | navegador | Ampliar permissões só pelo app no computador. | — |
| `pattern_too_broad` | permissões | Esse padrão libera qualquer comando. Escreva pelo menos o nome do programa. | campo |
| `approval_expired` | aprovação | Este pedido expirou. O agente seguiu sem fazer isso. | — |
| `approval_already_decided` | aprovação | Este pedido já foi respondido em outro lugar. | atualiza o cartão |
| `compaction_stalled` | conversa | A conversa ficou grande demais e resumir não liberou espaço suficiente. Comece uma conversa nova: as memórias de {{agent}} vão junto. | "Nova conversa", "Trocar modelo" |
| `utility_model_failed` | conversa | O modelo utilitário ({{model}}) falhou ao resumir a conversa: {{reason}}. | "Tentar de novo", "Escolher modelo utilitário" |
| `mcp_command_not_found` | MCP | O comando “{{command}}” não foi encontrado. Confira se o programa está instalado e no PATH, ou use o caminho completo. | "Editar" |
| `mcp_exited` | MCP | O servidor fechou logo depois de iniciar (código {{exit}}). Veja a última mensagem no log. | "Ver log", "Iniciar de novo" |
| `mcp_crash_loop` | MCP | O servidor caiu 3 vezes em 1 minuto e foi parado. Veja o log para entender o motivo. | "Ver log", "Iniciar de novo" |
| `mcp_handshake_failed` | MCP | O programa iniciou, mas não respondeu como servidor MCP em 30 s. Confira o comando e os argumentos. | "Editar", "Ver log" |
| `mcp_unreachable` | MCP | Não foi possível falar com {{host}}. Confira a URL e a conexão. | "Testar de novo" |
| `mcp_auth_failed` | MCP | {{host}} recusou o acesso (erro {{status}}). Confira o cabeçalho de autorização. | "Editar" |
| `mcp_insecure_url` | MCP | Use https:// para servidores fora deste computador. | campo URL |
| `mcp_name_taken` | MCP | Já existe um servidor chamado “{{name}}”. | campo nome |
| `mcp_tool_failed` | conversa | A ferramenta {{tool}} de {{server}} falhou: {{reason}}. | — (o agente decide) |
| `vault_unavailable` | MCP | (M1 §9, mesmo texto, com "o segredo não foi salvo") | "Tentar de novo" |
| `avatar_invalid` | avatar | Não foi possível usar essa imagem. Use PNG, JPEG ou WebP de até 5 MB. | escolher outra |
| `audit_export_failed` | auditoria | Não foi possível salvar o arquivo. Escolha outra pasta. | "Exportar…" |

---

## 10. Movimento

Acrescenta à tabela do M1 §10, mesmos tokens:

| Elemento | Gatilho | Propriedades | Duração / curva | Com `prefers-reduced-motion` |
|---|---|---|---|---|
| Cartão de aprovação | chega | opacidade 0→1, `translateY(4px)`→0 | `--motion-base` / `--ease-out` | só opacidade |
| Cartão → linha de resumo | decisão | altura recolhe (via `grid-template-rows` 1fr→0fr) | `--motion-base` / `--ease-in-out` | troca instantânea |
| Faixa "Memória apagada / Desfazer" | apagar | opacidade | `--motion-fast` | instantâneo |
| Memória movida de seção | mover | nenhuma (some e aparece; o anúncio basta) | — | — |
| Pílula "Pedido de aprovação ↑" | aparece | opacidade | `--motion-fast` | instantâneo |
| Indicador de aba | troca de aba | nenhum deslize | — | — |
| `StatusLabel busy` (MCP iniciando) | estado | rotação do `LoaderCircle` | 1 s linear | parado |

Não animam: avatares, badge do rail, linhas do log, passos de ferramenta, barras de orçamento.

---

## 11. Tokens

Nenhum token novo de cor, tipografia ou espaço. Usos novos:

| Uso | Token |
|---|---|
| Borda esquerda do cartão de aprovação | 3 px `--primary` |
| Borda do cartão de aprovação | `--border-strong` |
| `<mark>` da busca | fundo `--accent-soft`, texto `--foreground` |
| Excedente do orçamento | `--warning` + listras diagonais (`repeating-linear-gradient` de 45°, 4 px; é padrão, não decoração) |
| Raio do avatar | `--radius-md` (≥ 24 px), `--radius-sm` (20 px) |
| Badge do rail | `--primary` / `--primary-foreground`, `--radius-full` |
| Tamanhos de avatar | novos tokens `--avatar-xs` 20, `--avatar-sm` 24, `--avatar-md` 32, `--avatar-lg` 40, `--avatar-xl` 64 px |

A paleta dos avatares (6.2) é dos **arquivos**, não da interface: não vira token CSS.

---

## 12. Componentes

Reaproveitados do M1 (`web/src/components/ui/` e `features/`): `Button`, `IconButton`, `Dialog`, `Sheet`, `ConfirmDialog`, `Field`/`Input`, `Banner`, `StatusLabel`, `Badge`, `Skeleton`, `Hint`, `useAnnouncer`, `ModelPicker`, `Markdown`, `popoverClass`/`menuItemClass` (Radix Popover e DropdownMenu), o `ToggleGroup` de rádios do painel de Custos e o interruptor de Configurações.

Novos (todos sem dependência nova):

| Componente | Base | Variantes / estados | Onde |
|---|---|---|---|
| `AgentAvatar` | `<img>` nativo | tamanhos xs–xl; imagem, emoji, monograma; arquivado (60%) | todo lugar com agente |
| `AgentChip` | `Button ghost` + `AgentAvatar` | fixo (link), trocável (abre popover) | cabeçalho da conversa |
| `AgentPicker` | `Popover` + `cmdk` (como `ModelPicker`) | com busca, vazio | conversa, `Ctrl+Shift+N` |
| `Tabs` | botões com ARIA de abas, à mão | ativa, não salva (•), rolável | agente, avatar |
| `AvatarPicker` | `Dialog` + `Tabs` + `radiogroup` | avatares, emoji, imagem; erro de imagem | 5.4.1 |
| `MarkdownEditor` | `<textarea>` + `Markdown` | editar, pré-visualizar, conflito, grande demais | 5.5 |
| `MemoryItem` | `<li>` | leitura, edição em linha, apagada (desfazer), fica de fora, fixada | 5.6 |
| `BudgetMeter` | `<div aria-hidden>` + texto | normal, cheio, excedido (listras) | 5.6 |
| `GrantTable` | `<table>` + checkboxes | padrão (travada), você, projeto, não encontrada, salvando | 5.7 |
| `PatternList` | `Badge` + `IconButton` + `Input` | vazio, padrão largo demais | 5.7.2 |
| `IsolationLabel` | `StatusLabel` estendido | `full`, `partial`, `unavailable`; com `<details>` "Por quê?" | 5.7.4, cabeçalho |
| `ApprovalCard` | `<section>` | pendente, confirmando, aprovado (uma vez/sempre), negado, expirado, cancelado; risco baixo/médio/alto; agrupado | 5.8 |
| `ToolStep` | `<li>` + `<details>` | rodando, feito, falhou, negado, negado por você; grupo de passos | 5.10.3 |
| `AuditView` | `<table>` + filtros | com e sem filtro de agente; vazio, filtrado vazio, íntegro, alterado | 5.9 |
| `LogView` | `<pre>`-like com `role="log"` | preso ao fim, pausado, só erros, vazio | 5.11 |
| `SecretField` | `Input type="password"` + "Mostrar" | novo, salvo (`••••a1b2`), substituir | 5.11.1 (e Provedores, se der para unificar) |
| `KeyValueList` | linhas de `Input` + `SecretField` | adicionar, remover, nome repetido | variáveis e cabeçalhos MCP |

**Peso:** nenhum pacote novo. As rotas `/agents`, `/mcp` e `/settings/audit` carregam por `import()`; o `AvatarPicker` também (só quando abre). Medir a memória ociosa depois de cada uma (roadmap M2).

---

## 13. Lista de testes para o QA

E2E (Playwright no `web/` com o núcleo simulado e, nos marcados ★, contra o núcleo real no CI) e acessibilidade (axe + teclado + Orca/NVDA manual).

**Migração e lista**
- Primeira abertura após o M1: o Assistente aparece com avatar `generalist`, as conversas antigas pertencem a ele e mantêm o modelo de cada uma; banner aparece uma vez e some para sempre ao fechar. ★
- Migração falha: Conversas segue funcionando; Agentes mostra o erro com código.
- Lista: ordem alfabética com acentos; busca aparece só com ≥ 8; busca sem resultado; arquivados recolhidos e contados; ponto de aprovação pendente.

**Criar, duplicar, arquivar**
- Criar com nome vazio (erro e foco), nome repetido (aviso, deixa criar), sem provedor (cria sem modelo), papel sugerido troca o avatar até o usuário escolher um à mão. Depois de criar, cai em Instruções.
- Duplicar: copia identidade, instruções, regras e MCP; não copia memórias nem conversas; com pastas extras pede confirmação nativa; cancelar a janela cria só com o padrão e mostra o aviso.
- Arquivar: some da lista e do seletor da conversa; conversas dele ficam só leitura; arquivar com resposta em curso para a resposta; último agente ativo não arquiva; desarquivar devolve tudo.

**Perfil e avatar**
- Salvar com `Ctrl+S`; sair com alteração pede confirmação (Salvar, Descartar, Cancelar com foco inicial).
- Avatar: escolher por teclado na grade; emoji válido, texto com 2 emojis (erro), emoji composto (família, bandeira) aceito como um; imagem de 6 MB, GIF, arquivo corrompido (cada erro); imagem retangular sai cortada ao centro; avatar que falha ao carregar vira monograma.
- Os 16 arquivos existem, ≤ 16 KB cada, ≤ 160 KB no total, 256 × 256, sem metadados; `LICENSE` CC0 e `README` com os prompts presentes. ★ (checagem no CI)

**Instruções**
- Vazio → roteiro; editar, pré-visualizar (`Ctrl+Shift+P`), salvar; tokens com "≈" ao digitar e exato depois de salvar; acima de 10% da janela mostra o aviso.
- Arquivo alterado fora do app: sem edição local recarrega sozinho; com edição local mostra o conflito e as duas opções fazem o que dizem. ★
- 64 KiB + 1 byte: salvar bloqueado. Erro de escrita: texto continua no editor.
- Pré-visualização: HTML não renderiza, link `javascript:` vira texto, imagem remota não carrega.

**Memória** (critério de saída)
- O agente guarda uma memória essencial numa conversa e a usa noutra conversa nova ("Usou N memórias essenciais"). ★
- Agente B não vê nem acha por busca a memória do agente A (pela tela e pela ferramenta `memory_find` no turno do B). ★
- Criar (essencial e pesquisável), editar (vira fixada), mover entre seções (foco e anúncio), apagar e desfazer em 10 s, apagar e deixar o prazo passar, prazo pausa com foco.
- Orçamento: abaixo, no limite, acima (banner, "fica de fora" nas certas, listras); mudar o limite.
- Busca: 1 letra não busca, 2 busca, sem acento acha com acento, destaque `<mark>`, "Carregar mais".
- Memória mudada pelo agente durante a edição: aviso e o texto do usuário vence ao salvar.
- Compactação: medidor aparece a 60%; divisor "Conversa resumida" com resumo; freio → `compaction_stalled`; sem modelo utilitário → banner.

**Permissões** (critério de saída)
- Agente novo: só a pasta dele, ler e editar, travada; comandos desligados. ★
- Adicionar pasta → nova linha só com Ler → confirmação nativa; cancelar não muda nada ("Nada mudou."). Marcar Editar marca Ler; desmarcar Ler desmarca Editar. Reduzir vale sem confirmação.
- Pasta protegida (ex.: `~/.codex/auth.json`, a pasta de dados do app) recusada com o motivo; pasta apagada no disco aparece "não encontrada".
- Pedir para ler fora da pasta → passo "Negado" na conversa → linha "Negado pela regra" na auditoria → "Liberar esta pasta…" abre Permissões com o caminho. ★
- Comandos: ligar pede confirmação nativa; padrão `*` recusado; `git status` casa `git status -s` e não casa `git push`.
- Isolamento: simular `full`, `partial` (kernel 6.8 e contêiner), `unavailable` (Windows); "Por quê?" mostra o texto certo; selo no cabeçalho só fora de `full` e com comandos ligados; com comandos desligados a seção não aparece. ★ (em kernel < 7.1 no CI mostra "Isolamento parcial")
- Navegador sem confirmação nativa: ampliar desabilitado, reduzir funciona.

**Aprovação** (critério de saída)
- Apagar arquivo dentro de pasta liberada com "Apagar arquivos" marcado → cartão. ★ Aprovar uma vez → passo feito, auditoria "Aprovado por você"; outro apagar no próximo turno pede de novo.
- "Sempre em {{scope}}" → confirmação nativa → regra aparece em Permissões; próximo pedido igual não pergunta; pedido parecido fora do escopo pergunta.
- Negar → passo "Negado por você", auditoria `denied_by_user`; o mesmo pedido não volta no mesmo turno.
- Expirar → linha "Expirou"; parar a resposta com pedido pendente → "Cancelado".
- Agrupamento: 3 apagamentos no mesmo turno = 1 cartão com 3 itens; 7 itens mostram 5 + "e mais 2".
- Contaminação: depois de um passo MCP remoto, ação de risco com a confirmação desmarcada pede mesmo assim, com risco alto e sem o botão "Sempre".
- Acessibilidade: anúncio assertivo único; foco não se move sozinho; `Ctrl+Shift+A` e a pílula levam ao título do cartão; Enter sem foco em botão não aprova; badge do rail e "(1)" no título aparecem e somem.
- O motivo do agente nunca muda título, onde ou risco (injetar um motivo com texto enganoso no simulador).

**Auditoria**
- Filtros (período, decisão, tipo, agente, busca a partir de 3 letras) e combinação; filtros na URL; "Limpar filtros"; "Carregar mais"; grupos por dia; ação desconhecida aparece crua.
- Linha expandida: motivo, `#seq`, "Ver conversa" abre a resposta certa.
- Integridade ok e alterada (simular hash quebrado). Exportar com filtros; conteúdo sem segredo. ★
- Aba Atividade do agente mostra só ele.

**MCP** (critério de saída)
- Adicionar local (`npx` + args um por linha + variável secreta) → confirmação nativa com a linha inteira → Rodando com N ferramentas → log com "iniciado". ★
- Ligar no agente (confirmação nativa), desmarcar uma ferramenta; numa conversa o agente usa uma ferramenta liberada (passo "Usou {{tool}} de {{server}}") e não consegue usar a desmarcada. ★
- Erros: comando inexistente, sai na hora, não responde em 30 s, cai 3 vezes em 1 min; cada um com o texto e a ação da seção 9 e a última linha no banner.
- HTTP: `http://` remoto bloqueado, `http://localhost` aceito; 401; host fora do ar; "Testar e salvar" não salva com erro.
- Segredos: depois de salvos, os valores não aparecem no DOM, `aria-*`, URL, storage, log da tela nem console; só `••••` + 4 (mesma checagem do M1). ★
- Log: preso ao fim, solta ao rolar, "Só erros", "Pausar", "Copiar", 1.000 linhas no máximo; leitor de tela não lê linhas novas.
- Sob demanda: para depois de 10 min sem uso (relógio simulado); "Sempre" inicia ao abrir o app.
- Remover: confirma com a lista de agentes; segredos saem do cofre.
- Descrição de ferramenta com Markdown/HTML aparece como texto puro, inteira.

**Conversa**
- Agente do cabeçalho trocável antes da 1ª mensagem e fixo depois; `Ctrl+Shift+N`; filtro de agente na lista (aparece com ≥ 2); avatar em cada conversa e em cada resposta.
- Passos: rodando, feito, falhou, negado, negado por você; `<details>` corta saída longa; 6+ passos agrupam.

**Geral**
- Temas claro e escuro (avatares com borda visível no escuro), zoom 200% em janela de 1280, < 720 px (abas roláveis, auditoria em blocos), `pointer: coarse` (44 px), `prefers-reduced-motion`, idioma en sem pt-BR sobrando.
- Memória ociosa medida depois de cada rota nova e no fim (meta ≤ 250 MB PSS; roadmap M2). ★

---

## 14. Ideias para depois (fora do M2)

- Skills por agente (EST-06) e criar agente descrevendo em conversa (EST-07): a aba "Skills" entra ao lado de MCP; o diálogo Novo agente ganha "Descrever o agente".
- Excluir agente de vez (com memórias e conversas), exportar e importar agente como pasta.
- Caixa única de aprovações, notificação do sistema e aprovar pelo Telegram (PRJ-04, SRV-03, M3/M7).
- Histórico de versões do `AGENTS.md` (diff entre salvamentos).
- Custo por agente no painel de Custos.
- Editor de recorte do avatar; mais avatares; cor de fundo do avatar escolhida pelo usuário.
- Importar servidores MCP de um arquivo de configuração existente (cuidando de não ler credenciais de CLIs, SRS §8.3).
- Permissão de rede por host para `http_fetch`.
- Regras de aprovação com prazo ("sempre, por hoje").

---

## 15. O que o contrato precisa (para `feat/m2-contracts`)

Nomes de estado e de comando aqui são **genéricos**; o contrato decide os nomes finais e esta especificação se ajusta.

| # | Precisa | Por quê / proposta |
|---|---|---|
| C-1 | Migração do agente padrão do M1: nome localizado no idioma do momento, papel, avatar `generalist`, modelo = último usado, `AGENTS.md` vazio, conversas ligadas | 5.0. Flag para o banner único (`settings.ui.m2_intro_seen`) e erro próprio se falhar |
| C-2 | `agent.*`: `archived_at` (arquivar/desarquivar, em vez de `delete`), `duplicate {agent_id}` que devolve a cópia + a lista de permissões que dependem de confirmação, recusa de arquivar o último ativo | 5.3 |
| C-3 | Ícone do agente com três formas: `{kind:'preset', id}`, `{kind:'emoji', value}`, `{kind:'image'}`; upload de imagem validado e convertido pelo núcleo para 256 WebP (tipo pelo conteúdo, não pela extensão; até 5 MB) e servido por URL local | 5.4.1, SRS `agents.icon` hoje é só texto |
| C-4 | `agent.instructions_get/put`: conteúdo + versão (hash ou mtime) + contagem exata de tokens no modelo padrão + janela; limite de 64 KiB | 5.5 |
| C-5 | Detectar `AGENTS.md` mudado fora do app (comparar a versão no `put`; erro de conflito) e evento quando muda no disco | 5.5 conflito |
| C-6 | `memory.list` por `tier` com tokens de cada memória, total das `core`, orçamento do agente e quais ficam de fora quando excede (regra: mais antigas? menos usadas?) | 5.6 orçamento |
| C-7 | `memory.delete` aceito depois do prazo de desfazer (ou apagar suave com restauração) | 5.6 desfazer |
| C-8 | `memory.search {agent_id, query, cursor}` com trechos destacados ou posições | 5.6 busca |
| C-9 | Evento quando o agente cria, altera ou apaga memória (para a tela e para o passo de ferramenta) | 5.6, 5.10.3 |
| C-10 | Evento de compactação na conversa com o resumo, % de uso da janela por conversa, erro `compaction_stalled` | 5.6.1 |
| C-11 | `agent.grants_get/put`: origem, ler/editar por pasta, existe no disco, regra de pasta aninhada (a mais específica vence), padrões de comando, regras de confirmação, regras criadas por "Sempre"; `put` que amplia abre a confirmação nativa e devolve `confirmed`/`cancelled` | 5.7 |
| C-12 | Casamento de padrão de comando por palavras (prefixo de tokens) e recusa de padrão amplo demais | 5.7.2 |
| C-13 | Nível de isolamento por agente/runtime: `full`/`partial`/`unavailable` + motivo (`old_kernel`, `container`, `windows`, `no_landlock`) + versão do kernel | 5.7.4 |
| C-14 | Aprovações: evento de pedido com ação, recurso(s) agrupados por turno, motivo do agente (marcado não confiável), risco (`low`/`medium`/`high`) + motivo do risco (`no_undo`, `outside`, `network`, `unlisted`, `taint`), escopo sugerido para "Sempre", prazo; `approval.decide {id, decision: once|always|deny}`; estados `pending`, `approved`, `denied`, `expired`, `cancelled`; não repetir pedido negado no mesmo turno; `approval_already_decided` | 5.8 |
| C-15 | Texto da confirmação nativa montado pelo núcleo, traduzido (chaves `native.*`) | 5.7.6 |
| C-16 | `approval.pending` (contagem e o mais antigo, para badge, título e `Ctrl+Shift+A`) | 5.8 |
| C-17 | `audit.query` com filtros (período, agente, decisão, tipo, texto), cursor, `task_id`/`thread_id`/mensagem para "Ver conversa", motivo em código estável | 5.9 |
| C-18 | `audit.verify` (integridade da cadeia, primeiro `seq` quebrado) e `audit.export` com filtros, gravando pelo seletor de arquivo nativo | 5.9 |
| C-19 | `mcp.*`: estados genéricos da 3.3, ferramentas com nome, descrição e anotação de escrita/destrutiva, última lista conhecida com data, tentativa de reinício, memória do processo | 5.11 |
| C-20 | `mcp.logs {server_id, cursor}` + evento de linha nova; buffer de 1.000 linhas, já redigido | 5.11 log |
| C-21 | Modo de início (`on_demand` com 10 min ocioso / `always`) e se o processo stdio roda no sandbox (com quais pastas). Se não roda, o aviso de 5.11.1 fica como está; se roda, o aviso diz quais pastas | 5.11.1 |
| C-22 | Códigos de erro da seção 9 | 9 |
| C-23 | Passos de ferramenta no histórico (`chat.history`) e no stream: tipo, alvo, estado, entrada/saída truncadas e redigidas, ligação com o registro de auditoria | 5.10.3 |
| C-24 | `thread.agent_id` fixo depois da primeira mensagem; `chat.threads` com o agente (id, nome, ícone) para a lista | 5.10.1 |
| C-25 | Modelo utilitário na instância (`settings.utility_model`), aceitando só API e Local | 5.13 |
| C-26 | Retenção da auditoria configurável (30–365 dias) | 5.13 |

---

## 16. Perguntas abertas para o Jean

1. **Estilo dos avatares:** retratos geométricos de busto com um objeto por papel (6.1). Alternativa: só objetos, sem figura (mais neutro, menos personalidade). A proposta é a figura.
2. **"Sempre neste agente" pede a confirmação nativa** (2 passos). É o preço de a webview não poder ampliar permissão sozinha (SRS §11.3). Proposta: manter.
3. **Agente fixo na conversa depois da 1ª mensagem** (memória e permissões são dele). Trocar de agente no meio misturaria memórias. Proposta: manter fixo.
4. **Notificação do sistema para aprovação** fica para o M3, com a caixa única. No M2, só badge e título da janela. Ok?
5. **Arquivar em vez de excluir** no M2 (nada se perde). Excluir de vez entra com o "apagar todos os dados" do M8. Ok?
6. **Servidor MCP local inicia sob demanda** e para depois de 10 min sem uso (poupa memória), em vez de iniciar com o app. Ok?

---

## 17. Handoff

- **Frontend (`nova-frontend`)**: seções 4, 5, 7, 8, 10 a 12. Sem dependência nova; rotas por `import()`; medir memória a cada rota.
- **Arquitetura e Backend (`titan-arquitetura`, `kepler-backend`)**: seção 15 (C-1 a C-26) e a 9.
- **QA (`argus-qualidade`)**: seção 13 e os diagramas da seção 3.
- **Atlas**: gerar os 16 avatares com os prompts da 6.4, pós-processar pela 6.2, conferir os termos do gerador contra a CC0 antes do commit.
