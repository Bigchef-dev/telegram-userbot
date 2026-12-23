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

## Mini tutoriel

### 1. Préparer l'environnement

Créer un fichier `.env` à la racine (jamais commité) à partir de `.env.example` et
renseigner `API_ID`, `API_HASH` et `SESSION_STRING` (généré par `token.ts` de l'ancien
projet NestJS). Pour la base locale, `DB_PATH=./data/telegram.db` évite l'ambiguïté du
`DATABASE_URL=file:../data/telegram.db` hérité de Prisma.

```bash
cp .env.example .env
# éditer .env
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --workspace
```

### 2. Valider la configuration (sans réseau)

```bash
DB_PATH=./data/telegram.db cargo run -p userbot-cli -- --env-file .env check-config
```

Sortie attendue : `configuration valide : api_id=…, db_path=…, log_level=…`. Les secrets
ne sont jamais affichés.

### 3. Importer la session Telegram (une fois)

```bash
cargo run -p poc-mtproto -- --env-file .env import-session --check
```

Sortie attendue : `{"imported":true,"authorized":true,...}`. La session est écrite dans
`poc.session.json` (permissions `0600`, ignoré par Git).

### 4. Vérifier le compte connecté

```bash
cargo run -p poc-mtproto -- --env-file .env me
```

Sortie attendue : `{"authorized":true,"display_name":...,"self_id":...,"username":...}`.

### 5. Tester la réception de messages

```bash
cargo run -p poc-mtproto -- --env-file .env listen --include-incoming --self-ping "Ping POC 😀"
```

Le `--self-ping` envoie un message à soi-même après connexion puis affiche l'update reçu :
texte brut et entités UTF-16 (ex. `{"className":"MessageEntityBold","offset":0,"length":11}`).
Options utiles : `--self-ping-count 2 --self-ping-interval-ms 4000` pour répéter, et
`--self-ping-chat -100…` pour cibler un groupe/canal. `Ctrl+C` pour arrêter.

> **Une seule connexion par session** : ne lance pas `me`, `dm` ou un second `listen`
> pendant que `listen` tourne (même `poc.session.json`). Telegram ne délivre les updates
> qu'à une seule connexion par session ; le verrou de session fait échouer le second
> processus avec `session déjà utilisée par un autre processus`. Pour tester sans second
> client, utilise `--self-ping` dans le processus `listen`.

### 6. Tester un sondage public de bout en bout

```bash
cargo run -p poc-mtproto -- --env-file .env poll-self-test
```

Crée un sondage public dans les messages enregistrés, le relit, vote, puis récupère les
votants (`voters.user_ids`).

### 7. Tester la commande `.help` sans Telegram

```bash
cargo run -p userbot-cli -- command ".help"
cargo run -p userbot-cli -- command ".help" --json
```

La simulation exécute le même parser et le même dispatcher que le runtime (sans réseau).
`.help` affiche l'aide ; `.option 1 2` ou `.sondage` (pas encore implémenté) répondent
`Commande inconnue. Utilisez .help`. Les commandes à état (`.rappel`, `.uncible`, …)
nécessitent la base et Telegram : utilise le listener ci-dessous.

Commandes implémentées en Rust : `.help`, `.rappel` (sélection depuis la réponse à une
option, `list`, `select`, `status`, `users`, `msg`, `send`, `planifier`, `set`, `forget`,
`delete`) et `.uncible` (désinscription du rappel d’une option, en réponse à l’option).
`.sondage` répond encore `Commande inconnue. Utilisez .help`.

Pour `.rappel planifier`, la date s’écrit simplement (heure obligatoire) :

| Saisie | Effet |
| --- | --- |
| `18h30`, `18h`, `18:30` | aujourd’hui à cette heure, ou demain si l’heure est déjà passée |
| `demain 9h`, `après-demain 10h`, `aujourd'hui 18h` | jour relatif + heure |
| `24/12 18h30`, `24/12/2026 18:30` | date française (sans année : prochaine occurrence) |
| `2026-12-24T18:00Z`, `2026-12-24T18:00` | ISO RFC 3339 (sans fuseau : interprétée dans `SCHEDULE_TIMEZONE`) |

Les heures locales sont résolues dans le fuseau IANA `SCHEDULE_TIMEZONE` (`Europe/Paris`
par défaut, changements d’heure inclus) ; la réponse de confirmation affiche l’heure
locale et l’heure UTC.

Pour répondre aux commandes depuis Telegram, lancer le listener avec `--reply-commands`
et envoyer `.help`, `.rappel …` ou `.uncible` depuis ton client Telegram (message
sortant) :

