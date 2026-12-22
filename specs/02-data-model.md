# 02 — Data Model

Source of truth: `prisma/schema.prisma`. Database: **SQLite** (`DATABASE_URL`,
default `file:../data/telegram.db`). The project does **not** use a
`prisma/migrations` folder; schema changes are applied with `npx prisma db push`
followed by `npx prisma generate` (see [10-deployment-and-operations.md](./10-deployment-and-operations.md)).

Status values are stored as `String` columns (no Prisma/SQLite enums); the allowed
values are defined as TypeScript constants under `src/delivery`, `src/option`.

## Entity/relationship overview

```mermaid
erDiagram
  USER ||--o{ SUBSCRIPTION : has
  USER ||--o{ DELIVERY : receives
  WORKFLOW ||--o{ TRIGGER : launched_by
  WORKFLOW ||--o{ WORKFLOW_STEP : contains
  WORKFLOW ||--o{ SUBSCRIPTION : has
  WORKFLOW ||--o{ CAMPAIGN_RUN : has
  TRIGGER ||--o{ DELIVERY : concerns
  TRIGGER ||--o{ CAMPAIGN_RUN : concerns
  WORKFLOW_STEP ||--o{ EXECUTION_TASK : executes_as
  WORKFLOW_STEP ||--o{ DELIVERY : concerns
  SUBSCRIPTION ||--o{ EXECUTION_TASK : schedules
  SUBSCRIPTION ||--o{ DELIVERY : generates
  CAMPAIGN_RUN ||--o{ DELIVERY : groups
  DELIVERY ||--o{ EXECUTION_TASK : backed_by
```

All foreign keys are declared with `onDelete: Cascade`, except:

- `deliveries.runId` → `campaign_runs.id` `onDelete: SetNull`
- `execution_tasks.deliveryId` → `deliveries.id` `onDelete: SetNull`

## Tables

### `users` (`User`)

| Column | Type | Notes |
| --- | --- | --- |
| `id_telegram` (PK) | `BigInt` | Telegram user id |
| `username` | `String?` | Public username cache (filled from Telegram) |
| `display_name` | `String?` | "First Last" cache |
| `current_reminder_ref` | `String?` | The operator's currently selected reminder `extRef` |
| `current_poll_ref` | `String?` | The operator's currently selected poll campaign `extRef` |
| `last_immediate_send_at` | `DateTime?` | Used for the 5 s anti-spam cooldown of `.rappel send` |
| `created_at` | `DateTime` | default `now()` |
| `updated_at` | `DateTime` | `@updatedAt` |

Notes:

- `current_reminder_ref` / `current_poll_ref` implement the "current pointer" per
  operator (per Telegram user). They are cleared on forget/delete/opt-out.
- Profiles are cached best-effort via `resolveProfiles` / `ensureSubscriber`.

### `workflows` (`Workflow`)

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `nom` | `String` | `Rappel - <option text>` or `Relance - <question>` |
| `is_active` | `Boolean` | default `true` |

### `triggers` (`Trigger`)

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `workflow_id` (FK) | `String` → `workflows.id` | cascade |
| `trigger_type` | `String` | `POLL_OPTION` or `POLL` |
| `ext_ref` | `String` | `POLL_OPTION`: `<pollId>:<base64(option)>`; `POLL`: `<pollId>` |
| `is_active` | `Boolean` | default `true` |
| `status` | `String` | Option status, default `EN_ATTENTE` (see below) |

Constraints: unique `(trigger_type, ext_ref)`; index on `ext_ref`.

### `workflow_steps` (`WorkflowStep`)

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `workflow_id` (FK) | `String` → `workflows.id` | cascade |
| `step_order` | `Int` | 1 for the single step used |
| `action_type` | `String` | only `SEND_MESSAGE` is executed |
| `config_payload` | `Json` | message text, entities, Telegram coordinates |

Constraints: unique `(workflow_id, step_order)`.

`config_payload` content is feature-specific; see `ReminderPayload`
([04-reminders.md](./04-reminders.md)) and `PollCampaignPayload`
([05-poll-campaigns.md](./05-poll-campaigns.md)).

### `subscriptions` (`Subscription`)

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `user_id` (FK) | `BigInt` → `users.id_telegram` | cascade |
| `workflow_id` (FK) | `String` → `workflows.id` | cascade |
| `status` | `String` | default `ACTIVE` |
| `created_at` | `DateTime` | default `now()` |

Constraint: unique `(user_id, workflow_id)`.

Subscription statuses (`SUBSCRIPTION_STATUS`):

