Voici la critique du modèle précédent et la proposition d'une architecture orientée "Événements & Workflows", conçue pour une extensibilité maximale.

### Critique des limites du MCD précédent

1. **Couplage rigide au concept exclusif de "Sondage" :** Le modèle liait l'action directement à `OPTION_SONDAGE`. Si demain le bot doit réagir à un bouton *inline*, une commande texte (`/rappel`), ou un paiement, il faudrait modifier la structure centrale de la base.
2. **Configuration des actions monolithique :** La table `REGLE_ACTION` mélangeait tous les paramètres possibles (`template_text`, `target_chat_id`, `delay_seconds`). Ajouter une nouvelle action (ex: "Bannir un utilisateur", "Envoyer une image") forcerait l'ajout constant de nouvelles colonnes souvent vides (NULL).
3. **Absence de notion de "Scénario" :** Lier une option de sondage directement à N actions indépendantes rend complexe la création de séquences logiques (ex: *Envoyer message -> Attendre 2 jours -> Ajouter au groupe -> Attendre 1 jour -> Envoyer rappel*).
4. **Redondance relationnelle :** La table d'exécution pointait à la fois vers l'inscription, l'action et l'utilisateur, créant une redondance source d'incohérences.

---

### Le nouveau modèle : Orienté "Workflows"

Pour garantir une extensibilité totale, ce modèle abstrait les concepts. On ne parle plus de "Sondages" et de "Rappels", mais de **Déclencheurs (Triggers)** qui lancent des **Scénarios (Workflows)** composés d'**Étapes (Steps)** configurées dynamiquement.

#### Modèle conceptuel (Merise)

```text
[ DECLENCHEUR ] 0,n --- lancer --- 1,1 [ WORKFLOW ] 1,1 --- contenir --- 1,n [ ETAPE_WORKFLOW ]
                                            |
                                         generer
                                            |
                                            | 0,n
[ UTILISATEUR ] 1,1 --- souscrire --- 0,n [ ABONNEMENT ]
                                            | 1,1
                                            |
                                         planifier
                                            |
                                            | 0,n
                                    [ TACHE_EXECUTION ] 1,1 --- executer --- 1,1 (ETAPE_WORKFLOW)

```

---

### Dictionnaire des Entités (Extensibilité par le JSON)

* **UTILISATEUR** (`id_telegram`, `username`)
* La cible des actions.


* **WORKFLOW** (`id_workflow`, `nom`, `description`, `est_actif`)
* Le conteneur du scénario (ex: "Campagne Inscription Formation").


* **DECLENCHEUR** (`id_declencheur`, `type_evenement`, `reference_externe`, `id_workflow`)
* Le point d'entrée universel.
* `type_evenement` peut être : `POLL_OPTION`, `COMMAND`, `CALLBACK_BUTTON`, `WEBHOOK`.
* `reference_externe` stocke l'ID de l'option du sondage, ou le texte de la commande. Le système ne dépend plus structurellement de la table `SONDAGE`.


* **ETAPE_WORKFLOW** (`id_etape`, `ordre`, `type_action`, `configuration_json`)
* **La clé de l'extensibilité.** Au lieu d'avoir des colonnes fixes, `type_action` définit ce que fait le bot (`SEND_MSG`, `ADD_TO_GROUP`, `WAIT_TIME`, `API_CALL`).
* `configuration_json` contient les paramètres spécifiques à l'action. On peut ajouter 100 nouvelles fonctionnalités sans jamais modifier la base de données.


* **ABONNEMENT** (`id_abonnement`, `date_creation`, `statut`)
* L'état global de l'utilisateur dans ce workflow (`EN_COURS`, `TERMINE`, `DESINSCRIT`). S'il se désinscrit, les tâches futures liées à cet abonnement sont annulées.


