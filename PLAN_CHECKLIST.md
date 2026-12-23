# Checklist de migration Rust — `telegram-user`

Suivi opérationnel du plan de migration NestJS/Prisma/teleproto → workspace Rust mobile-ready.
Les cases cochées correspondent à du travail implémenté et vérifié.

## Décisions d’architecture

- [x] Workspace Cargo à la racine du dépôt avec `resolver = "3"`, edition 2024, lints stricts
      (`unsafe_code = forbid`, `unwrap_used/expect_used/panic = deny`, `unused_must_use = deny`).
- [x] `userbot-core` agnostique hôte : aucun `std::env`, dotenv, `current_dir()` ni HTTP.
- [x] `thiserror` dans le core, `anyhow` uniquement dans les binaires/CLI.
- [x] Dépendances épinglées : `grammers 0.12`, `grammers-session 0.12` sans défaut `sqlite-storage`,
      `tokio 1.55`, `serde`, `thiserror 2`, `clap 4.6`.
- [x] Démo mobile sans OpenSSL ni C++ applicatif ; SQLite bundled prévu pour l’Étape 1.
- [x] Migrations versionnées dans `migrations/` avec baseline SQL idempotent et adoption
      d’une base existante (`prisma db push`, sans `_prisma_migrations`) via
      `_sqlx_migrations`.

## Étape 0 — POC MTProto et workspace

### Squelette et outillage

- [x] Workspace Cargo à la racine + crates `userbot-core` et `poc-mtproto`.
- [x] `migrations/` initialisé.
- [x] Scripts POC : `scripts/poc/run-checks.md` et `scripts/poc/db-check.sql`.
- [x] `.gitignore` : `target`, `*.session.json`, `scripts/poc/out/`.
- [x] `cargo test --workspace`, `cargo clippy --all-targets -- -D warnings`,
      `cargo fmt --check` OK.

### Session et authentification

- [x] `SessionBlob` opaque, `SessionStore` (`FileSessionStore` 0600 + `MemorySessionStore`).
- [x] Import d’une `SESSION_STRING` teleproto (format natif et format court Telethon 263 octets).
- [x] `PersistentSession` implémentant `grammers_session::Session` avec persistance sur mutation.
- [x] Import réel validé sans re-login : session autorisée, `self_id` récupéré.
- [x] Relecture de session après redémarrage du process.
- [x] Mapping `peer(PeerId::self_user())` vers le compte courant (`is_self: Some(true)`).
- [ ] Auth interactive téléphone → code → 2FA à valider en conditions réelles
      (commandes `auth` implémentées, non utilisées parce que l’import a suffi).

### Cœur MTProto

- [x] `TelegramGateway` sans types grammers/TL exposés.
- [x] `GrammersGateway` avec `ConnectionParams { retry_policy: NoRetries }`.
- [x] Flux `Update::NewMessage` : chat, sender, message id, outgoing, texte brut, entités, reply.
- [x] Traduction `MessageEntity` grammers ↔ format `{ className, offset, length, … }`
      avec offsets UTF-16.
- [x] Helpers UTF-16 testés (emoji, troncature, sous-chaînes d’entités).
- [x] Envoi de message avec entités, `reply_to`, `link_preview`.
- [x] Envoi de fichier en document (upload + `InputMessage::file`).
- [x] Lecture des métadonnées de sondage (`MessageMediaPoll`, options en octets bruts).
- [x] `messages.GetPollVotes` brut, pagination `next_offset` jusqu’à 50 pages,
      filtre `PeerUser`.
- [x] `channels.GetParticipants` avec filtre récent, total/complétude et exclusion
      opérateur/bots/comptes supprimés.
- [x] Mapping des erreurs `FLOOD_WAIT`, `CHAT_ADMIN_REQUIRED`,
      `CHANNEL_PRIVATE`/`CHANNEL_INVALID`.
- [x] Génération de liens `https://t.me/<username>/<id>` et `https://t.me/c/<channelId>/<id>`.
- [x] Résolution de profils via cache `PeerInfo`.

### Vérifications POC exécutées

