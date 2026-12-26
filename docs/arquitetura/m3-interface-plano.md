# Plano de execução: temas, bots e os modos Projetos e Bots

**Objetivo:** pôr na `main` o desenho aprovado em 2026-12-26.

**Desenho:** `docs/design/m3-interface-projetos-e-bots.md`. Este plano só registra o que o desenho não decide.

**Execução:** na própria sessão, uma entrega por PR, com um revisor de segurança independente antes do merge da entrega 3.

## Regras de todas as tarefas

- Nenhuma dependência nova em `web/` nem crate novo no núcleo.
- Textos em pt-BR e en, nas mesmas chaves. Sem logo de provedor.
- Commits com `Signed-off-by`, padrão Conventional Commits.
- Localmente só os testes do que mudou; a suíte inteira e o E2E ficam no CI.
- Merge só com o CI verde.

## O que costuma quebrar (cada item tem teste na tarefa dona)

1. Preferências salvas por uma versão antiga, sem `lightTheme`/`darkTheme`, ou com um tema que não existe mais: volta ao padrão sem tela branca (1).
2. Repositório sem nenhum commit, com nome de arquivo com espaço, acento ou quebra de linha: a lista de alterações não quebra (4).
3. Dono com o branch da sessão aberto na pasta do projeto, ou que commitou nele por fora: nada é sobrescrito (4).
4. Pasta do projeto movida ou apagada com o app fechado: erro claro, sem cair na pasta do bot (3).
5. `gh` ausente, sem login ou `origin` fora do GitHub ao finalizar: mensagem própria, commits preservados (5).

## Tarefas

### 1. Temas e refino visual (entrega 1a, `feat/web-themes`)

- `web/src/lib/themes.ts`: `LIGHT_THEMES`, `DARK_THEMES` (`{id, pt, en}`), tipos `LightTheme` e `DarkTheme`.
- `web/src/lib/prefs.ts`: `lightTheme` (`"nevoa"`), `darkTheme` (`"grafite"`); `apply()` grava `data-theme`. `web/public/theme.js` segue a mesma regra.
- `web/src/index.css`: um bloco `[data-theme="<id>"]` por tema, com todos os tokens de cor; medidas e movimento ficam em `:root`.
- `web/src/features/settings/ThemePicker.tsx`: modo + cartões com miniatura (`data-theme` no próprio cartão).
- Testes: `web/src/lib/themes.test.ts` lê `index.css` e confere os pares de contraste do desenho nos cinco temas, e se `theme.js` conhece todos os ids; `costs.test.tsx` já cobre a troca em Configurações e ganha a escolha do tema.

### 2. Sólidos (entrega 1b, `feat/web-solids`)

- `scripts/avatars/render.py`: `blender --background --python scripts/avatars/render.py -- <pasta>`; gera os 16 PNG de 512 px, convertidos em WebP de 128 px.
- `web/src/lib/avatars.ts`: nomes das formas; ids e cores iniciais não mudam.
- `web/src/components/agent-avatar.tsx`: ladrilho com a cor do bot diluída, sem borda.
- Teste: os 16 arquivos existem, até 16 KB cada e 160 KB no total.

### 3. Sessões com pasta própria (entrega 3, `feat/workspaces-m3`)

- `0005_workspaces`: tabela `workspaces`, `threads.workspace_id`, `agents.kind`.
- `oly-store::repo::workspaces`; o turno passa a usar `Core::turn_folder(thread_id, agent) -> TurnFolder { path, session: bool }` em `chat.rs` e `cli_turn.rs`.
- Testes: as regras 1 a 7 da §6.2 do desenho.

### 4. Git da sessão (entrega 3)

- `oly-core::git`: criar o clone leve, listar alterações, diff de um arquivo, levar o branch ao projeto. Tudo pelo `oly-sandbox`.
- Testes com repositórios temporários reais: a regra 8, os itens 2 e 3 acima e um repositório armadilha.

### 5. Finalizar com Pull Request (entrega 3)

- `workspace.finish`: envio do branch e `gh pr create`; segunda vez só envia commits.
- Teste com `origin` local e um `gh` falso no `PATH`: argumentos exatos, nada forçado, os três erros.

### 6. Tela (entrega 2, no mesmo PR da 3 ou logo depois)

- `web/src/features/projects/`: lista por modo, nova sessão, configurações do projeto, painel de alterações, Finalizar.
- Testes com o núcleo simulado, por teclado e com `axe`.

### 7. Grupos (entrega 4)

- Depende da fatia (t) do M3. Só a tela e a herança da pasta da sessão pelos membros.
