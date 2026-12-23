# POC MTProto — procédure de vérification (Étape 0)

> Ne jamais committer `poc.session.json`, `*.session.json` ni les secrets de `.env`.
> Toutes les vérifications DB se font sur une **copie** d'une base fournie explicitement
> (`DB=/chemin/telegram.db`).

## Prérequis

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p poc-mtproto
ENV="${ENV:-$HOME/.telegram-user.env}"
BIN=target/debug/poc-mtproto
```

Le binaire lit `API_ID`, `API_HASH` et éventuellement `SESSION_STRING` depuis le fichier
`--env-file` ou l'environnement. `--session` choisit le fichier de session
(`poc.session.json` par défaut, ignoré par git, permissions 0600).

## Vérifications

### 1. Import de session + autorisation + persistance

```bash
$BIN --env-file $ENV import-session --check
$BIN --env-file $ENV me
```

- **Attendu** : `imported: true` ; `authorized: true` ; `self_id` non nul ; `me` fonctionne
  après redémarrage du process ; aucun secret dans la sortie.
- Un échec `authorized: false` indique que l'import du format `StringSession` doit être
  ajusté (format natif / Telethon).

### 2. Réception `NewMessage` sortant + texte brut + entités

Test sûr sans second client (envoie un message gras à soi-même via la même connexion) :

```bash
$BIN --env-file $ENV listen --include-incoming --self-ping "Ping POC 😀"
```

Pour répéter ou cibler un groupe/canal :

```bash
$BIN --env-file $ENV listen --include-incoming \
  --self-ping "Ping POC 😀" --self-ping-count 2 --self-ping-interval-ms 4000
$BIN --env-file $ENV listen --include-incoming \
  --self-ping "Ping canal" --self-ping-chat -1001234567890
```

Puis, depuis un autre compte (ou un autre client Telegram), répondre à une option d'un
sondage avec `.rappel msg Test 😀 **gras**` dans un second terminal avec
`$BIN --env-file $ENV listen`.

> **Important** : une seule connexion par session à la fois. Telegram ne délivre les
> updates qu'à une seule connexion par clé de session : lancer `me`, `dm`, `poll-votes`
> ou un second `listen` avec le même `poc.session.json` pendant que `listen` tourne coupe
> la réception du premier. Le verrou (`poc.session.json.lock`) fait échouer le second
> processus avec `session déjà utilisée par un autre processus`. Pour envoyer un message
> de test sans second client, utiliser `--self-ping` (même processus).

- **Attendu** : une ligne JSON par message, `raw_text` exact, `entities` aux
  offsets/length UTF-16, `reply.poll_option_base64` présent et égal à l'option répondue.
  Sans `--include-incoming`, seuls les messages sortants sont affichés.

### 2 bis. Commande `.help` (parser + dispatcher + réponse)

Simulation locale (sans réseau) :

```bash
cargo run -p userbot-cli -- command ".help"
cargo run -p userbot-cli -- command ".option 1 2"
```

Réponse réelle via Telegram (message sortant, même connexion) :

```bash
$BIN --env-file $ENV listen --include-incoming --reply-commands \
  --self-ping ".help" --self-ping-chat <chat_id> --self-ping-interval-ms 2500