- [x] Import `SESSION_STRING` + `me` + profil.
- [x] Réception d’un message sortant avec entités UTF-16
      (`listen --self-ping "Ping POC 😀"` → gras offset 0 / length 11).
- [x] Test complet sondage public : création dans les messages enregistrés, lecture,
      vote, récupération des votants (`poll-self-test`).
- [x] Commandes `poll-inspect` et `poll-votes --all --show-profiles`.
- [x] `participants` sur un supergroupe/canal de test.
- [x] `dm` vers soi-même.
- [x] `export` CSV en document.
- [x] `link` public/privé.
- [x] Vérification DB locale du legacy scheduling : 0 row `SCHEDULED` /
      `external_message_id`.
- [x] Cross-check Android : `cargo check -p userbot-core --target aarch64-linux-android`.
- [ ] Réponse réelle à une option de sondage depuis un autre compte pour valider
      `replyTo.pollOption` hors self-chat.
- [ ] Confirmer `outgoing: true` pour un message vers un tiers
      (le self-chat Telegram expose `out = false`).
- [ ] Déclencher un vrai `FLOOD_WAIT` et vérifier les secondes exactes sans sleep interne.
- [ ] Build iOS (`aarch64-apple-ios`) à exécuter sur macOS.
- [ ] Fiche go/no-go signée : **Go grammers 0.12 + TL brut** sous réserve des points
      opérateur ci-dessus.

## Arbitrages à valider avec l’opérateur

### Reproduire ou corriger les comportements existants

- [x] `.rappel send` → `EN_COURS`, `.rappel planifier` → `SCHEDULED`
      (sans rétrograder `FERME`).
- [x] `.rappel set EN_COURS` : routine d’envoi partagée `send_with_retry`
      (retry/backoff/FloodWait) sans créer de `Delivery`.
- [x] `ExecutionService` : action non supportée ou payload incomplet → `FAILED` +
      `lastError` (`unsupported_action` / `incomplete_payload`), pas `DONE`.
- [x] `deleteWorkflowData` nettoie `current_reminder_ref` et `current_poll_ref`.
- [ ] Retirer définitivement le legacy scheduling natif du code Rust ; conserver les
      colonnes pour parité de schéma.
- [ ] Reproduire à l’identique le JSON `config_payload.entities`, y compris
      `MessageEntityMentionName.userId` en chaîne.
- [x] `.group <chat_id>` retiré du parser et du `HELP_TEXT` (décision opérateur).
- [ ] Export CSV : chemin injecté `export_dir`, nom conservé, neutralisation des formules,
      purge configurable (`export_retention`, défaut 7 jours), alternative bytes pour le
      mobile.

### Choix mobile

- [ ] Choisir entre :
  - [ ] Natif Kotlin/Swift + UniFFI 0.33 (recommandé : foreground service Android,
        Keystore/Keychain, contraintes arrière-plan iOS à documenter), ou
  - [ ] Tauri v2 2.13 (UI web rapide, mais WebView + plugins natifs quand même requis).

### Points techniques à trancher à l’Étape 1

- [x] Format des timestamps : `TimestampMillis` (INTEGER millisecondes UTC) et écriture
      explicite de `updated_at` dans chaque `UPDATE`.
- [x] Migrations SQLite : baseline idempotente, colonnes legacy conservées,
      enregistrement dans `_sqlx_migrations` (sauvegarde du fichier avant adoption).
- [x] Requêtes `sqlx` runtime (pas de macros `query!`) pour la cross-compilation ; seule
      la macro `migrate!` lit le dossier `migrations/` à la compilation.
- [x] `RuntimeConfig` : `SESSION_STRING` optionnelle si `autoconnect = false`.
- [x] Redaction logs : `SecretString` avec `Debug` masqué + couche `tracing` censurant
      `session`, `sessionString`, `apiHash`, `*.session`, `*.sessionString`, `*.apiHash` ;
      sink mémoire/broadcast alimenté avec les enregistrements déjà expurgés.
- [ ] Validations sondage : public, `PeerChannel`, au moins une réponse ; bloquer les
      groupes basiques (implémentation à l’Étape 2).

