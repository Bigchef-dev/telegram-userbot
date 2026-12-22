# Technical Specifications — `telegram-user-message`

This folder contains the technical specifications of the existing project. It
documents **what the system does today**, derived from the source code. In case of
discrepancy between this documentation and the code, the code is the source of
truth.

> **Secrets:** no credential, session string, API hash, phone number or database
> content is reproduced in these specifications. All examples use placeholders.

## Project summary

`telegram-user-message` is a **NestJS (TypeScript) Telegram userbot**. It connects to
Telegram using a pre-authorized **user session** (`teleproto`, MTProto) and reacts
to the *operator's own outgoing messages* that start with a `.` command character.

Its purpose is to drive **poll-based engagement workflows**:

- follow poll options that people voted for and send them reminders
  (`.rappel` commands);
- re-engage members of a supergroup/channel who did not vote in a poll
  (`.sondage` commands);
- let a voter opt out of a specific reminder (`.uncible`).

State is persisted in **SQLite** through **Prisma**. There is no external queue:
a lightweight in-process scheduler scans a task table.

## Technology stack

| Concern | Choice |
| --- | --- |
| Runtime | Node.js 22 (Alpine in Docker) |
| Framework | NestJS 10 (`@nestjs/common`, `@nestjs/core`, `@nestjs/config`, `@nestjs/platform-express`) |
| Language | TypeScript 5.7 (`strict` mode) |
| Telegram | `teleproto` (MTProto user client, `StringSession`) |
| Persistence | SQLite via Prisma 6 (`@prisma/client`) |
| Validation | `joi` (env config), `class-validator` / `class-transformer` (global pipe) |
| Logging | `pino` (optional `pino-pretty`) via a custom Nest `LoggerService` |
| Testing | Jest 29 + `ts-jest` |
| Lint | ESLint 8 + `@typescript-eslint` |

## Document map

| File | Scope |
| --- | --- |
| [01-architecture.md](./01-architecture.md) | Module graph, bootstrap, configuration, runtime lifecycle |
| [02-data-model.md](./02-data-model.md) | Prisma schema, entities, statuses and their state machines |
| [03-command-interface.md](./03-command-interface.md) | Command parsing, dispatch, handlers, full command reference |
| [04-reminders.md](./04-reminders.md) | `.rappel` / `.uncible` workflows (`POLL_OPTION` trigger) |
| [05-poll-campaigns.md](./05-poll-campaigns.md) | `.sondage` campaigns (`POLL` trigger, non-voter re-engagement) |
| [06-audience-sync.md](./06-audience-sync.md) | `PollAudienceService` and periodic `PollSyncService` reconciliation |
| [07-execution-engine.md](./07-execution-engine.md) | Deliveries, execution tasks, scheduler, retries, reconciliation |
| [08-telegram-integration.md](./08-telegram-integration.md) | Telegram client service, entity (formatting) handling, profile helpers |
| [09-logging.md](./09-logging.md) | Pino logger, structured log events |
| [10-deployment-and-operations.md](./10-deployment-and-operations.md) | Environment, Docker, CI, scripts, tests, operations notes |
| [11-legacy-scripts.md](./11-legacy-scripts.md) | Standalone scripts still present at the repository root |
| [12-remediation-plan.md](./12-remediation-plan.md) | Planned fixes for detected bad practices (not yet applied) |

## Main source layout

```text
src/
  main.ts                      application bootstrap
  app.module.ts                root module + env validation
  prisma/                      PrismaService / PrismaModule (global)
  telegram/                    TelegramClientService (MTProto), TelegramService (listener)
  command/                     parser, dispatcher, handlers, reply/entity helpers
  reminder/                    ReminderService (.rappel / .uncible backend)
  poll/                        PollCampaignService, PollAudienceService, sync scheduler
  queue/                       ExecutionService + ExecutionScheduler (in-process queue)
  delivery/                    delivery status/mode constants + delivery factory
  option/                      OptionStatus constants and aliases
  workflow/                    WorkflowService (trigger deactivation helper)
  logging/                     PinoLoggerService
prisma/schema.prisma           data model
test/                          Jest specs
```

## Glossary

| Term | Meaning |
| --- | --- |
| **Trigger** | Entry point that launches a workflow. Types: `POLL_OPTION` (one poll option) or `POLL` (a whole poll). |
| **Workflow** | Container for a scenario (a reminder or a poll campaign). Holds one or more steps. |
| **WorkflowStep** | An action within a workflow. Only `SEND_MESSAGE` is executed today. Its `configPayload` stores the message and Telegram coordinates. |
| **Subscription** | Link between a user and a workflow, with a status (`ACTIVE`, `OPT_OUT`, `RESPONDED`, `UNSUBSCRIBED`). |
| **Delivery** | Business record of one message sent to one user for one trigger (status, attempts, timestamps). |
| **ExecutionTask** | Technical queue row that the scheduler runs; it points to a `Delivery`. |
| **Poll option pointer** | The tuple `pollId:base64(option)` stored as `Trigger.extRef` for reminders. |
| **Operator session** | The Telegram account used by the userbot. It is always excluded from recipients and displays. |

## Conventions used in this documentation

- Status names are written in `SCREAMING_SNAKE_CASE` exactly as stored in the DB.
- Commands are written `.command` (they are typed by the operator in Telegram).
- "Self id" refers to the id of the operator session account (from Telegram `getMe`).
- Diagrams use [Mermaid](https://mermaid.js.org/).
