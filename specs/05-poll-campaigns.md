# 05 — Poll Campaigns (`.sondage`)

Implements the `POLL` trigger: re-engage **members of a supergroup/channel who did not
vote** in a poll.

Sources: `src/poll/poll-campaign.service.ts`,
`src/command/handlers/poll.command-handler.ts`.

## Validation rules (poll selection)

Selecting a poll (`.sondage` in reply to a poll message) enforces:

- the replied message must be a poll (`MessageMediaPoll`);
- the poll must be **public** (`publicVoters = true`) — anonymous polls are rejected
  because Telegram does not expose voters;
- the poll must be in a **supergroup or channel** (`PeerChannel`). Private chats and
  basic groups are rejected (no reliable message link);
- the poll must contain at least one answer.

Errors are thrown as `NotFoundException` and shown to the user.

## Data shape

- `Workflow`: `nom = "Relance - <question>"`.
- `Trigger`: `triggerType = "POLL"`, `extRef = "<pollId>"`, `status = "EN_ATTENTE"`.
- `WorkflowStep`: `actionType = "SEND_MESSAGE"`, `configPayload` is a
  `PollCampaignPayload`:

```jsonc
{
  "send": false,
  "text": "",
  "entities": [ /* optional StoredEntity[] */ ],
  "chatId": "<chat id>",
  "pollMessageId": 123,
  "pollId": "<poll id>",
  "question": "...",
  "options": [{ "optionBase64": "...", "text": "..." }],
  "messageLink": "https://t.me/... or null",
  "publicVoters": true,
  "multipleChoice": false,
  "quiz": false
}
```

`upsertWorkflow` (on selection):

- if a trigger already exists: refresh the payload fields/options, set `isActive = true`,
  and reset `status` from `FERME` to `EN_ATTENTE`;
- else create workflow + trigger + step.

The operator's current campaign is stored in `users.current_poll_ref`.

## Selection and listing

- **`.sondage` (reply)** → `selectFromReply`: resolve from reply, `upsertWorkflow`,
  `setCurrentRef`, respond with the question, direct link, option count and hints.
  The response notes that the direct link is added automatically because Telegram
  forbids forwarding a public-voter poll.
- **`.sondage list`** → lists all `POLL` triggers with status label and current marker.
- **`.sondage select <n>`** → sets `current_poll_ref` to the nth campaign.

## Message configuration

`configureMessage` sets `payload.text` and (if present) `payload.entities`, identical
to the reminder message flow (`rawArgs` body at the end of the message, `sliceEntities`
on `rawText`).

## Launching a run (`.sondage send`)

Preconditions (`assertSendable` and guards):

1. Message text must be non-empty.
2. Trigger must be active; status must not be `FERME`.
3. No concurrent launch for the workflow (`launching` in-memory set).
4. No active run: no delivery with an active status (`PENDING`/`SCHEDULED`/`SENDING`)
   for the trigger (`assertNoActiveRun`).

Recipient resolution (`resolveRecipients`, scope `only_not_delivered`):

1. `refreshPoll(payload)`: re-fetch the poll message from Telegram. Requires it to
   exist, be public, and have answers; if `poll.closed` → `NotFoundException`
   (`Le sondage est clôturé...`). Returns current `poll` and `options`.
2. `getChatAudience(chatId)`: requires `complete = true`, else `NotFoundException`
   about missing permissions.
3. `getPollVotersAll(chatId, pollMessageId, options)`: union of voters across all
   options; `null` (anonymous/permission/limit) → `NotFoundException`.
4. `PollAudienceService.syncNonVoters(workflowId, audience, voters, { markRemoved: true })`.
5. `activeRecipients(workflowId)`.
6. `latestDeliveryStatuses(triggerId, subscriptionIds)`: latest delivery status per
   subscription.
7. Filter by scope:
   - `only_not_delivered`: keep recipients whose latest status is **not** `DONE` and
     **not** `DONE_UNSUBSCRIBED`;
   - `only_failed`: latest status === `FAILED`;
   - `everyone`: no filter (type exists; not exposed as a command today).

If no recipients remain:

- if `nonVotersSize === 0` → `Tous les membres ont répondu (audience, voters)`;
- else → `Aucun non-répondant restant à relancer : N non-répondant(s) ont déjà reçu le message.`

Otherwise:

1. `buildMessageLink(chatId, pollMessageId)` (best-effort; may be `null`).
2. `launchRun(campaign, recipients, link, operatorId)`:
   - create `CampaignRun` (`RUNNING`, `targetCount`, `operatorId`, `messageText`);
   - update payload: `send = true`, `messageLink = link ?? existing`;
   - build deliveries (`mode = IMMEDIATE`, `status = PENDING`, `runAt = now`,
     `runId = run.id`) and tasks;
   - transaction: create deliveries/tasks, set trigger `status = EN_COURS`,
     `isActive = true`, update step payload;
   - on transaction failure, mark run `FAILED` and rethrow.