## Étape 1 — Config, logs, base de données

- [x] `RuntimeConfig` typé + `validate()` fail-fast (api_id > 0, intervalles, chemins).
- [x] Mapping env → `RuntimeConfig` dans `userbot-cli` ; `DATABASE_URL=file:…` converti
      en chemin absolu.
- [x] Logging `tracing` JSON par défaut, pretty optionnel, redaction complète.
- [x] Sink de logs mémoire/broadcast pour l’UI mobile.
- [x] Pool SQLite : WAL, `busy_timeout`, `foreign_keys=ON`, connexions limitées.
- [x] Migrations SQL parité Prisma + baseline idempotent.
- [x] Repositories et types timestamps ms ; `updated_at` explicite.
- [x] Test de compatibilité sur copie de `data/telegram.db` (schéma, timestamps,
      `config_payload` avec entités).
- [x] Tests de non-régression de la sérialisation `Entity` (`className`, offsets UTF-16,
      `userId` chaîne).

## Étape 2 — Domaine, commandes et services

- [ ] DTO, newtypes (`TelegramUserId`, `ChatId`, `MessageId`, `OptionBytes`) et
      machines à états.
- [x] Parser de commandes et `HELP_TEXT` (sans `.group`, formulation réécrite).
- [x] `TextBuilder` + gestion UTF-16 des entités, `truncate_reply` (limite 4000).
- [x] Commande `.help` : handler, `CommandService` (dispatch + logs), simulation CLI
      (`userbot-cli command ".help"`) et réponse Telegram (`poc-mtproto listen --reply-commands`).
- [x] `.uncible` : désinscription depuis une réponse à une option (annulation des envois
      actifs, `OPT_OUT`, pointeur `current_reminder_ref` effacé si concerné).
- [x] Socle services : `PollAudienceService` (`mark_opt_out`, `cancel_active`) et
      `ReminderService` (`resolve_from_reply`, `remove_from_reply`), statuts métier
      (`domain::status`).
- [x] `.rappel` : sélection depuis réponse, `list`, `select`, `users`, `status`, `forget`,
      `delete`, `msg` (entités découpées), `send`, `planifier`, `set`.
- [x] Dates de `.rappel planifier` lisibles : `18h30`, `demain 9h`, `24/12 18h30`, ISO
      RFC 3339 ; heure obligatoire ; heures locales résolues en fuseau IANA
      (`SCHEDULE_TIMEZONE`, `Europe/Paris` par défaut, DST via `jiff` — `chrono-tz`
      écarté car signalé non maintenu par RUSTSEC) ; confirmation locale + UTC.
- [ ] `.sondage` (sélection, campagnes, envoi/reprise, statut, export CSV) — prochain bloc.
- [x] `PollAudienceService` : seul écrivain des subscriptions/deliveries d’audience,
      exclusion opérateur, `ensure_subscriber`, `active_recipients`,
      `cancel_workflow_active`, opt-out, `delete_workflow_data`.
- [x] `PollAudienceService::sync_voters` + `unsubscribe` : ajoute/réactive les votants,
      retire les non-votants `ACTIVE` (`UNSUBSCRIBED` / `DONE_UNSUBSCRIBED`), laisse
      `OPT_OUT` et `RESPONDED` intacts, ignore le compte de la session.
- [x] `PollSyncService` (partie rappels) : `sync_all` sur les déclencheurs `POLL_OPTION`
      actifs, `get_poll_voters` par option, logs `poll.sync` / `poll.sync_skipped`
      (sondage anonyme → aucune écriture), boucle périodique dans le listener POC
      (`POLL_SYNC_INTERVAL_MS`, tick immédiat, non réentrante).
- [ ] `PollCampaignService`, `PollSyncService` (campagnes `POLL`, `sync_non_voters`,
      `refresh_campaign_runs`).
- [x] `ReminderService` (payload `WorkflowPayload`, vues `status`/`users`, envoi/plan).
- [x] `ExecutionService` : claim atomique, transitions conditionnelles,
      `MAX_SEND_ATTEMPTS = 3`, backoff exponentiel plafonné, FloodWait sans consommer
      de tentative, `STALE_PROCESSING_MS = 5 min`, reprise `send_with_retry`.
