# 10 — Deployment & Operations

## npm scripts (`package.json`)

| Script | Command | Purpose |
| --- | --- | --- |
| `build` | `nest build` | Compile TypeScript to `dist/` |
| `start` | `node dist/main.js` | Run compiled app |
| `start:dev` | `nest start --watch` | Watch-mode dev |
| `start:debug` | `nest start --debug --watch` | Watch-mode + inspector |
| `token` | `ts-node token.ts` | Generate a Telegram `SESSION_STRING` interactively |
| `lint` | `eslint "src/**/*.ts"` | Lint sources |
| `typecheck` | `tsc --noEmit` | Type-check (src + test per `tsconfig.json`) |
| `test` | `jest --runInBand` | Run Jest suite serially |
| `prisma:generate` | `prisma generate` | Generate Prisma client |

Dependencies (runtime): `@nestjs/common`, `@nestjs/config`, `@nestjs/core`,
`@nestjs/platform-express`, `@prisma/client`, `class-transformer`, `class-validator`,
`dotenv`, `joi`, `pino`, `reflect-metadata`, `rxjs`, `teleproto`.
Dev: Nest CLI/schematics/testing, Jest + `ts-jest`, ESLint + TypeScript ESLint,
`pino-pretty`, Prisma CLI, `ts-node`, TypeScript.

## Environment

Example (from `.env.example`, placeholders only):

```dotenv
API_ID=<telegram api id>
API_HASH=<telegram api hash>
SESSION_STRING=<teleproto string session>
DATABASE_URL=file:../data/telegram.db
PORT=3000
EXECUTION_POLL_INTERVAL_MS=10000
POLL_SYNC_INTERVAL_MS=60000
CAMPAIGN_SEND_DELAY_MS=2000
LOG_LEVEL=info
LOG_PRETTY=false
TELEGRAM_AUTOCONNECT=true
```

- `SESSION_STRING` is produced once with `npm run token` (interactive phone/code/2FA
  login). It must be stored as a secret and never committed.
- `.env` is git-ignored; `.env.example` documents required keys.
- With `DATABASE_URL=file:../data/telegram.db` and the app run from the repo root,
  the SQLite file lives in `data/telegram.db` (`data/*.db` is git-ignored; only
  `data/.gitkeep` is tracked).

Validation rules and defaults are listed in
[01-architecture.md](./01-architecture.md#configuration).

## Prisma schema application

The repository has **no** `prisma/migrations` directory. To create/update the SQLite
schema:

```bash
npx prisma generate       # regenerate the client
npx prisma db push        # apply schema.prisma to the database
```

Run these after any change to `prisma/schema.prisma` or in a fresh environment before
starting the app.

## Docker

### Dockerfile (multi-stage, `node:22-alpine`)

- **build stage**: copies `package.json` + `package-lock.json`, `npm ci`, copies the
  rest, runs `npx prisma generate && npm run build`.
- **production stage**:
  - `NODE_ENV=production`;
  - creates non-root user `app` (group `app`) and `/app/data` owned by it;
  - installs production dependencies (`npm ci --omit=dev`);
  - copies `dist`, `package*.json`, and `node_modules/.prisma` (generated client);
  - runs as `USER app`;
  - `CMD ["node", "dist/main.js"]`.

Because `pino-pretty` is a dev dependency it is absent in production; the logger
gracefully keeps JSON output.

### docker-compose.yml

- Service `app`: `build: .`, `env_file: .env`, mounts named volume `sqlite_data` at
  `/app/data`.
- Volume `sqlite_data` persists the SQLite database across container recreations.

Note: with the default `DATABASE_URL=file:../data/telegram.db` relative to `/app`,
the database resolves to `/app/data/telegram.db`, matching the mounted volume.

## CI (`.github/workflows/ci.yml`)

Triggered on every `push` and `pull_request`. Job `quality` on `ubuntu-latest`,
Node 22 with npm cache:

1. `npm ci`
2. `npx prisma generate`
3. `npm run lint`
4. `npm run typecheck`
5. `npm test`
6. `docker build -t telegram-userbot .`

## Tests

Jest config: roots `test` and `src`, `ts-jest` transform, `node` environment. Run with
`--runInBand`.

| Spec file | Focus |
| --- | --- |
| `command.parser.spec.ts` | Parser rules, `.rappel`/`.sondage` parsing, multi-line/raw args, `.option` rejected, `CommandService` dispatch & entity extraction |
| `command.reply.spec.ts` | `TextBuilder` offsets/append, `truncateReply`, `toCommandReply` |
| `entity.util.spec.ts` | Entity serialize/deserialize/slice |
| `reminder.service.spec.ts` | Reminder selection, send/plan, status, forget/delete, set status, opt-out |
| `poll.campaign.service.spec.ts` | Campaign selection, send/retry/status/users/export/stop/delete guards |
| `poll.audience.service.spec.ts` | `ensureSubscriber`, `syncVoters`, `syncNonVoters`, `cancelActive`, `markOptOut`, `deleteWorkflowData` |
| `poll.sync.service.spec.ts` | Trigger sync, campaign sync, closed poll, run refresh |
| `execution.service.spec.ts` | Claim, send success, retries/backoff, FloodWait, reconciliation, cancellation |
| `delivery.integration.spec.ts` | Delivery/task creation and lifecycle integration |
| `pino-logger.service.spec.ts` | Structured logs, error serialization, redaction |
| `di.smoke.spec.ts` | DI graph resolves command/telegram/poll providers |

## IDE debugging

`.vscode/launch.json` provides two Node debug configurations:

- **Debug NestJS** — `nest start --debug --watch` with `.env`.
- **Debug compiled app** — runs `dist/main.js` with `.env` and source maps.

## Operations notes

- **Single writer / single process assumptions:** the in-process schedulers assume one
  active instance per database for efficient scanning; the atomic task claim still
  prevents double-sending across instances.
- **Restart resilience:** pending deliveries/tasks are stored in SQLite and resumed by
  the schedulers after a restart. Scheduled tasks keep their `runAt`. Tasks left
  `PROCESSING` become reclaimable after 5 minutes (`STALE_PROCESSING_MS`).
- **Rate limiting:** `CAMPAIGN_SEND_DELAY_MS` spaces out consecutive task executions in
  one scan; Telegram `FloodWaitError` is honored by rescheduling the task for the
  requested wait time without consuming an attempt.
- **Permissions:** audience listing requires the operator account to be a member and,
  for full lists, an administrator of the channel/supergroup. Public-voter polls only.
- **Export files:** `.sondage export` writes CSV files under `data/exports/` (git-ignored).
  They contain recipient identifiers and must be handled as personal data.
- **Graceful shutdown:** `enableShutdownHooks()` disconnects Telegram and Prisma and
  clears scheduler intervals.
- **Security:** session strings, API hashes and phone numbers are secrets; keep `.env`
  out of version control and never paste session contents into logs or tickets. (These
  specs intentionally omit all such values.)
