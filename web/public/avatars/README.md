# Avatares dos agentes

16 sólidos do conjunto inicial (EST-01, `docs/design/m3-interface-projetos-e-bots.md` §4.3): 8 simétricos e 8 assimétricos. Aqui ficam só os corpos: os olhos são desenhados pela interface (`web/src/components/bot-eyes.tsx`), para continuarem brancos com qualquer cor e se mexerem. WebP 128 × 128 (o maior ladrilho tem 64 px, em tela 2x), sem metadados.

Todos em **branco, com fundo transparente**. A interface multiplica a imagem pela cor que o usuário escolhe, o que preserva a luz e a sombra. Isso é feito uma vez por cor (`web/src/lib/paint.ts`), e o resultado vira uma imagem comum.

Os ids são os papéis do primeiro conjunto e ficam gravados em cada agente, por isso não mudam. O nome mostrado é o da forma.

| id | Forma | | id | Forma |
|---|---|---|---|---|
| `generalist` | esfera | | `writer` | gota |
| `architect` | octaedro | | `designer` | onda |
| `developer` | cubo | | `researcher` | esfera cortada |
| `reviewer` | cilindro | | `translator` | esferas fundidas |
| `analyst` | prisma hexagonal | | `support` | seixo |
| `tester` | cápsula | | `ops` | prisma torcido |
| `coordinator` | toro | | `teacher` | discos |
| `security` | icosaedro | | `assistant` | arco e esfera |

## Como refazer

`scripts/avatars/build.sh [id ...]`, com o Blender 5 e o ImageMagick. As formas, a luz e a câmera estão em `scripts/avatars/render.py`.

## Licença

Feitos por código deste repositório, sem material de terceiros. Dedicados ao domínio público pela [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) (RNF-OSS-10 aceita domínio público).
