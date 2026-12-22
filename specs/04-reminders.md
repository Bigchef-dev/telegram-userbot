# 04 — Reminders (`.rappel` / `.uncible`)

Implements the `POLL_OPTION` trigger: the userbot follows one **poll option** and can
DM the people who voted for it.

Sources: `src/reminder/reminder.service.ts`, `src/command/handlers/reminder.command-handler.ts`,
`src/command/handlers/uncible.command-handler.ts`, `src/option/option-status.ts`.

## Data shape

A reminder workflow is created lazily the first time an option is selected:

- `Workflow`: `nom = "Rappel - <option text>"`.
- `Trigger`: `triggerType = "POLL_OPTION"`, `extRef = "<pollId>:<base64(optionBytes)>"`,
  `status = "EN_ATTENTE"`.
- `WorkflowStep`: `stepOrder = 1`, `actionType = "SEND_MESSAGE"`, `configPayload` is a
  `ReminderPayload`:

```jsonc
{
  "send": false,
  "text": "",
  "replyToOption": true,
  "chatId": "<chat id>",          // poll chat
  "pollMessageId": 123,           // poll message id
  "entities": [ /* optional StoredEntity[] */ ],
  "scheduledMessageId": 456,      // legacy, optional
  "scheduledFor": "ISO date"      // optional
}
```

## Selecting a reminder (`.rappel` as a reply to a poll option)

`ReminderService.selectFromReply`:

1. `resolveFromReply(event)`:
   - requires `message.replyTo.pollOption`;
   - fetches the replied message via `message.getReplyMessage()`;
   - requires the replied message to be a `MessageMediaPoll`;
   - finds the selected answer by comparing option bytes;
   - returns `{ extRef, optionText, chatId, pollMessageId }`.
2. `upsertWorkflow`: reuse existing trigger for that `extRef` (reactivate if inactive),
   else create workflow + trigger + step.
3. Fetch the operator profile (best-effort) and call
   `PollAudienceService.ensureSubscriber(userId, workflowId, { currentReminderRef: extRef, displayName, username })`.
4. Returns `Rappel sélectionné : <option text>`.

## List / select / status / users

- **`list`**: active `POLL_OPTION` triggers sorted by workflow name; current pointer
  marked `→`.
- **`select <n>`**: selects the nth active reminder; calls `ensureSubscriber` with
  `currentReminderRef = extRef`.
- **`status`**: builds a `CommandReply` with a `TextBuilder`:
  - `Rappel courant`, `État de l'option`, `Option` (`extRef`), `Message` (120-char
    single-line preview), `Envoi` (activé/désactivé), `Prochain envoi`, `Dernier envoi`;
  - then `deliveryOverview`.
- **`users`**: up to 20 users (operator excluded), sorted by subscription `createdAt`
  (fallback user `createdAt`), each showing label/link, current reminder name, and last
  delivery status + date.

### Delivery overview (`status`)

- Loads subscriptions for the workflow with status
  `ACTIVE`, `OPT_OUT`, `UNSUBSCRIBED` (operator excluded), sorted by `createdAt`.
- For each, takes the latest delivery (by `createdAt`) and maps to a display label via
  `userStatusLabel`:
  - subscription `UNSUBSCRIBED`/`OPT_OUT` → `DONE_UNSUBSCRIBED` if latest delivery is
    `DONE`/`DONE_UNSUBSCRIBED`, else `UNSUBSCRIBED`;
  - otherwise if a delivery exists (and not `UNSUBSCRIBED`/`DONE_UNSUBSCRIBED`) → its
    `deliveryStatusLabel`; else `EN_ATTENTE`.
- Assembles a count summary in fixed order:
  `DONE · SCHEDULED · FAILED · EN_COURS · EN_ATTENTE · UNSUBSCRIBED · DONE_UNSUBSCRIBED · ANNULÉ`.
- Lists up to 30 recipients (`OVERVIEW_USER_LIMIT`) as clickable labels with status and
  display date; remaining users are summarized as `… et N autre(s).`
- Missing profiles are resolved via `resolveProfiles`.

## Configuring the message

`configureMessage(userId, text, entities)` updates the step's `configPayload`:

- `text` is the command argument after `msg `, taken from `rawArgs` (preserves
  newlines and internal spaces);
- `entities` are sliced from the command message with `sliceEntities` using
  `startIndex = rawText.trimEnd().length - text.length` (the body is at the end of the
  message);
- entities are only stored if non-empty (otherwise the `entities` key is removed).

This preserves bold/italic/links; the stored text is the raw text (never the
Markdown-reparsed `message.text`).

## Sending immediately (`.rappel send`)

`ReminderService.send`:

1. **Anti-spam cooldown**: if the operator's `last_immediate_send_at` is less than
   `IMMEDIATE_COOLDOWN_MS = 5000 ms` ago → returns
   `Anti-spam : patientez encore N s avant un nouvel envoi.`
2. Requires `currentContext` (current ref → active trigger → step → operator
   subscription) and a non-empty message text (else `NotFoundException`).
