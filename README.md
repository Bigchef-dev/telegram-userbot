# Telegram Userbot (Rust)

[![CI](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/ci.yml/badge.svg)](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/ci.yml)
[![Security](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/security.yml/badge.svg)](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/security.yml)

Workspace Rust du userbot Telegram MTProto, conçu pour être embarqué à terme dans une
application mobile (Android/iOS).

Le suivi de la migration est dans [`PLAN_CHECKLIST.md`](./PLAN_CHECKLIST.md).

## Structure

```text
Cargo.toml            Workspace Cargo (resolver 3, edition 2024, lints stricts)
crates/
  userbot-core/       Bibliothèque cœur agnostique hôte
  poc-mtproto/        CLI de vérification POC MTProto
migrations/           Migrations SQL versionnées
scripts/
  check_vocabulary.py Contrôle de vocabulaire inclusif
  poc/                Procédure et requêtes de vérification POC
.github/workflows/    CI, sécurité et publication Docker
```

Règles d'architecture :

- `userbot-core` ne lit jamais `cwd`, `.env` ni `std::env` ; chemins et secrets sont injectés ;
- `thiserror` dans le core, `anyhow` uniquement dans les binaires ;
- aucun `unsafe`, aucun `unwrap`/`expect`/`panic` hors tests ;
- requêtes SQL `sqlx` en mode runtime pour préserver la cross-compilation mobile.

## Prérequis

- Rust stable (édition 2024, `rust-version = "1.89"`)
- Docker (build de l'image et vérifications de sécurité)
- Python 3 pour le contrôle de vocabulaire

## Commandes

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p poc-mtproto
```

Le POC MTProto se lance avec `target/debug/poc-mtproto --help`. Sa procédure de
vérification est décrite dans
[`scripts/poc/run-checks.md`](./scripts/poc/run-checks.md).

## Sécurité et secrets

Ne jamais committer `.env`, `token.md`, `*.session.json`, une clé privée ou une session
Telegram. Les secrets sont fournis par l'environnement ou un fichier externe au dépôt.

```bash
python3 scripts/check_vocabulary.py
gitleaks detect --config .gitleaks.toml --redact --verbose
cargo deny check
```

Dans GitHub :

- **Gitleaks** scanne l'historique complet à chaque push/PR et chaque semaine ;
- **Dependabot** met à jour Cargo, GitHub Actions et Docker ;
- **cargo-deny** contrôle les avis RustSec, les licences et les sources ;
- **dependency-review** analyse les changements de dépendances sur les pull requests.

## CI/CD

- [`ci.yml`](./.github/workflows/ci.yml) : `fmt`, `clippy`, tests Rust et vocabulaire ;
- [`security.yml`](./.github/workflows/security.yml) : gitleaks, `cargo-deny`,
  dependency review et planification hebdomadaire ;
- [`docker.yml`](./.github/workflows/docker.yml) : build sur les PR et publication sur
  GitHub Container Registry (`ghcr.io/bigchef-dev/telegram-userbot`) lors des push sur
  `main` et des tags `v*`.

## Licence

MIT OR Apache-2.0.
