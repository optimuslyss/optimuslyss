# Spike S-02: tamanho e memória da casca Tauri v2

## Pergunta
Quanto pesam o instalador e a memória ociosa de uma casca Tauri v2 com React + shadcn? (SRS §15)

Critério de saída: NSIS, `.deb` e `.rpm` ≤ 30 MB; memória ociosa ≤ 250 MB (núcleo + processos da webview, tela inicial, 10 min parado, RSS somado da árvore); núcleo sozinho ≤ 80 MB; AppImage medido (estimativa 70–100 MB).

## O que foi medido
- **Casca:** `apps/desktop` (Tauri 2.13.0, o mesmo do S-06) com o build do `web/`: React 19, Tailwind CSS 4.3, componentes no padrão shadcn/ui (`Button`, `Card`, com `class-variance-authority`, `tailwind-merge`, `@radix-ui/react-slot`) e ícones Lucide. A tela inicial chama `app.hello` e mostra o resultado. Sem telas de produto. JS 260,7 kB (82,4 kB gzip), CSS 10,7 kB.
- **Tamanho:** `tauri build` (`node web/node_modules/@tauri-apps/cli/tauri.js build`, em `apps/desktop`). Localmente gera deb, rpm e AppImage; o workflow `.github/workflows/desktop-build.yml` gera o NSIS no `windows-latest` (`webviewInstallMode = downloadBootstrapper`, instalação por usuário, ADR-14) e deb/rpm/AppImage no `ubuntu-22.04`, publica a tabela no resumo do job e falha se NSIS/deb/rpm passarem de 30 MiB.
- **Memória:** `scripts/measure-rss.sh <binário> 600 60` abre o app, deixa parado na tela inicial e, a cada 60 s, soma para a árvore de processos (o processo do app, `WebKitWebProcess`, `WebKitNetworkProcess`) três medidas:
  - **RSS:** o que o SRS pede; conta as bibliotecas compartilhadas (libwebkit2gtk, GTK, Mesa) em cada processo, então é um teto que conta a mesma página várias vezes;
  - **USS:** só as páginas privadas de cada processo, o que some quando o app fecha (piso);
  - **PSS:** divide cada página compartilhada entre os processos que a usam; cai quando outro app WebKitGTK está aberto.

## Ambiente
- Fedora 45, GNOME em Wayland, kernel 7.3.4, WebKitGTK 2.54.3 do sistema. AMD Ryzen 5 4600G (6 núcleos / 12 threads), 15 GB de RAM, GPU AMD Radeon RX 5600/5700 (Navi 10). Mais forte que a máquina de referência (SRS §12.1) em CPU e GPU; a memória ociosa depende pouco da CPU, mas o driver de GPU muda a memória da webview.
- Durante as medições a máquina estava sob pressão de memória (outros agentes compilando; swap 7 de 8 GB em uso) e havia outro app WebKitGTK aberto (o spike S-01), o que baixa o PSS. Ver "Riscos".
- Build: release, `CARGO_BUILD_JOBS=4`, Rust 1.100.0.

## Resultados

### Tamanho
| Artefato | Local (Fedora 45) | CI (Ubuntu 22.04 / Windows) | Meta |
|---|---:|---:|---|
| NSIS `Optimuslyss_0.0.0_x64-setup.exe` | — | 2.036.717 B (1,94 MiB) | ≤ 30 MB: ok |
| `.deb` | 3.293.860 B (3,14 MiB) | 3.247.726 B (3,10 MiB) | ≤ 30 MB: ok |
| `.rpm` | 3.299.338 B (3,15 MiB) | 3.253.231 B (3,10 MiB) | ≤ 30 MB: ok |
| AppImage | 113.109.496 B (107,87 MiB) | 81.558.008 B (77,78 MiB) | só medir; estimativa 70–100 MB |
| Binário `oly-desktop` (release, sem strip extra) | 11.073.144 B | — | — |

- O rpm instalado ocupa 11,3 MB e depende de `libwebkit2gtk-4.1.so.0` e `libgtk-3.so.0` do sistema.
- O AppImage embute o WebKitGTK da máquina que gerou: `libwebkit2gtk-4.1` 91 MiB, `libjavascriptcoregtk` 34 MiB, `libicudata` 32 MiB (316 MiB descompactado no Fedora 45). Por isso o do Fedora 45 (WebKitGTK 2.54) é maior que o do Ubuntu 22.04. O bundler do Tauri também baixa `linuxdeploy`, `AppRun` e um plugin GStreamer do GitHub na hora do build.
- Run do CI com os artefatos: https://github.com/77mdias/optimuslyss/actions/runs/47195559449

