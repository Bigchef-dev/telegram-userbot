# Telegram Userbot

[![CI](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/ci.yml/badge.svg)](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/ci.yml)
[![Security](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/security.yml/badge.svg)](https://github.com/Bigchef-dev/telegram-userbot/actions/workflows/security.yml)

Userbot Telegram basé sur MTProto, avec :

- l'implémentation NestJS/Prisma/teleproto existante (maintenue comme oracle de parité) ;
- le workspace Rust de migration dans [`telegram-user-rs/`](./telegram-user-rs/), destiné à
  terme à un usage embarqué sur mobile (Android/iOS).

Le suivi de la migration est dans
[`telegram-user-rs/PLAN_CHECKLIST.md`](./telegram-user-rs/PLAN_CHECKLIST.md).

## Structure

```text
src/                  Code NestJS existant
test/                 Suites Jest
specs/                Spécifications fonctionnelles et techniques
prisma/               Schéma Prisma
telegram-user-rs/     Workspace Rust (core + POC MTProto)
  crates/userbot-core/
  crates/poc-mtproto/
scripts/              Vérifications locales (vocabulaire, POC)
.github/workflows/    CI, sécurité et publication Docker
```

## Prérequis

- Node.js 22 et npm
- Rust stable (édition 2024)
- Docker (build de l'image et vérifications de sécurité)
- Une copie de `.env.example` renseignée dans `.env` pour l'exécution locale

## Démarrage (NestJS)

```bash
cp .env.example .env
npm ci
npx prisma generate
npm test
npm run lint
npm run typecheck
npm run build
npm start
```

Le serveur lit `DATABASE_URL`, `API_ID`, `API_HASH` et `SESSION_STRING` depuis
l'environnement ou `.env`.

## Workspace Rust

```bash
cd telegram-user-rs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Le POC MTProto se construit avec `cargo build -p poc-mtproto`. Sa procédure de
vérification est décrite dans [`telegram-user-rs/scripts/poc/run-checks.md`](./telegram-user-rs/scripts/poc/run-checks.md).

## Sécurité et secrets

Ne jamais committer :

- `.env`, `token.md`, `*.session.json`, clés privées ou sessions Telegram ;
- la base locale `data/*.db` ;
- des jetons ou identifiants dans les tests, specs ou workflows.

Vérifications locales :

```bash
python3 scripts/check_vocabulary.py     # vocabulaire inclusif
gitleaks detect --config .gitleaks.toml --redact --verbose
cargo deny --manifest-path telegram-user-rs/Cargo.toml check
```

Le dépôt public active dans GitHub :

- **Gitleaks** sur l'historique complet à chaque push/PR et audit hebdomadaire ;
- **Dependabot** pour npm, Cargo, GitHub Actions et Docker ;
- **cargo-deny** pour les avis RustSec, licences et sources ;
- **audit npm** (seuil bloquant : critique ; rapport complet non bloquant en attendant la
  migration hors NestJS) ;
- **dependency-review** sur les pull requests.

## CI/CD

- [`ci.yml`](./.github/workflows/ci.yml) : lint, typecheck, tests et build Node ;
  fmt, clippy et tests Rust ; contrôle du vocabulaire.
- [`security.yml`](./.github/workflows/security.yml) : gitleaks, cargo-deny, audit npm,
  dependency review et planification hebdomadaire.
- [`docker.yml`](./.github/workflows/docker.yml) : build de l'image sur les PR et
  publication sur GitHub Container Registry (`ghcr.io/bigchef-dev/telegram-userbot`)
  lors des push sur `main` et des tags `v*`.

## Licence

ISC (voir `package.json`).