* **TACHE_EXECUTION** (`id_tache`, `date_planifiee`, `statut`, `resultat_json`)
* La file d'attente réelle (Worker/Cron). Chaque ligne représente l'exécution d'une `ETAPE_WORKFLOW` pour un `ABONNEMENT`.



---

### Passage au MLD (Schéma relationnel SQL)

| Table | Colonnes et Types (Exemple PostgreSQL/SQLite) | Explication |
| --- | --- | --- |
| **utilisateur** | `id` (PK, int), `username` (varchar) | L'ID Telegram reste la clé primaire. |
| **workflow** | `id` (PK, uuid), `name` (varchar), `is_active` (bool) | Regroupe une suite logique d'actions. |
| **declencheur** | `id` (PK, uuid), `workflow_id` (FK), `trigger_type` (varchar), `ext_ref` (varchar) | `trigger_type='POLL'`, `ext_ref='poll_id:option_id'`. Extensible à l'infini. |
| **etape_workflow** | `id` (PK, uuid), `workflow_id` (FK), `step_order` (int), `action_type` (varchar), `config_payload` (JSONB) | Le `JSONB` permet de stocker `{ "chat_id": 123, "text": "Salut" }` ou `{ "delay_hours": 48 }`. |
| **abonnement** | `id` (PK, uuid), `user_id` (FK), `workflow_id` (FK), `status` (varchar) | `status` : `ACTIVE`, `OPT_OUT`. |
| **tache_execution** | `id` (PK, uuid), `abonnement_id` (FK), `etape_id` (FK), `run_at` (timestamp), `status` (varchar) | Le scheduler lit cette table. `run_at` gère les rappels différés. |

### Déroulement d'un cas pratique avec ce modèle

1. **Déclenchement :** L'utilisateur clique sur l'Option 2 d'un sondage. Le bot cherche dans `declencheur` si `ext_ref` correspond à cette option.
2. **Identification du Workflow :** Le déclencheur trouve le `WORKFLOW` "Rappel Événement".
3. **Abonnement :** Un `ABONNEMENT` est créé pour cet utilisateur.
4. **Planification :** Le système lit les `ETAPE_WORKFLOW` :
* *Étape 1 (action_type: SEND_MSG)* : Crée une `TACHE_EXECUTION` avec `run_at = NOW()`.
* *Étape 2 (action_type: ADD_TO_GROUP)* : Crée une `TACHE_EXECUTION` avec `run_at = NOW()`.
* *Étape 3 (action_type: SEND_MSG, délai)* : Crée une `TACHE_EXECUTION` avec `run_at = NOW() + 2 jours` (le rappel).


5. **Désinscription (opt-out) :** Si l'utilisateur envoie "/stop", son `ABONNEMENT` passe en "OPT_OUT", et le Worker ignore ou supprime toutes les `TACHE_EXECUTION` futures liées à cet abonnement.
---

## Implémentation retenue : entité ENVOI (Delivery)

Le statut métier de l'envoi est porté par une entité dédiée, distincte de la tâche technique de file d'attente.

```text
[ UTILISATEUR ] 1,1 --- effectuer --- 0,n [ ENVOI ] 0,n --- concerner --- 1,1 [ DECLENCHEUR ]
[ ENVOI ] 1,1 --- s'appuyer sur --- 0,1 [ TACHE_EXECUTION ]
```

### Champs

| Entité | Champs |
| --- | --- |
| **ENVOI** (`deliveries`) | `id`, `user_id`, `trigger_id`, `subscription_id`, `step_id`, `mode` (`IMMEDIATE`/`SCHEDULED`), `status`, `chat_id`, `external_message_id`, `scheduled_for`, `sent_at`, `attempts`, `last_error`, `created_at`, `updated_at` |
| **TACHE_EXECUTION** (`execution_tasks`) | inchangée + `delivery_id` : tâche exécutée par le scheduler interne (sans Redis), un envoi immédiat = une tâche |

Une ligne `ENVOI` par envoi : l'historique n'est plus écrasé (l'ancienne contrainte d'unicité `subscription_id` + `step_id` est supprimée).