### Memória ociosa (Linux, tela inicial)
Três execuções de 10 min (amostra a cada 60 s), binário release do sistema (o mesmo do deb/rpm, usa o WebKitGTK 2.54.3 do Fedora) e AppImage local, abertos ao mesmo tempo. Valores em MiB.

| Execução | Medida | Árvore inteira | Processo do app ("núcleo") | Meta |
|---|---|---:|---:|---|
| 1, binário, t=600 s | RSS | 338 | 147 | árvore ≤ 250, núcleo ≤ 80 |
| 1, binário, t=600 s | PSS | 145 | — | |
| 2, binário, t=300 s ¹ | RSS / PSS / USS | 419 / 213 / 163 | 164 / 76 / 54 | |
| 3, binário, t=600 s | RSS / PSS / USS | 391 / 199 / 147 | 153 / 71 / 47 | |
| 3, AppImage, t=600 s ² | RSS / PSS / USS | 222 / 116 / 96 | 102 / 52 / 42 | |
| 2, AppImage, t=300 s ¹ | RSS / PSS / USS | 405 / 221 / 163 | 159 / 81 / 59 | |

¹ Na execução 2 os dois apps foram encerrados por fora entre 300 e 360 s (sem mensagem no log do app; provavelmente o `systemd-oomd`, com a swap quase cheia). Vale só até 300 s. Na execução 1 o AppImage também foi encerrado nesse intervalo; o script agora registra o código de saída.
² Na execução 3 o AppImage caiu de ~400 para ~222 MiB de RSS no primeiro minuto: páginas de arquivo devolvidas sob pressão de memória. Não é um número de repouso confiável; o do binário do sistema é.

De onde vem o RSS do processo do app (execução 1, aos ~7 min, `/proc/<pid>/status`): `RssAnon` 34 MiB, `RssFile` 113 MiB (bibliotecas GTK, WebKitGTK, Mesa mapeadas), `RssShmem` 4 MiB. Ou seja, o "núcleo" Rust em si (vazio neste spike) é pequeno; o que pesa é a parte de interface do WebKitGTK que roda no mesmo processo.