| Value | Meaning |
| --- | --- |
| `ACTIVE` | Recipient eligible to receive messages |
| `OPT_OUT` | User manually opted out (`.uncible`) |
| `UNSUBSCRIBED` | No longer a voter/member (or removed from poll audience) |
| `RESPONDED` | Campaign-only: member has voted in the poll |

### `deliveries` (`Delivery`)

One row per message attempt target (one user, one trigger, one step). History is
never overwritten: a new send creates new delivery rows.

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `user_id` (FK) | `BigInt` → `users.id_telegram` | cascade |
| `trigger_id` (FK) | `String` → `triggers.id` | cascade |
| `subscription_id` (FK) | `String` → `subscriptions.id` | cascade |
| `step_id` (FK) | `String` → `workflow_steps.id` | cascade |
| `mode` | `String` | `IMMEDIATE` or `SCHEDULED` |
| `status` | `String` | default `PENDING` |
| `chat_id` | `String?` | target chat id (recipient DM) |
| `run_id` (FK) | `String?` → `campaign_runs.id` | `SetNull`; campaign grouping |
| `external_message_id` | `String?` | legacy native Telegram scheduled message id |
| `scheduled_for` | `DateTime?` | planned send time |
| `sent_at` | `DateTime?` | actual send time |
| `attempts` | `Int` | default `0` |
| `last_error` | `String?` | last failure reason |
| `created_at` | `DateTime` | default `now()` |
| `updated_at` | `DateTime` | `@updatedAt` |

Indexes: `(trigger_id, user_id, created_at)`, `(status, scheduled_for)`,
`(run_id)`.

Delivery statuses (`DELIVERY_STATUS`):

| Value | Meaning |
| --- | --- |
| `PENDING` | Created, waiting to be sent (immediate) |
| `SCHEDULED` | Planned, waiting for its `scheduled_for` time |
| `SENDING` | Currently being sent (transitional) |
| `DONE` | Sent successfully |
| `FAILED` | Gave up after `MAX_SEND_ATTEMPTS` attempts |
| `CANCELLED` | Cancelled (new send, `.rappel forget`, campaign stop, opt-out) |
| `UNSUBSCRIBED` | Cancelled because the user is no longer subscribed |
| `DONE_UNSUBSCRIBED` | Was `DONE`, then the user unsubscribed |

Derived display label (`deliveryStatusLabel`): `PENDING`/`SENDING` → `EN_COURS`,
`CANCELLED` → `ANNULÉ`, others map to themselves.

Derived display date (`deliveryDisplayDate`): `DONE` → `sent_at`; `SCHEDULED` →
`scheduled_for`; else `updated_at ?? created_at`.

Active statuses (`ACTIVE_DELIVERY_STATUSES` = `PENDING`, `SCHEDULED`, `SENDING`).
Terminal statuses (`TERMINAL_DELIVERY_STATUSES` = `DONE`, `FAILED`, `CANCELLED`,
`UNSUBSCRIBED`, `DONE_UNSUBSCRIBED`).

### `campaign_runs` (`CampaignRun`)

A campaign launch (`.sondage send` / `.sondage retry`).

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `workflow_id` (FK) | `String` → `workflows.id` | cascade |
| `trigger_id` (FK) | `String` → `triggers.id` | cascade |
| `status` | `String` | default `RUNNING` |
| `started_at` | `DateTime` | default `now()` |
| `finished_at` | `DateTime?` | |
| `target_count` | `Int` | default `0` |
| `sent_count` | `Int` | default `0` |
| `failed_count` | `Int` | default `0` |
| `cancelled_count` | `Int` | default `0` |
| `operator_id` | `BigInt?` | operator who launched |
| `message_text` | `String?` | message used for this run |
| `created_at` / `updated_at` | `DateTime` | |

Indexes: `(workflow_id, started_at)`, `(trigger_id, started_at)`.

Campaign run statuses (`CAMPAIGN_RUN_STATUS`): `RUNNING`, `COMPLETED`, `STOPPED`,
`FAILED`. Counters are recomputed by `PollSyncService.refreshCampaignRuns`.

### `execution_tasks` (`ExecutionTask`)

The in-process queue. One task per delivery.

| Column | Type | Notes |
| --- | --- | --- |
| `id` (PK) | `String` (uuid) | |
| `subscription_id` (FK) | `String` → `subscriptions.id` | cascade |
| `step_id` (FK) | `String` → `workflow_steps.id` | cascade |
| `run_at` | `DateTime` | when the task becomes due |
| `status` | `String` | default `PENDING` |
| `attempts` | `Int` | default `0` |
| `external_id` | `String?` | reserved |
| `delivery_id` (FK) | `String?` → `deliveries.id` | `SetNull` |
| `created_at` | `DateTime` | default `now()` |
| `updated_at` | `DateTime` | default `now()`, `@updatedAt` |

