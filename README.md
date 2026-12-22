<img src="apps/desktop/icons/icon.svg" alt="" width="96">

# Optimuslyss

Estúdio desktop **open source** (Windows e Linux) para orquestrar agentes de IA e montar automações visuais. Núcleo em Rust, hospedado pelo Tauri v2 no desktop e por um servidor axum na sua própria VPS.

> Em desenvolvimento (marco M0). Ainda não há release.

- Produto: [`docs/01-PRD.md`](docs/01-PRD.md)
- Arquitetura: [`docs/02-SRS.md`](docs/02-SRS.md)
- Roadmap: [`docs/04-ROADMAP-MVP.md`](docs/04-ROADMAP-MVP.md)

## Estrutura

```
crates/   núcleo em Rust (oly-*), sem dependência do Tauri
apps/     hospedeiros: desktop (Tauri, a partir do spike S-06) e server (axum)
web/      interface React, a mesma para o desktop e o servidor
docs/     PRD, SRS, roadmap, pareceres e relatórios de spikes
```

## Desenvolvimento

```sh
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd web && pnpm install && pnpm lint && pnpm typecheck && pnpm test
```

Sem `rustfmt`/`clippy` locais, use o container: `docker run --rm -u $(id -u):$(id -g) -v "$PWD":/w:z -w /w rust:1 cargo clippy --workspace`.

Antes de contribuir, leia [`CONTRIBUTING.md`](CONTRIBUTING.md) (DCO e sala limpa).

## Licença

[Apache-2.0](LICENSE).