3. `activeRecipients(workflowId)` (subscription `ACTIVE`, operator excluded); if empty
   returns `Aucun destinataire pour ce rappel.`
4. Cancels existing active deliveries for the workflow (`CANCELLED`).
5. Sets `payload.send = true`, drops legacy `scheduledMessageId`/`scheduledFor`.
6. Builds delivery + task operations (`mode = IMMEDIATE`, `deliveryStatus = PENDING`,
   `runAt = now`) via `buildDeliveryOperations`.
7. Transaction: create deliveries/tasks, update step payload, set
   `users.last_immediate_send_at = now`.
8. Logs `reminder.send_requested` and executes each created task immediately through
   `ExecutionService.execute(taskId)` (does not wait for the scheduler).
9. Returns `Rappel en cours d’envoi.`

Each recipient gets their own `Delivery` and `ExecutionTask`. Errors during the
individual sends are handled by the execution engine (retry/backoff); the command
already returned.

## Planning (`.rappel planifier <ISO date>`)

`ReminderService.plan`:

1. Requires `runAt >= now + 60 s` (else `NotFoundException`).
2. Requires message text and at least one active recipient.
3. Cancels existing active deliveries (`CANCELLED`).
4. Sets `payload.send = true` and `payload.scheduledFor = runAt.toISOString()`.
5. Builds deliveries with `mode = SCHEDULED`, `status = SCHEDULED`, `runAt = runAt`.
6. Transaction updating payload; no immediate execution: the `ExecutionScheduler` will
   pick the tasks up when due.
7. Returns `Rappel planifié pour N destinataire(s) à <ISO>.`

No native Telegram scheduled message is created; scheduling is entirely internal.

## Forgetting (`.rappel forget`)

- Requires a current ref.
- Cancels all active deliveries for the workflow (`CANCELLED`).
- Clears `users.current_reminder_ref` for the operator.
- Keeps the workflow data intact.

## Deleting (`.rappel delete`)

- Requires a current ref.
- Looks up the trigger; if missing, clears the pointer and says it no longer exists.
- Otherwise calls `PollAudienceService.deleteWorkflowData(workflowId, extRef)`, which:
  - deletes native scheduled messages for active `SCHEDULED` deliveries that have
    `external_message_id`;
  - clears `users.current_reminder_ref` for all users referencing this `extRef`;
  - deletes execution tasks, deliveries, subscriptions for the workflow;
  - deletes the workflow (cascades trigger and steps).
- Returns `Rappel supprimé définitivement : <workflow name>`.

## Option status (`.rappel set <state>`)

`setOptionStatus(userId, input)`:

1. Parse state via `parseOptionStatus`; unknown → message listing accepted values.
2. Load current context; record previous state.
3. Update `Trigger.status`.
4. Log `option.status_changed`.
5. If transitioning **into** `EN_COURS` (and previous ≠ `EN_COURS`), call
   `notifyPendingRecipients`.

`notifyPendingRecipients`:

- Finds active recipients that have **no delivery at all** for this trigger.
- Sends each a DM with the reminder text (from `payload.text`, trimmed) or fallback
  `Le rappel est en cours de préparation : vous êtes en attente.`
- Individual send failures are logged (`option.pending_notice_failed`) and skipped.
- Reports `En attente prévenu(s) : sent/total.` (or `Aucun destinataire à prévenir.` /
  `Tous les destinataires ont déjà été contactés.`).

## Opt-out (`.uncible`)

`ReminderService.removeFromReply`:

1. Resolve target from the replied poll option.
2. Find the trigger; if found, `PollAudienceService.markOptOut(userId, workflowId)`
   (cancel active deliveries → `CANCELLED`, subscription → `OPT_OUT`).
3. If the operator's `current_reminder_ref` equals this option, clear it.
4. Log `reminder.opt_out` and return `Rappel supprimé : <option text>`.

## Recipients

`activeRecipients(workflowId)` returns subscriptions with status `ACTIVE` (operator
excluded) as `{ subscriptionId, userId }`, ordered by `userId` ascending. Audience
mutations (creation, reactivation, unsubscription, opt-out) are handled by
`PollAudienceService` — see [06-audience-sync.md](./06-audience-sync.md).

## Flow diagram

```mermaid
sequenceDiagram
  participant Op as Operator
  participant Svc as ReminderService
  participant Aud as PollAudienceService
  participant Ex as ExecutionService
  participant Sched as ExecutionScheduler
  participant TG as Telegram

  Op->>Svc: .rappel send
  Svc->>Aud: activeRecipients
  Svc->>Svc: cancelWorkflowActive(CANCELLED)
  Svc->>Svc: create deliveries(PENDING) + tasks
  Svc->>Ex: execute(taskId) for each task
  Ex->>TG: sendMessage(recipient, text{+link})
  Ex-->>Svc: DONE / retry scheduled
  Note over Sched: On later ticks, due PENDING/SCHEDULED tasks are claimed and executed

  Op->>Svc: .rappel planifier <date>
  Svc->>Svc: create deliveries(SCHEDULED) + tasks(runAt=date)
  Sched->>Ex: findDueTaskIds + execute when runAt <= now
```