```bash
cargo run -p poc-mtproto -- --env-file .env listen --include-incoming --reply-commands
```

Le bot répond dans le même chat, en reply du message de commande, sans aperçu de lien.
Dans ce mode, le listener lance aussi la **synchro des votants** toutes les
`POLL_SYNC_INTERVAL_MS` (60 s par défaut, premier passage au démarrage) : chaque votant
d’une option de rappel devient abonné `ACTIVE`, un abonné qui n’a pas voté passe
`UNSUBSCRIBED`, un votant revenu est réactivé (`.uncible`/`OPT_OUT` restent intacts).
C’est ce qui alimente `.rappel status` et les destinataires de `.rappel send`.
Pour un test autonome sans second client, cibler un canal de test :

```bash
cargo run -p poc-mtproto -- --env-file .env listen --include-incoming --reply-commands \
  --self-ping ".help" --self-ping-chat -100… --self-ping-interval-ms 2500
```

### 8. Autres commandes utiles

```bash
cargo run -p poc-mtproto -- --env-file .env link <chat_id> <message_id>
cargo run -p poc-mtproto -- --env-file .env dm <chat_id> "Texte"
cargo run -p poc-mtproto -- --env-file .env export <chat_id>
cargo run -p poc-mtproto -- --env-file .env export-contacts --output contacts.vcf
cargo run -p poc-mtproto -- --env-file .env participants <chat_id>
cargo run -p poc-mtproto -- --env-file .env poll-inspect <chat_id> <message_id>
cargo run -p poc-mtproto -- --env-file .env poll-votes <chat_id> <message_id> --all
cargo run -p poc-mtproto -- --env-file .env --help
```

La procédure complète (12 vérifications, critères go/no-go) est dans
[`scripts/poc/run-checks.md`](./scripts/poc/run-checks.md).

### 9. Dans VS Code

`Ctrl+Shift+D` puis choisir une configuration de [`.vscode/launch.json`](./.vscode/launch.json)
(`poc-mtproto: import-session`, `poc-mtproto: me`, `poc-mtproto: listen`,
`poc-mtproto: listen (reply to commands)`, `userbot-cli: check config`,
`userbot-cli: simuler .help`) et appuyer sur `F5`.

