# 01 — Architecture

## Overview

The application is a single-process NestJS application. It has no HTTP controllers;
the Nest HTTP server is only started because `NestFactory.create` + `app.listen(port)`
is used in bootstrap. All interactions are driven by Telegram events and two
in-process periodic schedulers.

At runtime the process performs four roles:

1. **Telegram listener** — receives the operator's outgoing messages, parses `.`
   commands and replies in the same chat.
2. **Command backend** — runs reminder and poll-campaign logic against the database
   and Telegram API.
3. **Background sync** — periodically reconciles poll voters/members with
   subscriptions (`PollSyncService`).
4. **Execution worker** — periodically runs due `ExecutionTask` rows, sending DMs and
   enforcing retry/backoff (`ExecutionService`).

## Module graph

```mermaid
flowchart TD
  App[AppModule]
  Config["ConfigModule.forRoot<br/>Joi validation"]
  Prisma["PrismaModule<br/>global"]
  TelegramModule[TelegramModule]
  TelegramClientModule[TelegramClientModule]
  CommandModule[CommandModule]
  ReminderModule[ReminderModule]
  PollModule[PollModule]
  QueueModule[QueueModule]
  WorkflowModule[WorkflowModule]

  App --> Config
  App --> Prisma
  App --> TelegramModule
  App --> WorkflowModule
  App --> CommandModule
  App --> QueueModule
  App --> PollModule

  TelegramModule --> CommandModule
  TelegramModule --> TelegramClientModule
  CommandModule --> ReminderModule
  CommandModule --> PollModule
  ReminderModule --> Prisma
  ReminderModule --> TelegramClientModule
  ReminderModule --> PollModule
  ReminderModule --> QueueModule
  PollModule --> Prisma
  PollModule --> TelegramClientModule
  QueueModule --> Prisma
  QueueModule --> TelegramClientModule
```

Dependency notes:

- `PrismaModule` is `@Global()`, so `PrismaService` is injectable everywhere.
- `TelegramClientModule` exposes `TelegramClientService` (the MTProto client wrapper).
- `PollModule` hosts `PollAudienceService` (single writer of subscription state),
  `PollCampaignService` (`.sondage` backend), `PollSyncService` +
  `PollSyncScheduler` (periodic sync).
- `ReminderModule` hosts `ReminderService` (`.rappel` / `.uncible` backend).
- `QueueModule` hosts `ExecutionService` + `ExecutionScheduler`.
- `WorkflowModule` exposes `WorkflowService.deactivateTrigger` (helper; not on the
  main reminder/campaign paths).

## Bootstrap sequence

`src/main.ts`:

1. Loads `.env` (`import 'dotenv/config'`).
2. Creates a `PinoLoggerService` and a Nest app with `bufferLogs: true`.
3. Installs the logger with `app.useLogger(logger)` and flushes buffered logs.
4. Applies a global `ValidationPipe({ whitelist: true, transform: true })`.
5. Enables shutdown hooks (`app.enableShutdownHooks()`), so `onModuleDestroy` runs on
   SIGTERM/SIGINT (disconnects Telegram, clears timers, disconnects Prisma).
6. Starts listening on `PORT` (default `3000`) and logs `app.started`.
7. On bootstrap failure, logs `app.start_failed` and sets `process.exitCode = 1`.

Providers using lifecycle hooks:

| Provider | `onModuleInit` | `onModuleDestroy` |
| --- | --- | --- |
| `PrismaService` | `$connect()` | `$disconnect()` |
| `TelegramClientService` | Connect MTProto client (unless `TELEGRAM_AUTOCONNECT=false`) | Disconnect |
| `TelegramService` | Register `NewMessage` handler if connected | — |
| `ExecutionScheduler` | Start interval scan | Clear interval |
| `PollSyncScheduler` | Start interval scan | Clear interval |

Because `TelegramModule` is imported by `AppModule` before `QueueModule` and
`PollModule`, the Telegram connection attempt happens early. All schedulers use
`timer.unref()` so they do not by themselves keep the event loop alive.

### Startup flow