### États

- Envoi immédiat : `PENDING → SENDING → DONE | FAILED`
- Envoi planifié : `SCHEDULED → DONE | FAILED`
- `FAILED` seulement après 3 tentatives (backoff de 15 s puis 30 s).
- `CANCELLED` lors d'un `.rappel forget`, d'un nouvel envoi ou d'un `.uncible`.

### Affichage par pointeur

`.rappel send` envoie un **DM à chaque votant actif** (hors compte de la session). Chaque destinataire possède donc son propre envoi et son propre statut.

`.rappel status` affiche les abonnés du pointeur en excluant automatiquement le compte Telegram de la session (`getMe`) :

`DONE: n · SCHEDULED: n · FAILED: n · EN_COURS: n · EN_ATTENTE: n · UNSUBSCRIBED: n · DONE_UNSUBSCRIBED: n · ANNULÉ: n`

- `EN_ATTENTE` : aucun envoi créé pour cet utilisateur (ex. prochain rappel pas encore lancé) ;
- `DONE` : le DM a bien été envoyé à cet utilisateur ;
- `DONE_UNSUBSCRIBED` : l'utilisateur a reçu le message puis s'est désinscrit.

Chaque utilisateur est identifié par son nom Telegram (`Prénom Nom`), à défaut son `@username`, à défaut `#<id>`.

- **Tri** : les destinataires sont listés dans l'ordre d'inscription (`subscriptions.created_at` croissant), pas par identifiant.
- **Libellé** : `@username` public en priorité, sinon `Prénom Nom`, sinon `#<id>`.
- **Liens** : `https://t.me/<username>` quand le compte a un nom d'utilisateur (seul lien 100 % fiable), sinon repli `tg://user?id=<id>` qui ouvre le profil par identifiant.
- Les usernames manquants sont résolus via Telegram (`getProfile`) puis mis en cache dans `users.username`.
- Le message de statut est tronqué à la limite Telegram (4096), avec suppression des entités hors du texte conservé.

### Planification

`.rappel planifier` crée un envoi `SCHEDULED` et une tâche interne par destinataire, à la même échéance. Aucun message natif Telegram n'est programmé : le scheduler interne exécute chaque DM à l'heure prévue. L'ancienne réconciliation native (`externalMessageId`) reste supportée pour les envois historiques.

### Désinscription

`.uncible` ne désactive plus le déclencheur global : il passe l'abonnement de l'auteur en `OPT_OUT` et annule ses envois actifs.

### Application du schéma

Le projet n'utilise pas de dossier `prisma/migrations`. Après une modification du schéma :

```bash
npx prisma generate
npx prisma db push
```

### Synchronisation périodique des votants

Le scheduler `PollSyncScheduler` interroge Telegram toutes les `POLL_SYNC_INTERVAL_MS` (60 s par défaut) pour chaque pointeur `POLL_OPTION` actif :

1. récupère les votants de l'option via `messages.GetPollVotes` ;
2. ajoute un abonnement `ACTIVE` pour chaque nouveau votant (hors compte de la session) ;
3. réactive un abonné qui revote après s'être désinscrit ;
4. marque `UNSUBSCRIBED` un abonné actif qui n'apparaît plus parmi les votants.

Lors d'une désinscription, l'envoi actif de cet utilisateur est annulé et passé en `UNSUBSCRIBED` ; s'il était déjà `DONE`, il devient `DONE_UNSUBSCRIBED`.

