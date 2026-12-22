# 07 — Execution Engine

The in-process queue that turns `Delivery` + `ExecutionTask` rows into Telegram
messages, with concurrency safety, retries, backoff and FloodWait handling.

Sources: `src/queue/execution.scheduler.ts`, `src/queue/execution.service.ts`,
`src/delivery/delivery.constants.ts`, `src/delivery/delivery-operations.ts`.

## Timing constants (`delivery.constants.ts`)

| Constant | Value | Purpose |
| --- | --- | --- |
| `MAX_SEND_ATTEMPTS` | `3` | Attempts before a delivery becomes `FAILED` |
| `retryDelayMs(attempt)` | `min(15s × 2^(attempt-1), 15 min)` | Backoff: 15 s after attempt 1, 30 s after attempt 2, … |
| `RECONCILE_GRACE_MS` | `60_000` | Grace before reconciling legacy native scheduled messages |
| `SCHEDULED_TIMEOUT_MS` | `24 h` | A native scheduled message still pending after this → `FAILED` |
| `STALE_PROCESSING_MS` | `5 min` | A `PROCESSING` task older than this can be re-claimed |
| `CAMPAIGN_SEND_DELAY_MS` (config) | `2000` (default) | Pause between tasks executed in the same scan |

## Delivery factory (`buildDeliveryOperations`)

Given `{ recipients, triggerId, stepId, runAt, mode, deliveryStatus, runId? }`, builds
(without executing) one `Delivery` and one `ExecutionTask` per recipient:

- Delivery: `id` (uuid), `userId`, `triggerId`, `subscriptionId`, `stepId`, `mode`,
  `status`, `chatId = userId.toString()`, `scheduledFor = runAt`, optional `runId`.
- Task: `id` (uuid), `subscriptionId`, `stepId`, `deliveryId`, `runAt`.

Returns `{ taskIds, operations }` so callers can wrap all writes in a transaction.

## Scheduler (`ExecutionScheduler`)

- Interval: `EXECUTION_POLL_INTERVAL_MS` (default 10 s, min 1 s), `timer.unref()`.
- Non-overlapping (`running` flag).
- `tick()`:
  1. `findDueTaskIds()` (up to 50).
  2. Sequentially `execute(taskId)`; between consecutive tasks, wait
     `CAMPAIGN_SEND_DELAY_MS` (if > 0).
  3. `reconcileScheduledDeliveries()`.
  4. Errors per task logged as `execution.task_failed`; scan-level errors as
     `execution.scan_failed`.

## `ExecutionService`

### `findDueTaskIds()`

Selects up to 50 task ids where:

- `status = PENDING` and `runAt <= now`, **or**
- `status = PROCESSING` and `updatedAt < now - STALE_PROCESSING_MS`.

Ordered by `runAt` ascending.

### `execute(taskId)` — one task

1. **Atomic claim**: `updateMany` where `id = taskId` and (`PENDING` or stale
   `PROCESSING`), setting `status = PROCESSING`, `attempts += 1`. If `count = 0` →
   log `execution.skipped` (`already_claimed`) and return.
2. Load task with `step`, `subscription`, `delivery`.
   - Task missing → log `execution.skipped` (`task_deleted`) and return.
   - Delivery missing → log `execution.cancelled` (`no_delivery`), set task
     `CANCELLED`, return.
3. **Eligibility check**: if `subscription.status !== ACTIVE` or delivery status is
   `CANCELLED` / `UNSUBSCRIBED` → `cancel(task, delivery, status)` using `UNSUBSCRIBED`
   when the delivery was `UNSUBSCRIBED`, else `CANCELLED`; return.
4. **Delivery transition**: conditional `updateMany` on delivery
   `id = delivery.id` and status in `PENDING|SCHEDULED` → `SENDING`, `attempts = task.attempts`.
   If `count = 0` (e.g. cancelled in between) → task `CANCELLED`, return.
5. **Send**: `run(step.actionType, step.configPayload, delivery)`.
6. **Success**: transaction → task `COMPLETED`, delivery `DONE`, `sentAt = now`,
   `attempts`, `lastError = null`. Log `execution.done`.
7. **Failure**: `fail(task, delivery, attempts, error)`.

### `run(actionType, payload, delivery)`

- Only `SEND_MESSAGE` is executed; other actions log `execution.unsupported_action`
  and return (delivery would still be marked `DONE`).
- Requires `payload.send`, `payload.text`, and a `chatId` (`delivery.chatId ?? payload.chatId`);
  incomplete payload logs `execution.incomplete_payload` and returns.