```

- **Attendu** : `.help` produit une réponse dans le même chat, en reply du message de
  commande (`linkPreview: false`), contenant l'aide (sections Rappels / Sondages / Divers,
  sans `.group`). `.option …` et `.sondage` (reconnue mais non implémentée) répondent
  `Commande inconnue. Utilisez .help`.
- Vérifier aussi que le message de réponse (qui ne commence pas par `.`) ne déclenche pas
  de nouvelle commande.
- `.rappel` sans rappel courant répond `Aucun rappel configuré.` (test :
  `--self-ping ".rappel list"`), `.rappel` sans réponse à une option fait de même,
  `.rappel status` répond `Aucun rappel courant. Répondez à une option avec .rappel ou
  utilisez .rappel list.` et `.rappel` avec une syntaxe inconnue affiche l'usage.
- `.uncible` sans réponse à une option répond `Usage: répondez au message de l’option avec
  .uncible` (même test avec `--self-ping ".uncible"`). Les cas complets (`.rappel` puis
  `.uncible` en réponse à une option de sondage) se vérifient avec deux comptes ou sur une
  base copiée contenant un déclencheur `POLL_OPTION` / un abonnement `ACTIVE`.
- Les envois `.rappel send` partent immédiatement (tâches exécutées par le listener) ; les
  envois `.rappel planifier` restent `PENDING`/`SCHEDULED` en base jusqu'à ce que
  l'ordonnanceur de l'étape 3 les traite (`ExecutionService::find_due_task_ids`).
- Synchro des votants : au lancement du listener puis toutes les `POLL_SYNC_INTERVAL_MS`,
  un événement `{"poll_sync": {"added": N, …}}` est émis quand des abonnements changent.
  Après le premier tick, `.rappel status` d'une option votée doit lister les votants
  (`Envois des utilisateurs (N) :` + lignes `EN_ATTENTE`), et `.rappel list` rester
  inchangé. Un sondage anonyme ou une erreur réseau ne doit rien créer
  (`poll.sync_skipped`, journalisé).
- Dates de `.rappel planifier` (heure obligatoire) : `demain 9h`, `24/12 18h30`, `18h30`,
  `2026-12-24T18:00Z`. Vérifier que la confirmation affiche l'heure locale et l'heure UTC
  (ex. `le 24/12/2026 à 18h00 (UTC+01:00) — 17:00 UTC` avec `SCHEDULE_TIMEZONE=Europe/Paris`),
  que `demain` sans heure répond `Précisez l’heure (ex. : demain 9h, 24/12 18h30).` et
  qu'une saisie incomprise réaffiche l'usage.

### 2 bis. Tests automatisés (avant toute vérification manuelle)

```bash
cargo test --workspace --all-features --locked
```

- 133 tests unitaires + 15 scénarios d'intégration (S1–S15) : rappel complet, `.rappel
  planifier` déclenché à l'échéance, reprise d'une tâche `PROCESSING` abandonnée,
  retries/backoff, FloodWait, erreurs permanentes, `.uncible`, non-votants, suppression,
  concurrence, redémarrage, anti-spam, ids Telegram non récupérables.
- Suite live (jamais en CI, session réelle, nettoyage automatique) :
  `set -a && . ./.env && set +a && cargo test -p userbot-core --features test-support --test live -- --ignored --nocapture`.
  Elle couvre notamment `get_poll_voters` (public/anonime), les ids inrécupérables et la
  livraison réelle d'une tâche due + d'une tâche restée `SENDING` après crash.

### 2 ter. Export de contacts vCard 4.0

```bash
$BIN --env-file $ENV export-contacts --output /tmp/contacts.vcf
$BIN --env-file $ENV export-contacts <chat_id> --output /tmp/participants.vcf
$BIN --env-file $ENV export-contacts <chat_id> --poll-message-id <id> \
  --option-base64 MA== --output /tmp/votants.vcf
```

- **Attendu** : résumé JSON `{"written": true, "contacts": N, "skipped": S, "source":
  "telegram_contacts|chat_audience|poll_voters", "bytes": B}` ; fichier UTF-8 sans BOM,
  lignes CRLF ≤ 75 octets, `BEGIN:VCARD`/`VERSION:4.0`/`FN`/`N`/`UID`/`REV`/`END:VCARD`,
  `TEL;VALUE=uri;TYPE=cell,voice:tel:+…` en E.164.
- Sans `--output` : fichier `contacts-AAAAMMJJ-HHMMSS.vcf` dans `EXPORT_DIR` (0600) et
  purge des exports plus vieux que `EXPORT_RETENTION_DAYS` ; `--dry-run` n'écrit rien.
- Enrichissement (par défaut) : le résumé JSON contient
  `"enriched": {"bios": …, "group_lists": …, "failures": 0}` ; les cartes enrichies
  portent `NICKNAME:<username>` + `URL:https://t.me/<username>`, `NOTE:<bio>\nTelegram
  tg://user?id=…` et `CATEGORIES:<Groupe A>,<Groupe B>` (triés, dédoublonnés, ≤ 3 grâce
  à `--max-groups`, 3 par défaut). Avec `--without-bio --without-groups`, aucun appel
  réseau d'enrichissement, `enriched` à zéro et aucun `CATEGORIES`.
- Contrôle rapide : `grep -c '^BEGIN:VCARD' fichier.vcf` = nombre de contacts ; aucun
  `X-`, `item1.` ou `PHOTO` base64.

### 3. Sondage public : métadonnées et octets d'option

Test complet auto-porteur (envoie un sondage public à soi-même dans les messages
enregistrés, le relit, vote pour `o` puis récupère les votants) :

```bash
$BIN --env-file $ENV poll-self-test
```

Puis avec un sondage public existant :