3. Log `poll.campaign_started` and return counts + tracking hints.

Actual sends happen asynchronously via the execution scheduler (rate-limited by
`CAMPAIGN_SEND_DELAY_MS` between tasks in a scan).

## Retrying failures (`.sondage retry`)

Same guards as `send`. Resolves recipients with scope `only_failed` (latest delivery
`FAILED`). If none → `Aucun échec à reprendre.` Otherwise launches a new run and logs
`poll.campaign_retry`.

## Status (`.sondage status`)

Builds a `CommandReply`:

1. Tries live data:
   - `refreshPoll` (detects `closed`);
   - `getChatAudience`;
   - `getPollVotersAll`;
   - if voters available: computes audience size, voters that are members, non-voters;
     calls `syncNonVoters(markRemoved: audience.complete)`; warns if audience incomplete
     or voters unavailable.
   - On error, records a warning message instead of failing the command.
2. Counts subscriptions by status (`RESPONDED`, `ACTIVE`).
3. Latest `CampaignRun` for the trigger; counts deliveries (`countDeliveries`) and
   fetches up to `STATUS_USER_LIMIT = 20` delivery rows (with user/subscription).
4. Renders: poll question, link, state (`CLÔTURÉ` or option status), message preview,
   audience/voters/non-voters, subscription counts, last run date + status + counts
   (`Ciblés`, `DONE`, `FAILED`, `en attente`, `annulés`), then up to 20 recipients with
   labels, status, date, attempts.
5. Footer with hints to other commands.

Per-recipient display label (`deliveryLabel`):
`RESPONDED` if subscription `RESPONDED`; `UNSUBSCRIBED` if subscription
`UNSUBSCRIBED`/`OPT_OUT`; otherwise `deliveryStatusLabel(delivery.status)`.

## Users pagination (`.sondage users [page]`)

- Uses the latest `CampaignRun`; no run → message to run `send`.
- Page size `USER_PAGE_SIZE = 20`; page is clamped to `[1, pages]`.
- Rows ordered by delivery `createdAt` asc, showing label/link, status, date,
  attempts, and truncated `lastError` (120 chars).
- Shows a `Page suivante : .sondage users N+1` hint when relevant.

## History (`.sondage history`)

Lists the last 10 runs (newest first): `startedAt — status — ciblés N · DONE ·
FAILED · annulés`, using `countDeliveries` per run.

## Export (`.sondage export`)

- Collects all subscriptions of the workflow with the latest delivery.
- Writes a CSV to `<cwd>/data/exports/sondage-<pollId>-<timestamp>.csv`.
- Columns: `userId, username, displayName, subscriptionStatus, lastDeliveryStatus,
  attempts, lastError, sentAt, runId`.
- CSV escaping quotes values containing `" , \n \r ;` and doubles `"`.
- Returns a `CommandReply` with `file` so the listener sends it as a document.

## Stop (`.sondage stop`)

- Guarded by the `launching` set.
- Cancels active deliveries (`CANCELLED`).
- Transaction: trigger `status = FERME`; running `CampaignRun`s → `STOPPED` with
  `finishedAt`.
- Logs `poll.campaign_stopped`.

## Delete (`.sondage delete`)

- Guarded by `launching`.
- `deleteWorkflowData(workflowId, extRef)` (also clears `current_reminder_ref` for
  matching users), then clears `users.current_poll_ref` for this campaign.
- Logs `poll.campaign_deleted`.

## Closed poll handling

`PollSyncService` also enforces closure automatically: when it detects a closed poll
for an active `POLL` trigger in `EN_COURS`, it cancels active deliveries
(`CANCELLED`), sets the trigger to `FERME`, and stops running runs (`STOPPED`). See
[06-audience-sync.md](./06-audience-sync.md).

## Run lifecycle

```mermaid
stateDiagram-v2
  [*] --> RUNNING : .sondage send / retry
  RUNNING --> COMPLETED : refreshCampaignRuns (no active delivery)
  RUNNING --> STOPPED : .sondage stop / poll closed
  RUNNING --> FAILED : transaction error while creating deliveries
  COMPLETED --> [*]
  STOPPED --> [*]
  FAILED --> [*]
```

`refreshCampaignRuns` recomputes `sentCount`, `failedCount`, `cancelledCount` from the
run's deliveries and marks `COMPLETED` with `finishedAt` when no delivery is active.