Leitura contra as metas (binário do sistema, que é o que o deb/rpm instala):
- **Árvore ≤ 250 MB:** falha pelo **RSS somado** (338–419 MiB), passa por **PSS** (145–213 MiB) e por **USS** (147–163 MiB). **Provisório:** a medição foi feita com 7 de 8 GB de swap em uso, e páginas em swap não entram no PSS nem no USS, então esses números estão subestimados. Medir de novo em ambiente limpo (tela inicial, 10 min parado, sem outro app WebKitGTK aberto), somando também o `SwapPss`, que o script agora mostra numa coluna própria; pode ser no fim do M1. A métrica oficial passou a ser PSS somado da árvore e USS do núcleo (PR #7).
- **Núcleo ≤ 80 MB:** falha pelo RSS do processo (147–164 MiB), passa por USS (47–54 MiB) e por PSS (71–76 MiB, perto do limite). Também provisório, pelo mesmo motivo.
- O RSS somado conta a libwebkit2gtk duas vezes (processo do app e `WebKitWebProcess`) e conta bibliotecas que o sistema já tem carregadas para outros apps GTK. Não mede o que o app custa.

## Decisão
- **Tamanho: seguir.** NSIS 1,94 MiB, deb/rpm ~3,1 MiB, muito abaixo de 30 MB. O workflow vira o portão: falha se passar de 30 MiB.
- **AppImage: medido, seguir como formato secundário.** 78 MiB no Ubuntu 22.04 (dentro da estimativa), 108 MiB no Fedora 45 (acima). Depende do WebKitGTK de quem gera.
- **Memória: mudar a métrica, não a stack.** Proposta para o SRS §12.2 (decisão do Jean / `titan-arquitetura`): medir a memória ociosa como **PSS somado da árvore** (meta ≤ 250 MB) e o núcleo como **USS do processo do app** (meta ≤ 80 MB), com `scripts/measure-rss.sh`, que já imprime as três medidas. Com essas métricas a casca passa: PSS 145–213 MiB e USS do app 47–54 MiB. Pelo RSS somado do texto atual nenhuma casca WebKitGTK passaria, porque o RSS repete as bibliotecas compartilhadas.
- **Folga real é pequena:** a casca vazia já usa 145–213 MiB de PSS. Sobram cerca de 40–100 MiB para o núcleo de verdade (tokio, SQLite, agentes) e para as telas, antes do canvas (meta própria de 450 MB). Medir de novo ao fim do M1 e do M2 com o mesmo script.

## Riscos e pendências
- **Windows sem medição de memória:** o NSIS foi gerado e medido no CI, mas a memória ociosa com WebView2 fica **pendente para o M8**, quando houver máquina Windows (decisão do Jean). Os artefatos ficam 7 dias no run do CI para quem tiver Windows testar antes.
- **Ambiente barulhento:** pressão de memória e outro app WebKitGTK aberto. Os números do Linux precisam ser repetidos na máquina de referência (Ubuntu 24.04, GNOME Wayland) com o script, sem outras cargas.
- **AppImage embute o WebKitGTK de quem gerou:** gerar sempre no runner mais antigo suportado (o workflow usa `ubuntu-22.04`); a versão do WebKitGTK embutida não recebe correções de segurança da distribuição. Avaliar no M8 se o AppImage vale o custo ou se fica só deb/rpm (+ Flatpak no futuro).
- **Build do AppImage baixa binários do GitHub** (`linuxdeploy`, `AppRun`, plugin GStreamer) sem versão fixada por nós: risco para o build verificável (RNF-OSS-03). Fixar versões/hashes antes da primeira release.
- **Assinatura e atualizador** (ADR-14, RNF-SEG-06) não fazem parte deste spike.

## Medição do M1 (2026-12-17)
Repetição da medição de memória ociosa no fim do M1, com o núcleo de verdade (PR #29: tokio, SQLite, catálogo, cofre, provedores) e as métricas do SRS §12.2 (PSS somado da árvore, somando `SwapPss`, e USS do núcleo).

**Como:** binário de release do `main` em `5165748`, gerado como no `desktop-build.yml` (`pnpm build` do `web/`, depois `OLY_CATALOG_DEV=1 cargo build -p oly-desktop --release`; binário de 29.725.408 B, sem strip). `scripts/measure-rss.sh target/release/oly-desktop 600 60`: o script liga o `OLY_MEMORY_REPORT` e o núcleo informa a própria memória (o `PR_SET_DUMPABLE 0` esconde o `/proc` dele). Dados num diretório temporário (`XDG_DATA_HOME`, `XDG_CACHE_HOME` e `XDG_CONFIG_HOME` apontando para `/tmp/oly-mem-*`), então é a primeira abertura de uma instância nova, sem provedor configurado. App parado na tela inicial por 10 min, sem tocar na janela; o canvas ainda não existe. A entrada de chave mestra que o app criou no chaveiro foi apagada ao fim.

**Máquina:** Fedora 45 Workstation, GNOME Wayland, 12 CPUs, 15,5 GiB de RAM, WebKitGTK 2.54.3 do sistema (`webkit2gtk4.1-2.54.3-2.fc45`).
- Antes de medir: `uptime` com carga 0,95 / 3,95 / 3,12 (1/5/15 min; os 5 e 15 min ainda refletiam o build); `free -m` com 10,8 GiB disponíveis e 3,8 de 8 GiB de swap em uso; nenhum outro processo WebKitGTK aberto.
- Durante: carga de 1 min entre 0,03 e 0,25, swap estável em 3,8 GiB, 10,5–10,8 GiB disponíveis.
- A swap em uso é resíduo de antes (não mudou durante a medição) e não houve pressão de memória: o `SwapPss` de todos os processos do app ficou em 0 o tempo todo, então PSS e USS não estão subestimados como na medição do spike. Não é a máquina de referência (Ubuntu 24.04), e havia outras sessões abertas, mas paradas.

Valores em MiB (o script lê KiB). Por processo: PSS / USS.

| t (s) | Núcleo `oly-desktop` | `WebKitNetworkProcess` | `WebKitWebProcess` | Árvore PSS | Árvore SwapPss | Árvore USS |
|---:|---:|---:|---:|---:|---:|---:|
| 60 | 105,9 / 66,7 | 23,7 / 12,4 | 103,1 / 64,5 | 232,7 | 0,0 | 143,6 |
| 120 | 104,6 / 63,0 | 23,1 / 12,0 | 104,2 / 64,7 | 231,9 | 0,0 | 139,8 |
| 180 | 105,1 / 63,1 | 23,1 / 12,0 | 104,2 / 64,7 | 232,4 | 0,0 | 139,8 |
| 240 | 105,1 / 63,1 | 23,1 / 12,0 | 104,2 / 64,8 | 232,4 | 0,0 | 139,9 |
| 300 | 105,1 / 63,1 | 23,1 / 12,0 | 104,2 / 64,8 | 232,5 | 0,0 | 139,9 |
| 360 | 104,8 / 63,1 | 22,8 / 12,0 | 103,9 / 64,7 | 231,5 | 0,0 | 139,8 |
| 420 | 105,1 / 63,1 | 23,1 / 12,0 | 104,2 / 64,8 | 232,4 | 0,0 | 139,9 |
| 480 | 105,0 / 63,1 | 23,1 / 12,0 | 104,2 / 64,8 | 232,3 | 0,0 | 139,9 |
| 540 | 105,1 / 63,1 | 23,1 / 12,0 | 104,2 / 64,8 | 232,4 | 0,0 | 139,9 |
| 600 | 103,4 / 60,4 | 22,8 / 12,0 | 103,9 / 64,7 | 230,2 | 0,0 | 137,1 |

RSS somado da árvore, só como referência: 380–397 MiB.

**Conclusão:**
- **PSS da árvore + SwapPss ≤ 250 MB: passa, com folga pequena.** Máximo 232,7 MiB = 244,0 MB (meta = 238,4 MiB). Sobram cerca de 6 MB.
- **USS do núcleo ≤ 80 MB: passa.** 60,4–66,7 MiB = 63–70 MB.
- Estável: depois do primeiro minuto a árvore fica em 230–233 MiB, sem crescimento em 10 min.
- Contra o spike, o USS do núcleo subiu de 47–54 para 60–67 MiB (o núcleo de verdade custa cerca de 13 MiB privados) e o PSS da árvore de 145–213 para ~232 MiB. Parte da alta do PSS vem da condição: agora nenhum outro app WebKitGTK divide as páginas das bibliotecas, então o app paga a parte inteira (o pior caso, e o certo para o critério).
- **Risco para o M2:** a folga de ~6 MB na árvore não cabe uma tela nova pesada. Medir de novo com o mesmo script a cada tela grande e antes do canvas (meta própria de 450 MB).
- Tempo de abertura a frio não foi medido: o projeto ainda não tem um marcador de primeira pintura para cronometrar, e medir pelo relógio de parede não seria comparável.

## Medição do M2 (2026-12-22)
Em 2026-12-18 o M2 marcou 254–266 MiB, com o `WebKitWebProcess` em ~102 MiB de USS contra 65 na tabela do M1, e o aumento foi atribuído à interface. Medidos lado a lado, os dois marcos dão quase o mesmo na interface: a comparação com um número de outro dia não valia.

**Como:** os `.deb` do CI de `805b8c9` (código igual ao medido no M1) e `4214c6e` (M2), alternados na mesma sessão, 2 vezes cada, dados num diretório temporário, 50 s parados na tela inicial. Mesma máquina do M1, com o mesmo WebKitGTK 2.54.3. **Diferenças do método do M1:** 50 s em vez de 10 min, outros programas abertos (nenhum com WebKitGTK além de um serviço do GNOME, presente em todas as rodadas).

PSS em MiB, média das duas rodadas:

| | Interface | Núcleo | Rede | Árvore | Rodadas (árvore) |
|---|---:|---:|---:|---:|---|
| M1 | 127,0 | 92,9 | 19,8 | 239,8 | 240,7 e 239,0 |
| M2 | 129,3 | 99,1 | 22,2 | 250,4 | 256,7 e 244,2 |

- **O M2 custa cerca de 10 MiB**, a maior parte no núcleo. São só duas rodadas, e a diferença entre pares foi de 16 e 5 MiB.
- O mesmo M1 marcou 230–233 MiB em 2026-12-17 e 239–241 nesta sessão. A causa da variação não foi identificada.
- Cerca de 50 MiB do USS da interface são código do WebKitGTK e do JavaScriptCore, que o app não controla. Desligar a composição ou desenhar na CPU não reduz a memória de forma útil (USS de 101 para 107 e 99,5 MiB).

**Cortes testados**, numa segunda sessão, 2 rodadas cada:

| | Árvore (média) | Rodadas |
|---|---:|---|
| M2 | 256,2 | 258,6 e 253,8 |
| `M_ARENA_MAX=2` no núcleo | 255,8 | 258,0 e 253,5 |
| `M_ARENA_MAX=2` em todos os processos | 255,9 | 259,8 e 252,0 |

Sem efeito além da variação entre rodadas: descartado (PR #69). Reduzir os leitores do SQLite de 4 para 2 pouparia 0,5 MiB, medido num programa à parte, e cortaria pela metade as leituras simultâneas: descartado.

**Conclusão:** o M2 fica entre 256 e 272 MB nas duas sessões, acima dos 250 MB. A meta passou para **300 MB, com no máximo 10 MB a mais por marco**, medidos lado a lado (decisão do Jean, SRS §12.2). O USS do núcleo, de 68 a 74 MiB (71–77 MB), passa nos 80 MB, com pouca folga para o M3.