Indexes: `(status, run_at)`, `(delivery_id)`.

Task statuses (string literals in code): `PENDING`, `PROCESSING`, `COMPLETED`,
`FAILED`, `CANCELLED`.

## Trigger / option status

`Trigger.status` models the "option state", independent of users
(`src/option/option-status.ts`):

| Value | Meaning |
| --- | --- |
| `EN_ATTENTE` | No send launched (default) |
| `SCHEDULED` | Send planned |
| `EN_COURS` | Send in progress / campaign running |
| `FERME` | Option closed / campaign stopped |

Aliases accepted by `.rappel set` (`parseOptionStatus`):
`en_attente`, `attente`, `pending` → `EN_ATTENTE`; `scheduled`, `planifie`,
`planifié` → `SCHEDULED`; `en_cours`, `en-cours`, `encours`, `cours`, `running` →
`EN_COURS`; `ferme`, `fermé`, `closed`, `done` → `FERME`.

Unknown/missing values fall back to `EN_ATTENTE` in `optionStatusLabel`.

## State machines

### Option (Trigger) status

```mermaid
stateDiagram-v2
  [*] --> EN_ATTENTE
  EN_ATTENTE --> SCHEDULED : .rappel planifier (status is set by .rappel set today)
  EN_ATTENTE --> EN_COURS : .rappel set EN_COURS / .sondage send
  SCHEDULED --> EN_COURS : .rappel set EN_COURS
  EN_COURS --> FERME : .rappel set FERME / .sondage stop / poll closed
  EN_ATTENTE --> FERME : .sondage stop
  FERME --> EN_ATTENTE : .sondage re-selected (campaign only)
```

> Note: `.rappel planifier` and `.rappel send` in the current code do **not**
> change `Trigger.status`; status changes come from `.rappel set`, `.sondage send`,
> `.sondage stop`, and `PollSyncService` closing a poll.

### Subscription status

```mermaid
stateDiagram-v2
  [*] --> ACTIVE : ensureSubscriber (create)
  ACTIVE --> UNSUBSCRIBED : syncVoters / syncNonVoters (removed)
  UNSUBSCRIBED --> ACTIVE : ensureSubscriber (voter returns / re-subscribe)
  ACTIVE --> OPT_OUT : markOptOut (.uncible)
  ACTIVE --> RESPONDED : syncNonVoters (campaign member voted)
  RESPONDED --> ACTIVE : syncNonVoters (no longer voted)
  OPT_OUT --> [*]
```

### Delivery status

```mermaid
stateDiagram-v2
  [*] --> PENDING : immediate send
  [*] --> SCHEDULED : planned send
  PENDING --> SENDING : task claims & delivery transition
  SCHEDULED --> SENDING : task claims & delivery transition
  SENDING --> DONE : send succeeded
  SENDING --> PENDING : retry (attempt < max)
  SENDING --> SCHEDULED : FloodWait on a SCHEDULED delivery
  SENDING --> FAILED : max attempts reached
  PENDING --> CANCELLED : cancelActive / forget / stop
  SCHEDULED --> CANCELLED : cancelActive / forget / stop
  SCHEDULED --> UNSUBSCRIBED : unsubscribe (not yet sent)
  PENDING --> UNSUBSCRIBED : unsubscribe (not yet sent)
  DONE --> DONE_UNSUBSCRIBED : unsubscribe after send
  DONE --> DONE_UNSUBSCRIBED : syncVoters removal
  CANCELLED --> [*]
  FAILED --> [*]
  UNSUBSCRIBED --> [*]
  DONE_UNSUBSCRIBED --> [*]
```

### ExecutionTask status

```mermaid
stateDiagram-v2
  [*] --> PENDING
  PENDING --> PROCESSING : atomic claim
  PROCESSING --> COMPLETED : delivery DONE
  PROCESSING --> PENDING : retry or FloodWait
  PROCESSING --> FAILED : max attempts
  PENDING --> CANCELLED : delivery cancelled / subscription not ACTIVE
  PROCESSING --> CANCELLED : delivery no longer active
```

## Identity and references

- **User identity:** `users.id_telegram` (Telegram numeric id, `BigInt`).
- **Reminder key:** `Trigger.extRef = "<pollId>:<base64(optionBytes)>"`.
  The poll's option bytes are re-extracted by splitting on the last `:`.
- **Campaign key:** `Trigger.extRef = "<pollId>"`.
  `config_payload` also stores `options` as `{ optionBase64, text }[]` so the
  campaign can work even when poll answers are not re-fetched.
- **Workflow names:** `Rappel - <option text>` for reminders,
  `Relance - <question>` for campaigns. Names are cosmetic (used for lists).