## Commandes

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo build --release --locked -p poc-mtproto
```

### Tests : trois niveaux

| Niveau | Où | Contenu |
| --- | --- | --- |
| Unitaires | `src/**` (`#[cfg(test)]`) | parser, réponses, horloge, fuseaux, repos, services, ordonnanceurs |
| Intégration in-process | `crates/userbot-core/tests/scenarios.rs` | 15 scénarios (S1–S15) sans réseau : rappel complet, planifié à l'heure, reprise après crash, retries/backoff, FloodWait, erreurs permanentes, `.uncible`, non-votants, suppression, concurrence, redémarrage, anti-spam, limites Telegram |
| Live opt-in | `crates/userbot-core/tests/live.rs` | session réelle, jamais en CI : sondage public/anonime, ids inrécupérables, livraison d'une tâche due et d'une tâche abandonnée |

Les scénarios et la suite live nécessitent la feature `test-support` (activée par
`--all-features`). Les tests live sont marqués `#[ignore]` et se terminent en `skipped`
si `API_ID`, `API_HASH` ou `SESSION_STRING` manquent :

```bash
set -a && . ./.env && set +a
cargo test -p userbot-core --features test-support --test live -- --ignored --nocapture
```

Variable optionnelle : `LIVE_NON_ADMIN_CHAT_ID` (canal où le compte n'est pas admin)
pour la sonde « `CHAT_ADMIN_REQUIRED` ». Chaque test live nettoie ses messages et
utilise une session temporaire dans `/tmp` (aucune session ni base de production n'est
touchée).

Couverture (seuil CI : 80 % de lignes, `userbot-core` + CLI hors binaires) :

```bash
cargo llvm-cov --workspace --all-features --locked --lcov --output-path lcov.info \
  --ignore-filename-regex 'crates/poc-mtproto/|crates/userbot-cli/src/main\.rs' \
  --fail-under-lines 80
```

Horloge des tests : les services lisent l'heure via `userbot_core::clock::Clock`
(`system`, `fixed`, `set`/`advance`) → les scénarios temporels sont déterministes, sans
sleep réel.

Le POC MTProto se lance avec `target/debug/poc-mtproto --help`. Sa procédure de
vérification est décrite dans
[`scripts/poc/run-checks.md`](./scripts/poc/run-checks.md).

Validation de la configuration d'environnement :
`cargo run -p userbot-cli -- --env-file .env check-config` (les secrets ne sont jamais
affichés). Simulation d'une commande : `cargo run -p userbot-cli -- command ".help"`.

## Export de contacts (vCard 4.0)

`poc-mtproto export-contacts` génère un fichier `.vcf` **vCard 4.0** (RFC 6350), UTF-8
sans BOM, retours à la ligne CRLF et lignes repliées au-delà de 75 octets :

- carnet d'adresses Telegram du compte : `export-contacts` ;
- participants d'un supergroupe/canal : `export-contacts <chat_id>` ;
- votants d'un sondage : `export-contacts <chat_id> --poll-message-id <id> --option-base64 MA==`
  (ou `--all-options` pour toutes les options).

Enrichissement **appliqué par défaut** (un appel Telegram par contact et par champ) : la
bio (`UserFull.about`) est ajoutée dans `NOTE` et les groupes en commun
(`messages.getCommonChats`) dans `CATEGORIES`, plafonnés à `--max-groups` (3 par défaut).
`--without-bio` et `--without-groups` désactivent un champ pour un export minimal (aucun
appel réseau correspondant). Un échec par contact est ignoré et compté dans
`enriched.failures`, jamais bloquant.

```bash
cargo run -p poc-mtproto -- --env-file .env export-contacts --output contacts.vcf
cargo run -p poc-mtproto -- --env-file .env export-contacts -100… --output participants.vcf
cargo run -p poc-mtproto -- --env-file .env export-contacts -100… \
  --poll-message-id 14153 --option-base64 NA== --output votants.vcf
cargo run -p poc-mtproto -- --env-file .env export-contacts --without-bio --without-groups \
  --output contacts-minimal.vcf
```

Sans `--output`, le fichier est écrit dans `EXPORT_DIR` sous `contacts-AAAAMMJJ-HHMMSS.vcf`
(permissions `0600` sur Unix) et les exports plus vieux que `EXPORT_RETENTION_DAYS` sont
purgés. `--dry-run` n'écrit rien et affiche le résumé JSON.

Garanties : `VERSION:4.0` unique par fichier, `FN` toujours renseigné, `N` à 5 composants,
`UID` stable par compte (UUID dérivé de l'identifiant Telegram, identique d'un export à
l'autre pour CardDAV), `NICKNAME` + `URL` pour le username, `TEL;VALUE=uri;TYPE=cell,voice:tel:+33…`
en E.164 (un numéro local commençant par `0` est ignoré), `NOTE` = bio puis
`Telegram tg://user?id=…` (bio par défaut, `--without-bio` pour l'omettre),
`CATEGORIES` = groupes en commun (par défaut, `--without-groups` pour l'omettre),
échappement `\,` `\;` `\\` `\n`, `ADR` à 7 composants, `REV` en UTC basique, photo en
URL uniquement (jamais de base64), opérateur exclu et doublons (même UID ou même
téléphone normalisé) retirés.

## VS Code

Configurations de lancement fournies dans [`.vscode/launch.json`](./.vscode/launch.json)
(débogueur CodeLLDB, extension recommandée dans `.vscode/extensions.json`) :

- `userbot-cli: check config` : valide `.env` sans connexion réseau ;
- `poc-mtproto: import-session` : importe `SESSION_STRING` dans `poc.session.json` (à faire
  une fois avant les commandes Telegram) ;
- `poc-mtproto: me`, `poc-mtproto: listen`, `poc-mtproto: poll-self-test`.

Le lancement `userbot-cli: check config` force `DB_PATH=${workspaceFolder}/data/telegram.db`
pour utiliser la base legacy locale malgré le `DATABASE_URL` Prisma relatif.
`poc-mtproto: listen (reply to commands)` active `--reply-commands` pour répondre aux
commandes `.help`, etc.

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

- [`ci.yml`](./.github/workflows/ci.yml) : `fmt`, `clippy` et tests Rust (`--all-features`),
  couverture `cargo-llvm-cov` avec seuil bloquant à 80 % (artefact `coverage-lcov`) et
  vérification orthographique (`typos`) ;
- [`security.yml`](./.github/workflows/security.yml) : gitleaks, `cargo-deny`,
  dependency review et planification hebdomadaire ;
- [`docker.yml`](./.github/workflows/docker.yml) : build sur les PR et publication sur
  GitHub Container Registry (`ghcr.io/bigchef-dev/telegram-userbot`) lors des push sur
  `main` et des tags `v*`.

## Licence

MIT OR Apache-2.0.