- `replyTo`: if `payload.chatId` is set and equals the target `chatId` (i.e. group
  message, not a DM), `replyTo = payload.pollMessageId`; otherwise `undefined` (DM).
- `buildMessage(payload)`:
  - starts from `payload.text` and deserialized `entities`;
  - if `payload.messageLink` is set and not already present in the text, appends
    `\n\n` (if text non-empty) + `Répondre au sondage` as a `MessageEntityTextUrl`
    pointing to the link at the correct offset.
- Calls `telegram.sendMessage(chatId, text, { replyTo, entities })`.

### `fail(taskId, delivery, attempts, error)` — error classification

- **`FloodWaitError`**: not counted as a failure.
  - `waitMs = max(1, error.seconds) * 1000`;
  - transaction: task → `PENDING`, `runAt = now + waitMs`, `attempts -= 1`; delivery →
    `SCHEDULED` (if mode `SCHEDULED`) or `PENDING`, `attempts - 1`,
    `lastError = "Flood wait Telegram : <s> s"`.
  - Log `execution.flood_wait`.
- **Other error**:
  - Log `execution.failed` (attempt, maxAttempts, willRetry).
  - If `attempts < MAX_SEND_ATTEMPTS`: transaction → task `PENDING` with
    `runAt = now + retryDelayMs(attempts)`; delivery `PENDING`, `attempts`,
    `lastError = message`.
  - Else: transaction → task `FAILED`, delivery `FAILED`, `attempts`, `lastError`.

### `reconcileScheduledDeliveries()` — legacy native scheduling

For deliveries with `mode = SCHEDULED`, `status = SCHEDULED`,
`externalMessageId != null`, and `scheduledFor <= now - 60 s` (up to 50):

- If `chatId` and a valid numeric message id: check
  `getScheduledMessage(chatId, id)`.
- If still scheduled: if `now - scheduledFor >= 24 h` → mark delivery `FAILED`
  (`Message toujours programmé après le délai imparti.`); else leave as is.
- If not scheduled (or check failed, heuristic fallback): mark delivery `DONE` with
  `sentAt = scheduledFor`; log `delivery.done`.

Errors per delivery logged as `delivery.reconcile_failed`.

## Task lifecycle

```mermaid
stateDiagram-v2
  [*] --> PENDING : created by buildDeliveryOperations
  PENDING --> PROCESSING : atomic claim in execute()
  PROCESSING --> PROCESSING : claim on another tick (stale after 5 min)
  PROCESSING --> COMPLETED : send succeeded
  PROCESSING --> PENDING : failure (attempt < 3) with backoff / FloodWait
  PROCESSING --> FAILED : attempt == 3
  PENDING --> CANCELLED : delivery not active / subscription not ACTIVE
  PROCESSING --> CANCELLED : delivery cancelled during send
  COMPLETED --> [*]
  FAILED --> [*]
  CANCELLED --> [*]
```

## Execution sequence

```mermaid
sequenceDiagram
  participant S as ExecutionScheduler
  participant E as ExecutionService
  participant DB as Prisma/SQLite
  participant TG as TelegramClientService

  S->>E: findDueTaskIds()
  E->>DB: select due PENDING / stale PROCESSING (limit 50)
  loop each task (with sendDelayMs pause)
    S->>E: execute(taskId)
    E->>DB: updateMany claim -> PROCESSING, attempts++
    alt already claimed / deleted
      E-->>S: skip
    else eligible
      E->>DB: delivery PENDING/SCHEDULED -> SENDING
      E->>TG: sendMessage(chatId, text, {replyTo, entities})
      alt success
        E->>DB: tx task=COMPLETED, delivery=DONE
      else FloodWaitError
        E->>DB: tx task=PENDING(runAt+wait), delivery restored, attempts-1
      else error
        E->>DB: retry with backoff OR FAILED after 3 attempts
      end
    end
  end
  S->>E: reconcileScheduledDeliveries()
```

## Concurrency guarantees

- **Single-claim:** the claim `updateMany` is atomic in SQLite; two scheduler runs or
  two app instances cannot both process the same task.
- **Cancellation races:** delivery transition to `SENDING` is conditional on
  `PENDING|SCHEDULED`; a cancellation that happened just before the send is detected
  and prevents the message.
- **Re-entrancy:** the scheduler does not overlap ticks (`running` flag).
- **FloodWait:** reschedules without consuming an attempt so large campaigns do not stop
  after 3 messages.
- **Stale tasks:** a task stuck in `PROCESSING` (e.g. crash) becomes reclaimable after
  5 minutes.