- [ ] Suppression des messages programmés Telegram et réconciliation des envois
      `SCHEDULED` : non portés (le scheduling natif est abandonné, les envois planifiés
      sont des tâches `PENDING` exécutées par l’ordonnanceur).
- [x] Ordonnanceurs `ExecutionScheduler` / `PollSyncScheduler` : tick immédiat puis
      périodique, garde de non-réentrance, arrêt coopératif (`watch`), branchés dans le
      listener POC (`EXECUTION_POLL_INTERVAL_MS`, `POLL_SYNC_INTERVAL_MS`).
- [x] Repli « planifié à l’heure → déclenché » : une tâche due est exécutée par le tick ;
      une tâche `PROCESSING` abandonnée (> 5 min) est reprise, y compris quand sa
      livraison est restée `SENDING` (`ClaimOutcome::ReclaimedStale`).
- [x] Horloge injectable `clock::Clock` (system / fixed / set / advance) dans les services
      et ordonnanceurs : tests temporels déterministes.
- [x] Erreurs Telegram classées : `is_transient()` / `code()` ; permanent → `FAILED`
      immédiat sans retry avec `lastError` normalisé (`write_forbidden`,
      `user_deactivated`, `peer_invalid`, `message_not_found`, `admin_required`,
      `channel_private`, `unsupported_chat`, …) ; transitoire → backoff.
- [x] Tests : 133 unitaires, 15 scénarios d’intégration in-process (`tests/scenarios.rs`),
      4 tests live opt-in (`tests/live.rs`, `#[ignore]`), couverture CI `cargo-llvm-cov`
      avec seuil bloquant à 80 % (mesurée à 86,1 %).
- [ ] Runtime headless (contrôleur, signaux, arrêt propre) et ordonnanceur au niveau du
      binaire mobile (le POC porte déjà les boucles).
- [ ] Export CSV : contenu et format identiques, sortie fichier/bytes.
- [ ] Tests unitaires avec `FakeTelegramGateway` couvrant les cas limites.

## Export de contacts — vCard 4.0 (`.vcf`)

Nouvel export hors parité NestJS : générer des fichiers `.vcf` **vCard 4.0** (RFC 6350)
propres et importables partout (Nextcloud, Thunderbird, Android/DAVx⁵, iOS, Google
Contacts, Proton). Décisions par défaut à valider à l’implémentation : une seule version
par fichier (4.0, pas de mélange 3.0/4.0), pas de variante 3.0 sauf besoin client avéré.

### Format et encodage

- [ ] UTF-8 **sans BOM**.
- [ ] Fins de ligne **CRLF** (`\r\n`) uniquement, y compris la dernière ligne.
- [ ] Repli des lignes (folding) au-delà de **75 octets** : `\r\n` + espace (une ligne
      logique peut être repliée sur plusieurs lignes, jamais coupée au milieu d’un
      caractère UTF-8).
- [ ] Une carte par contact : `BEGIN:VCARD` … `END:VCARD`, `VERSION:4.0` en premier
      (ou juste après `BEGIN`), aucun champ vide inutile.

### Champs et valeurs

- [ ] `FN` (Formatted Name) obligatoire, jamais vide (repli sur `N`, `@username` ou
      `#id` si le profil Telegram est incomplet).
- [ ] `N` structuré dans l’ordre exact des 5 composants
      `N:Nom;Prénom;DeuxièmePrénom;Préfixe;Suffixe` (composants absents laissés vides).
- [ ] `UID` unique et **stable** par contact (UUIDv4 dérivé de l’identifiant Telegram ou
      stocké en base) pour éviter les doublons en CardDAV.
- [ ] `TEL` au format international **E.164** (`tel:+33612345678`, sans espaces ni
      points), avec `TYPE` adapté (`CELL`, `VOICE`, `HOME`, `WORK`).
- [ ] `EMAIL` en `TYPE=HOME,INTERNET` (ou `WORK`) quand connu.
- [ ] `URL`/`IMPP` pour un `@username` Telegram ; `NOTE` pour le libellé affiché ou
      l’identifiant Telegram (`tg://user?id=…`).