Le compte Telegram de la session (l'opérateur) est exclu des destinataires, des envois et de l'affichage.

La liste des votants n'est disponible que pour les sondages **publics** (`publicVoters`). Pour un sondage anonyme, la synchronisation est ignorée et aucun utilisateur n'est marqué désinscrit.

### Suppression définitive

`.rappel delete` supprime le workflow cible et toutes ses données : déclencheur, étapes, abonnements, envois et tâches. Les envois actifs sont annulés et la référence courante des utilisateurs est effacée.

### Exécution des envois

Les tâches ne dépendent plus de Redis/BullMQ. `ExecutionScheduler` scanne la table `execution_tasks` toutes les `EXECUTION_POLL_INTERVAL_MS` et exécute directement les tâches dues via `ExecutionService` :

- le claim atomique `PENDING → PROCESSING` empêche deux instances d'exécuter la même tâche ;
- `send` déclenche aussi l'exécution immédiate, sans attendre le prochain scan ;
- une tâche supprimée entre-temps est ignorée ;
- une annulation (`UNSUBSCRIBED`, `.rappel forget`, `.rappel delete`) qui survient juste avant l'envoi est détectée par une transition conditionnelle `PENDING → SENDING`.

### Gestion unique des abonnés

`PollAudienceService` est le seul point d'écriture de la liste des personnes liées à un pointeur :

- `ensureSubscriber` : crée ou réactive un abonnement, sans doublon ;
- `syncVoters` : réconcilie la liste des votants du sondage ;
- `markOptOut` : désinscription manuelle (`.uncible`) ;
- `cancelActive` : annule les envois actifs ;
- `deleteWorkflowData` : supprime toutes les données d'un pointeur (`.rappel delete`).

`ReminderService` et `PollSyncService` ne manipulent plus directement `subscriptions` en écriture.

### Logging (Pino)

Le logger global Nest est remplacé par `PinoLoggerService` (`src/logging/pino-logger.service.ts`) :

- logs JSON structurés : `level`, `time`, `service`, `context`, `event`, `msg` et champs métier ;
- les `Logger` Nest existants passent automatiquement par Pino ;
- erreurs sérialisées dans `err` (message + stack) ;
- champs sensibles (`session`, `sessionString`, `apiHash`) expurgés ;
- variables : `LOG_LEVEL` (`info` par défaut), `LOG_PRETTY=true` pour un rendu lisible en local (via `pino-pretty`).

Événements principaux : `command.completed`, `command.failed`, `reminder.send_requested`, `reminder.scheduled`, `execution.done`, `execution.failed`, `execution.skipped`, `delivery.done`, `poll.sync`, `telegram.connected`.

### Formatage des messages (entités)

`.rappel msg` conserve la mise en forme Telegram (gras, italique, souligné, liens hypertexte personnalisés…), pas seulement le texte :

- le texte stocké provient de `message.rawText`, jamais de `message.text` : ce dernier renvoie une version ré-analysée en Markdown (réinsère `**`), ce qui décalait tous les offsets d'entités ;
- les entités sont découpées sur la partie du message qui est réellement conservée, puis décalées (`sliceEntities`) ;
- elles sont stockées en JSON (`{ className, offset, length, ... }`) dans `config_payload.entities` ;
- à l'envoi, elles sont reconstruites (`deserializeEntities`) et transmises via `formattingEntities`, sans re-parsing.

### État de l'option (indépendant de la personne)

Chaque pointeur `POLL_OPTION` porte un état propre, stocké dans `triggers.status` :

| État | Signification |
| --- | --- |
| `EN_ATTENTE` | aucun envoi lancé pour cette option (défaut) |
| `SCHEDULED` | envoi planifié |
| `EN_COURS` | envoi en cours |
| `FERME` | option clôturée |

`.rappel status` affiche `État de l'option : <état>` en tête de la vue.

`.rappel set <état>` définit l'état manuellement (alias acceptés : `attente`, `pending`, `planifie`, `en_cours`, `running`, `ferme`, `closed`, `done`).

Lors du passage à `EN_COURS` (et seulement pendant cette transition), le bot envoie un message aux destinataires qui n'ont encore **aucun envoi** pour cette option, pour leur signaler qu'ils sont en attente. Le message utilisé est celui de `.rappel msg`, avec un texte de repli sinon.
