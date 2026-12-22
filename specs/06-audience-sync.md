# 06 — Audience Synchronization

This domain keeps subscriptions aligned with Telegram reality: who voted for a poll
option, who is a member of the chat, and who has responded.

Sources: `src/poll/poll-audience.service.ts`, `src/poll/poll-sync.service.ts`,
`src/poll/poll-sync.scheduler.ts`.

## `PollAudienceService` — single writer of audience state

All methods exclude the operator session id (`getSelfId()`). `syncVoters` and
`syncNonVoters` treat the operator as never-a-recipient (if the operator appears in
poll/audience data it is skipped).

### `ensureSubscriber(userId, workflowId, options?)`

Creates or reactivates a subscription without duplicates:

1. Upsert `users` row with optional `currentReminderRef`, `displayName`, `username`.
2. If no subscription for `(userId, workflowId)` → create with status `ACTIVE`
   (returns `{created: true}`). A unique-constraint race is handled by re-reading;
   returns `{created: false}` if the row appeared.
3. If existing status is `UNSUBSCRIBED` → set `ACTIVE` (returns `{reactivated: true}`).
4. Otherwise no-op.

### `syncVoters(workflowId, voters)` — for a single poll option

`voters` is `Map<userIdString, { displayName, username }>` from
`TelegramClientService.getPollVoters`.

- For each voter (operator skipped):
  - not subscribed → `ensureSubscriber` (count `added`);
  - subscribed and `UNSUBSCRIBED` → `ensureSubscriber` (count `reactivated`);
  - otherwise refresh cached profile (`displayName`/`username` when available).
- For each existing subscription not in `voters` (operator skipped) and whose status
  is `ACTIVE` → `unsubscribe(subscription)` (count `removed`).
- Returns `{ added, removed, reactivated }`. Idempotent.

`unsubscribe(subscription)`:
- `cancelActive(subscription.id, UNSUBSCRIBED)` (returns number cancelled);
- if nothing was cancelled and the latest delivery is `DONE`, update it to
  `DONE_UNSUBSCRIBED`;
- set subscription status `UNSUBSCRIBED` (single transaction).

### `syncNonVoters(workflowId, audience, voters, { markRemoved })` — for a whole poll

`audience` is the chat member map (`userId → PollAudienceMember`); `voters` is the
union of voters across all options.

For each member (operator skipped):

| Case | Action |
| --- | --- |
| Not subscribed & has voted | skip (voters are not campaign targets) |
| Not subscribed & has not voted | `ensureSubscriber` (`added`) |
| Subscribed & has voted (status ≠ `RESPONDED`) | `cancelActive(CANCELLED)` then set `RESPONDED` (`responded`) |
| Subscribed & has voted (already `RESPONDED`) | no-op |
| Was `RESPONDED` & no longer voted | `ensureSubscriber` then set `ACTIVE` (`reactivated`) |
| `UNSUBSCRIBED` & no longer voted | `ensureSubscriber` (may reactivate) |
| Otherwise | refresh cached profile |

Then, unless `markRemoved === false`:
- For each subscription not in `audience` (operator skipped), not already
  `UNSUBSCRIBED` → `cancelActive(UNSUBSCRIBED)` and set status `UNSUBSCRIBED`
  (`removed`).

Returns `{ added, removed, reactivated, responded }`.

`markRemoved: false` is used when the audience list is known to be incomplete, to
avoid unsubscribing members who simply were not returned.

### `activeRecipients(workflowId)`

Returns `{ subscriptionId, userId }[]` for status `ACTIVE`, operator excluded, ordered
by `userId` ascending.

### `cancelWorkflowActive(workflowId, deliveryStatus)`

Calls `cancelActive` for every subscription of the workflow and returns the total
cancelled.

### `cancelActive(subscriptionId, deliveryStatus)`

1. Finds deliveries of the subscription with status in `ACTIVE_DELIVERY_STATUSES`
   (`PENDING`, `SCHEDULED`, `SENDING`).
2. For any `SCHEDULED` delivery with `chatId` and `external_message_id` (legacy native
   scheduling), attempts `deleteScheduledMessage` (failures logged as
   `telegram.delete_scheduled_failed` and ignored).
3. Transaction: set those deliveries to `deliveryStatus`; set their tasks to
   `CANCELLED`.
4. Returns the number of deliveries.

### `markOptOut(userId, workflowId)`

- Requires an existing subscription (else returns `false`).
- `cancelActive(subscription.id, CANCELLED)`;
- set subscription status `OPT_OUT`;
- returns `true`.