- [ ] Échappement des caractères spéciaux dans les valeurs texte (`FN`, `N`, `ORG`,
      `ADR`, `NOTE`) : `,` → `\,`, `;` → `\;`, `\` → `\\`, retour à la ligne → `\n`
      littéral.
- [ ] `ADR` sur les 7 composants
      `ADR;TYPE=…:boîte;extension;rue;ville;région;code postal;pays` (composants inconnus
      vides, jamais décalés).
- [ ] `REV` en UTC basique `YYYYMMDDTHHMMSSZ`, mis à jour à chaque génération.
- [ ] Aucun champ propriétaire (`X-…`, `item1.…`, `PHOTO` base64…) écrit ; à l’import
      d’un `.vcf` externe, les préfixes `X-`/`itemN.` sont ignorés proprement.
- [ ] `PHOTO` : ignorée par défaut ; si option activée, miniature JPEG 256×256 ou
      400×400 embarquée ou URL, jamais une image pleine résolution.

### Source, sortie et options

- [ ] Source des contacts documentée (contacts Telegram du compte, votants/participants
      d’un sondage) avec mapping des champs (`first_name`+`last_name` → `N`,
      `display_name` → `FN`, téléphone → `TEL` E.164, `username` → `URL`/`IMPP`).
- [ ] Exclusion de l’opérateur (compte de la session) et des doublons (même `UID` ou
      même téléphone normalisé).
- [ ] Écriture dans `export_dir` (chemin injecté, comme l’export CSV), nom de fichier
      horodaté, alternative `bytes` pour le pont mobile, purge liée à
      `export_retention`.
- [ ] Point d’entrée : commande CLI/POC (`poc-mtproto export-contacts <chat_id>`) et
      future API du pont mobile, sans réseau pour la sérialisation.

### Tests

- [ ] Golden files de référence (contact complet, sans téléphone, nom vide, accents et
      emoji, notes longues avec repli > 75 octets, caractères à échapper).
- [ ] Vérifications automatisées : UTF-8 sans BOM, CRLF partout, `BEGIN`/`END` équilibrés,
      `VERSION:4.0` unique, `FN` non vide, `N` à 5 composants, `TEL` E.164 valide,
      `UID` uniques dans un même fichier et stables entre deux générations.
- [ ] Test de relecture (parseur vCard de test intégré) : un fichier généré se relit sans
      perte sur les champs émis.
- [ ] Test d’import tolérant : fichier externe avec `X-…`/`itemN.`/`PHOTO` base64 ignoré
      sans erreur.

## Étape 3 — Runtime et CLI headless

- [ ] `UserbotController` : `start/stop/restart`, statut, événements broadcast,
      `AuthController` sans stdin.
- [ ] Branchement du flux `NewMessage` vers le dispatcher de commandes.
- [ ] Branchement des schedulers `Execution` et `PollSync`.
- [ ] Arrêt propre sur SIGTERM/SIGINT, flush session et DB.
- [ ] `userbot-cli` : chargement env, commande `auth`, logs, gestion des signaux.
- [ ] Tests d’intégration du cycle de vie du contrôleur.

## Étape 4 — Parité et déploiement

- [ ] Porter les 11 suites Jest en tests Rust/parité.
- [ ] Comparer les sorties face à l’oracle NestJS (commandes, deliveries, CSV, liens).
- [ ] Vérifier les scénarios FloodWait, admin requis, canal privé, compte non admin.
- [ ] Docker/CI : build, tests, clippy, fmt, cross-check Android.
- [ ] Documenter les opérations et la procédure de migration de base.

## Étape 5 — Pont mobile

- [ ] Générer les bindings Kotlin/Swift via UniFFI (ou commandes Tauri v2 selon arbitrage).
- [ ] Stockage session dans Keystore/Keychain via `SessionStore`.
- [ ] Foreground service Android + contrôle On/Off.
- [ ] Écrans minimaux : état, authentification, logs.
- [ ] Documenter les limites d’exécution en arrière-plan iOS.
