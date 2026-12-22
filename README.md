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
  userbot-cli/        CLI headless (configuration d'environnement)
  poc-mtproto/        CLI de vérification POC MTProto
migrations/           Migrations SQL versionnées
scripts/
  poc/                Procédure et requêtes de vérification POC
.github/workflows/    CI, sécurité et publication Docker
```

Règles d'architecture :

- `userbot-core` ne lit jamais `cwd`, `.env` ni `std::env` ; chemins et secrets sont injectés ;
- `thiserror` dans le core, `anyhow` uniquement dans les binaires ;
- aucun `unsafe`, aucun `unwrap`/`expect`/`panic` hors tests ;
- requêtes SQL `sqlx` en mode runtime pour préserver la cross-compilation mobile.

## Prérequis

- Rust stable (édition 2024, `rust-version = "1.94"`)
- Docker (build de l'image et vérifications de sécurité)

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

Validation de la configuration d'environnement : `cargo run -p userbot-cli -- --env-file .env`
(les secrets ne sont jamais affichés).

## VS Code

Configurations de lancement fournies dans [`.vscode/launch.json`](./.vscode/launch.json)
(débogueur CodeLLDB, extension recommandée dans `.vscode/extensions.json`) :

- `userbot-cli: check config` : valide `.env` sans connexion réseau ;
- `poc-mtproto: import-session` : importe `SESSION_STRING` dans `poc.session.json` (à faire
  une fois avant les commandes Telegram) ;
- `poc-mtproto: me`, `poc-mtproto: listen`, `poc-mtproto: poll-self-test`.

Le lancement `userbot-cli: check config` force `DB_PATH=${workspaceFolder}/data/telegram.db`
pour utiliser la base legacy locale malgré le `DATABASE_URL` Prisma relatif.

Les tâches `cargo: build`, `cargo: test`, `cargo: clippy` et
`cargo: run userbot-cli (check config)` sont dans [`.vscode/tasks.json`](./.vscode/tasks.json).

## Base de données

- le schéma est dans [`migrations/0001_baseline.sql`](./migrations/0001_baseline.sql)
  (parité Prisma, idempotent) ;
- `userbot_core::db::run_migrations` applique les migrations en attente et enregistre
  l'état dans `_sqlx_migrations` ;
- adoption d'une base existante créée par `prisma db push` : sauvegarder le fichier
  SQLite, puis démarrer le service ; la baseline ne recrée pas les tables existantes ;
- les colonnes `DATETIME` Prisma sont lues et écrites comme entiers millisecondes UTC
  (`userbot_core::time::TimestampMillis`) ; chaque `UPDATE` écrit explicitement
  `updated_at` ;
- les chemins relatifs de `DATABASE_URL` sont résolus par rapport au répertoire courant
  (`--base-dir` côté pont mobile). Pour une base legacy située dans `data/telegram.db`,
  préférer `DB_PATH=./data/telegram.db` ou `DATABASE_URL=file:./data/telegram.db`.

Test de compatibilité optionnel sur une copie de la base legacy :

```bash
cp data/telegram.db /tmp/legacy-telegram.db
TELEGRAM_LEGACY_DB=/tmp/legacy-telegram.db cargo test -p userbot-core --test legacy_db_compat
```

## Sécurité et secrets

Ne jamais committer `.env`, `token.md`, `*.session.json`, une clé privée ou une session
Telegram. Les secrets sont fournis par l'environnement ou un fichier externe au dépôt.

```bash
typos
gitleaks detect --config .gitleaks.toml --redact --verbose
cargo deny check
```

Dans GitHub :

- **Gitleaks** scanne l'historique complet à chaque push/PR et chaque semaine ;
- **Dependabot** met à jour Cargo, GitHub Actions et Docker ;
- **cargo-deny** contrôle les avis RustSec, les licences et les sources ;
- **dependency-review** analyse les changements de dépendances sur les pull requests.

## CI/CD

- [`ci.yml`](./.github/workflows/ci.yml) : `fmt`, `clippy`, tests Rust et vérification
  orthographique (`typos`) ;
- [`security.yml`](./.github/workflows/security.yml) : gitleaks, `cargo-deny`,
  dependency review et planification hebdomadaire ;
- [`docker.yml`](./.github/workflows/docker.yml) : build sur les PR et publication sur
  GitHub Container Registry (`ghcr.io/bigchef-dev/telegram-userbot`) lors des push sur
  `main` et des tags `v*`.

## Licence

MIT OR Apache-2.0.