### `deleteWorkflowData(workflowId, extRef)`

1. Collect subscription ids; cancel native scheduled messages for active `SCHEDULED`
   deliveries with `external_message_id` (failures logged).
2. Transaction:
   - clear `users.current_reminder_ref` where it equals `extRef`;
   - if subscriptions exist: delete `execution_tasks`, `deliveries`, `subscriptions`
     for those subscriptions;
   - delete the workflow (cascades trigger and steps).

## `PollSyncService` — periodic reconciliation

### `syncAll()`

Loads active triggers matching:

- `triggerType = POLL_OPTION`, **or**
- `triggerType = POLL` and `status = EN_COURS`.

Then dispatches each to `syncTrigger` or `syncPollTrigger`.

### `syncTrigger` (POLL_OPTION)

1. Read `chatId` and `pollMessageId` from the step `configPayload`.
2. Extract option bytes from `extRef` (after last `:`).
3. `getPollVoters(chatId, pollMessageId, option)`; if `null` (anonymous/poll error)
   log `poll.sync_skipped` and skip.
4. `audience.syncVoters(workflowId, voters)`.
5. If anything changed, log `poll.sync`.

### `syncPollTrigger` (POLL campaign)

1. Read `chatId`, `pollMessageId`, `options` from `configPayload`.
2. Fetch the poll message; if unavailable → log `poll.campaign_skipped` and return.
3. If `poll.closed` → `stopClosedCampaign` (see below) and return.
4. Determine option bytes: from current poll answers if any, else from
   `payload.options`.
5. `getChatAudience(chatId)`; on `TelegramAudienceError` log
   `poll.audience_unavailable` (with code) and return.
6. `getPollVotersAll(...)`; if `null` → log `poll.campaign_skipped` and return.
7. `audience.syncNonVoters(workflowId, audience.members, voters, { markRemoved: audience.complete })`.
8. `refreshCampaignRuns(trigger.id)`.
9. If anything changed, log `poll.campaign_sync`.

### `refreshCampaignRuns(triggerId)`

For each `RUNNING` run of the trigger:

- Load run deliveries and count:
  - `sentCount`: `DONE` or `DONE_UNSUBSCRIBED`;
  - `failedCount`: `FAILED`;
  - `cancelledCount`: any other non-active status;
  - active: `PENDING`/`SCHEDULED`/`SENDING`.
- Update run counters; if no active delivery remains, set `COMPLETED` and `finishedAt`.

### `stopClosedCampaign(trigger)`

- `audience.cancelWorkflowActive(workflowId, CANCELLED)`.
- Transaction: trigger `status = FERME`; `RUNNING` runs → `STOPPED` with `finishedAt`.
- Log `poll.campaign_closed`.

## `PollSyncScheduler`

- `onModuleInit`: `setInterval(tick, POLL_SYNC_INTERVAL_MS)` (default 60 s, min 10 s);
  `timer.unref()`.
- Re-entrancy guard: `if (this.running) return`.
- `tick()` calls `pollSync.syncAll()`; errors logged as `poll.sync_failed`.
- `onModuleDestroy` clears the timer.

## Synchronization flow

```mermaid
flowchart TD
  T[PollSyncScheduler tick] --> SA[PollSyncService.syncAll]
  SA --> Q{triggerType}
  Q -->|POLL_OPTION| ST[syncTrigger]
  ST --> GV[getPollVoters single option]
  GV --> SV[audience.syncVoters]
  SV --> DB[(DB)]

  Q -->|POLL + EN_COURS| SPT[syncPollTrigger]
  SPT --> PM[getPollMessage]
  PM -->|closed| CLO[stopClosedCampaign]
  PM -->|open| GA[getChatAudience]
  GA --> GVA[getPollVotersAll]
  GVA --> SN["syncNonVoters markRemoved=audience.complete"]
  SN --> RC[refreshCampaignRuns]
  SN --> DB
  RC --> DB
```

## Important behaviors and limits

- **Anonymous polls** (`!publicVoters`): voter lists are unavailable; sync is skipped
  and nothing is unsubscribed.
- **Incomplete audience**: `getChatAudience` returns `complete = false` when Telegram
  reports more members than returned; `syncNonVoters` is then called with
  `markRemoved: false` (no automatic unsubscription).
- **Operator exclusion** happens in the audience service and again in callers that
  display recipients.
- **Voter pagination**: `getPollVoters` / `getPollVotersAll` paginate
  `messages.GetPollVotes` up to 50 pages of 100; if a page chain is not completed,
  `collectPollVoters` returns `null` and the whole sync is skipped.
