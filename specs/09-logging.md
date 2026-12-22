# 09 — Logging

Source: `src/logging/pino-logger.service.ts`. Installed as the global Nest logger in
`main.ts`.

## `PinoLoggerService`

Implements Nest's `LoggerService` (plus a `fatal` helper). Underlying logger is `pino`.

Configuration:

- `level`: `process.env.LOG_LEVEL ?? 'info'` (overridable via constructor options for
  tests).
- `base`: `{ service: process.env.SERVICE_NAME ?? 'telegram-user-message' }`.
- `timestamp`: ISO time (`pino.stdTimeFunctions.isoTime`).
- `formatters.level`: returns the level **label** (e.g. `"info"`), not the number.
- `redact.paths`: `session`, `sessionString`, `apiHash`, `*.session`,
  `*.sessionString`, `*.apiHash` → censored to `[redacted]`.
- `LOG_PRETTY === 'true'`: if `pino-pretty` is resolvable, uses it as a transport
  (colorize, `translateTime: 'SYS:standard'`, ignore `pid,hostname,service`).
  Otherwise (or if the module is absent, e.g. production `--omit=dev`) logs stay JSON.

## Nest log signature handling

`log/error/warn/debug/verbose/fatal(message, ...optionalParams)` map to pino levels
`info/error/warn/debug/trace/…`. `write()`:

- Extracts `context` from the last param if it is a string; otherwise `'App'`.
- Detects an `Error` instance in params → serialized in `err` (pino serializes
  message + stack).
- Detects a multiline string param (Nest's stack signature) → stored in `trace`.
- If `message` is an object, its fields are merged into the payload; the log text
  (`msg`) becomes `record.msg ?? record.event`, falling back to `context`.
- Logging is wrapped in `try/catch` and never throws.

Example structured record:

```json
{
  "level": "info",
  "time": "2026-01-01T00:00:00.000Z",
  "service": "telegram-user-message",
  "context": "CommandService",
  "event": "command.completed",
  "command": "rappel",
  "userId": "123",
  "durationMs": 12,
  "msg": "command.completed"
}
```

## Log events

Services log structured objects (`{ event, ...fields }`, context). Main events:

| Event | Emitted by | Notable fields |
| --- | --- | --- |
| `app.started` / `app.start_failed` | `main.ts` | `port` / `err` |
| `telegram.connected` | `TelegramClientService` | — |
| `telegram.listener_started` / `telegram.listener_disabled` | `TelegramService` | `reason` |
| `telegram.profile_failed`, `telegram.self_unavailable`, `telegram.message_link_failed`, `telegram.audience_incomplete`, `telegram.audience_unavailable`, `telegram.delete_scheduled_failed` | `TelegramClientService` / audience | ids, counts, `err` |
| `poll.anonymous`, `poll.voters_unavailable`, `poll.voters_incomplete` | `TelegramClientService` | `messageId` |
| `command.completed` / `command.failed` / `command.unknown` / `command.unhandled` | `CommandService` | `command`, `userId`, `durationMs`, `err` |
| `command.ignored` | `TelegramService` | `reason` |
| `reminder.selected`, `reminder.send_requested`, `reminder.scheduled`, `reminder.forgotten`, `reminder.deleted`, `reminder.opt_out` | `ReminderService` | `userId`, `workflowId`, `extRef`, `recipients`, `runAt` |
| `option.status_changed`, `option.pending_notice_failed` | `ReminderService` | `previous`, `status`, ids, `err` |
| `workflow.trigger_deactivated` | `WorkflowService` | `extRef`, `count` |
| `poll.campaign_selected`, `poll.campaign_started`, `poll.campaign_retry`, `poll.campaign_stopped`, `poll.campaign_deleted` | `PollCampaignService` | `userId`, `workflowId`, `runId`, `recipients` |
| `poll.sync`, `poll.campaign_sync`, `poll.sync_skipped`, `poll.campaign_skipped`, `poll.audience_unavailable`, `poll.campaign_closed`, `poll.sync_failed` | `PollSyncService` / scheduler | `extRef`, counts, `reason`, `code` |
| `execution.done`, `execution.failed`, `execution.skipped`, `execution.cancelled`, `execution.unsupported_action`, `execution.incomplete_payload`, `execution.flood_wait`, `execution.task_failed`, `execution.scan_failed` | `ExecutionService` / scheduler | `taskId`, `deliveryId`, `attempt(s)`, `seconds`, `err` |
| `delivery.done`, `delivery.reconcile_failed`, `delivery.reconcile_check_failed` | `ExecutionService` | `deliveryId`, `sentAt` |

All log messages deliberately avoid logging secrets; sensitive fields are additionally
redacted by the Pino `redact` configuration.