```mermaid
sequenceDiagram
  participant Main as main.ts
  participant Nest as NestFactory
  participant Cfg as ConfigModule (Joi)
  participant TG as TelegramClientService
  participant Listener as TelegramService
  participant Exec as ExecutionScheduler
  participant Sync as PollSyncScheduler

  Main->>Nest: create(AppModule, bufferLogs)
  Nest->>Cfg: validate process.env
  Nest->>TG: onModuleInit
  alt TELEGRAM_AUTOCONNECT != false
    TG->>TG: connect(StringSession), log telegram.connected
  end
  Nest->>Listener: onModuleInit
  Listener->>TG: addEventHandler(NewMessage outgoing:true)
  Nest->>Exec: onModuleInit (interval)
  Nest->>Sync: onModuleInit (interval)
  Main->>Nest: listen(PORT)
```

If the Telegram client is not connected at startup, the listener logs
`telegram.listener_disabled` and the userbot does not react to commands (command
handling requires a live client anyway). Schedulers still start; their Telegram calls
will fail and be logged.

## Configuration

Configuration is read from environment variables and validated by a Joi schema in
`AppModule` (`ConfigModule.forRoot({ isGlobal: true, validationSchema })`).
Invalid values prevent startup.

| Variable | Type / constraint | Default | Used by |
| --- | --- | --- | --- |
| `API_ID` | positive integer, required | — | Telegram client |
| `API_HASH` | string, min length 10, required | — | Telegram client |
| `SESSION_STRING` | string, may be empty, required | — | Telegram client (`StringSession`) |
| `DATABASE_URL` | string matching `^file:.+`, required | — | Prisma (SQLite) |
| `PORT` | valid port | `3000` | HTTP listen |
| `EXECUTION_POLL_INTERVAL_MS` | integer ≥ 1000 | `10000` | `ExecutionScheduler` scan interval |
| `POLL_SYNC_INTERVAL_MS` | integer ≥ 10000 | `60000` | `PollSyncScheduler` scan interval |
| `CAMPAIGN_SEND_DELAY_MS` | integer ≥ 0 | `2000` | Delay between consecutive task executions in one scan |
| `LOG_LEVEL` | one of `fatal,error,warn,info,debug,trace` | `info` | Pino logger |
| `LOG_PRETTY` | `'true'` or `'false'` | `false` | Pino logger (pretty transport) |
| `TELEGRAM_AUTOCONNECT` | `'true'` or `'false'` | `true` | Telegram client auto-connect |
| `SERVICE_NAME` | string (not Joi-validated) | `telegram-user-message` | Pino `base.service` |
| `NODE_ENV` | standard (not Joi-validated) | — | Set to `production` in Docker image |

See [10-deployment-and-operations.md](./10-deployment-and-operations.md) for example
values and container setup.

## Runtime data flow (high level)

```mermaid
flowchart LR
  Op["Operator types '.command' in Telegram"] --> TG[TelegramService listener]
  TG --> Parser[CommandParser]
  Parser --> Dispatch[CommandService.dispatch]
  Dispatch --> H1[ReminderCommandHandler / PollCommandHandler / Uncible / Group / Help]
  H1 --> Svc[ReminderService / PollCampaignService]
  Svc --> DB[(SQLite via Prisma)]
  Svc --> Q[ExecutionService / tasks]
  Q --> TGClient[TelegramClientService]
  Scheduler[PollSyncScheduler] --> Sync[PollSyncService]
  Sync --> TGClient
  Sync --> Audience[PollAudienceService]
  Audience --> DB
  ExecScheduler[ExecutionScheduler] --> Q
  TGClient --> Extern((Telegram MTProto))
```

## Cross-cutting concerns

- **Single writer rule:** subscription/delivery mutations related to audience are
  centralized in `PollAudienceService`. `ReminderService` and `PollSyncService` do not
  write `subscriptions` directly; campaign/reminder services call audience methods.
- **Operator exclusion:** everywhere a recipient list or display is built, the
  operator's Telegram id (`getSelfId()`) is filtered out.
- **Idempotency / concurrency:** atomic conditional `updateMany` claims are used for
  task claiming and delivery state transitions; `launching` in-memory sets guard
  concurrent campaign launches; `running` flags guard scheduler re-entrancy.
- **Error suppression:** command handlers convert expected domain errors
  (`NotFoundException`, `TelegramAudienceError`) into user-facing messages; unexpected
  errors are caught by `CommandService` and reported generically.