```bash
$BIN --env-file $ENV poll-inspect <chat_id> <poll_message_id>
```

- **Attendu** : `public_voters: true`, `closed`, `multiple_choice`, `quiz`, `question`
  corrects ; chaque `option_base64` correspond aux `optionBase64` existants de la base
  (ex. `MA==` pour l'option `0`).

### 4. `messages.GetPollVotes` (pagination 50 × 100)

```bash
$BIN --env-file $ENV poll-votes <chat_id> <poll_message_id> --option-base64 bw== --show-profiles
$BIN --env-file $ENV poll-votes <chat_id> <poll_message_id> --all
```

- **Attendu** : `found: true`, `pages` cohérent avec le nombre de votants (max 50),
  uniquement des `user_ids` de type User, union correcte en `--all`. `found: false`
  signale un sondage anonyme, une permission manquante ou une pagination incomplète.

### 5. `channels.GetParticipants` (audience, complétude, erreurs)

```bash
$BIN --env-file $ENV participants <chat_id> --show-profiles
```

- **Attendu** : `total`, `complete`, `count` ; `user_ids` excluent l'opérateur et les
  bots/comptes supprimés ; tester aussi avec un compte non admin (attendu :
  `droits d'administrateur requis` ou audience incomplète) et après avoir quitté le canal
  (`groupe/canal privé ou inaccessible`).

### 6. `sendMessage` : entités, `reply_to`, `link_preview`

Créer un fichier d'entités au format stocké :

```json
[
  {"className":"MessageEntityBold","offset":0,"length":4},
  {"className":"MessageEntityTextUrl","offset":5,"length":5,"url":"https://example.org"},
  {"className":"MessageEntityMentionName","offset":11,"length":5,"userId":"123456789"}
]
```

```bash
$BIN --env-file $ENV dm <chat_id> "Gras 😀 https://example.org cible" \
  --entities-file entities.json --no-link-preview
```

- **Attendu** : rendu Telegram identique à la version NestJS, pas de décalage avec
  l'emoji, `MentionName` accepté avec `userId` en chaîne. Tester une réponse en groupe
  avec `--reply-to <message_id>` et comparer `link_preview` activé/désactivé.

### 7. `sendFile` forcé en document (CSV)

```bash
$BIN --env-file $ENV export <chat_id>
```

- **Attendu** : fichier reçu comme **document** (pas converti en photo/preview), nom
  `poc-export-<pid>.csv`, caption présente, contenu avec `;`, guillemets et retour ligne
  intact.

### 8. `buildMessageLink`

```bash
$BIN --env-file $ENV link <chat_id> <message_id>
```

- **Attendu** : `https://t.me/<username>/<id>` pour un canal public, et
  `https://t.me/c/<channelId>/<id>` pour un canal privé — comparer au `messageLink`
  stocké en base.

### 9. Profils

```bash
$BIN --env-file $ENV profile <user_id>
```

- **Attendu** : `found: true` pour un votant/membre issu des vérifications 4 ou 5
  (cache `PeerInfo` alimenté), `found: false` proprement sinon, `self_id` via `me`.

### 10. `FloodWait`

```bash
$BIN --env-file $ENV flood <chat_id> --calls 50 --interval-ms 200
```

- **Attendu** : en cas de flood, `kind: "flood_wait"` et `seconds` exacts, sans sleep
  interne (le retry policy est `NoRetries`). Si aucun flood n'est déclenché, augmenter le
  nombre d'appels sur un canal de test peu sollicité.

### 11. Legacy scheduling

```bash
cp "$DB" /tmp/poc-telegram.db
sqlite3 /tmp/poc-telegram.db < scripts/poc/db-check.sql
```

- **Attendu** : `legacy_scheduled_rows = 0` (confirmé sur la base locale).

### 12. Cross-compilation mobile (Android)

```bash
rustup target add aarch64-linux-android   # déjà installé si disponible
cargo check -p userbot-core --target aarch64-linux-android
```

- **Attendu** : compilation sans OpenSSL ni C++ applicatif (seul SQLite bundled le sera
  à l'Étape 1). Le build iOS (`aarch64-apple-ios`) est à exécuter sur macOS.

## Critères go/no-go

**Go** si les vérifications 1–10 + 11 + 12 passent (ou un écart mineur documenté et
contournable). **No-go** si échec sur : octets `replyTo.pollOption` (3), pagination
complète `GetPollVotes` (4), fidélité entités/UTF-16 (2/6), secondes `FloodWait` (10) ou
cross-compilation mobile (12).
