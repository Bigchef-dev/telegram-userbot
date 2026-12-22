# 12 — Remediation Plan

**Status:** Planned — **no code or repository change has been applied yet**
(poll answer `apply = false`).
**Scope:** all detected bad practices (BP-1 … BP-14) with the resolution option
selected in the poll.

## Decision summary

| ID | Finding | Selected resolution |
| --- | --- | --- |
| BP-1 | `token.md` tracked in git with a real Telegram session + phone number | **Rotate + purge git history** (`git filter-repo`) |
| BP-2 | Legacy root scripts (hard-coded chat ids/templates, `SESSION_TOKEN`) | **Move to `legacy/` + harmonize env** |
| BP-3 | CSV export formula injection + PII retention | Neutralize formulas + document/purge PII |
| BP-4 | `ExecutionService` marks `DONE` even when nothing was sent | **Mark `FAILED` + explicit `lastError`** |
| BP-5 | Status/type string literals scattered in code | Use shared constants |
| BP-6 | No Prisma migrations (only `db push`) | **Baseline migration + `prisma migrate deploy`** |
| BP-7 | God services + duplicated reminder/campaign logic | **Extract a shared base service** |
| BP-8 | Dead code: `WorkflowService`, `execution_tasks.external_id` | Remove unused code/column |
| BP-9 | Direct `process.env` access, `SESSION_STRING` always required | Route through validated `ConfigService`; conditional `SESSION_STRING` |
| BP-10 | Two lockfiles (npm + pnpm), CI uses npm | **pnpm only** |
| BP-11 | Sequential sync loops, JS counting, missing pagination | Use `count`/`aggregate`, add pagination |
| BP-12 | HTTP server started with no routes | **Nest standalone application context** |
| BP-13 | Test/CI gaps (Telegram client, config, lint scope, audits) | Add tests, extend lint, add audit job |
| BP-14 | Scattered/stale root docs, no `README.md` | Add root `README.md`, consolidate docs |

## Ordering and dependencies

```mermaid
flowchart LR
  A[Phase 0<br/>BP-1 secrets] --> B[Phase 1<br/>BP-4, BP-5 correctness]
  B --> C[Phase 2<br/>BP-6 migrations + BP-10 pnpm]
  C --> D[Phase 3<br/>BP-7 refactor + BP-8 dead code]
  D --> E[Phase 4<br/>BP-9 config + BP-12 standalone]
  E --> F[Phase 5<br/>BP-3, BP-11, BP-13, BP-14 quality]
  G[BP-2 legacy move] -.independent.-> C
  G -.independent.-> F
```

- **BP-8** removes a column (`execution_tasks.external_id`) and must land together
  with (or immediately after) the **BP-6** baseline migration.
- **BP-10** (pnpm) changes CI/Docker before subsequent PRs run; do it early but after
  BP-1 to avoid churn during the history rewrite.
- **BP-1** history rewrite is destructive and requires coordination (force-push, other
  clones). Rotate the session **first** so the leaked credential is already invalid.

---

## Phase 0 — Secrets (BP-1)

**Why first:** the leaked session grants full access to the operator Telegram account.

- [ ] Revoke the leaked session (Telegram → Devices / terminate sessions) and
      generate a new `SESSION_STRING` via `npm run token`; store only in `.env`
      (never committed).
- [ ] Delete `token.md` from the working tree and add `token.md` to `.gitignore`.
- [ ] Purge it from history with `git filter-repo` (or BFG):
      - `git filter-repo --path token.md --invert-paths`
      - coordinate force-push and ask other clones to re-clone.
- [ ] Verify it is gone: `git log --all -- token.md` is empty and no blob contains
      the session prefix.
- [ ] Optional: add a pre-commit secret scan (e.g. gitleaks) to prevent recurrence.

**Acceptance:** `token.md` absent from working tree and all history; new session not
present in any tracked file.

---

## Phase 1 — Correctness (BP-4, BP-5)

### BP-4 — Do not mark `DONE` when nothing was sent

Selected: **mark `FAILED` with explicit `lastError`**.

- [ ] Make `ExecutionService.run()` report a failure instead of silently returning
      for:
      - `actionType !== 'SEND_MESSAGE'`;
      - incomplete payload (`!send`, `!text`, no `chatId`).
      - Suggested: throw a typed error (e.g. `ExecutionError('unsupported_action' |
        'incomplete_payload')`) or return a result discriminated union.
- [ ] In `execute()`, let that error flow into `fail()` so the task becomes `FAILED`
      after attempts (or mark `FAILED` immediately if it is non-retryable; document
      the choice). Non-retryable configuration errors should probably not consume 3
      attempts — decide and test.
- [ ] Keep `FloodWaitError` behavior unchanged.
- [ ] Add focused tests in `execution.service.spec.ts`:
      - unsupported action → delivery `FAILED`, `lastError` set, no Telegram send;
      - incomplete payload → same;
      - ensure successful sends still transition to `DONE`.

**Acceptance:** no delivery can reach `DONE` without a successful `sendMessage` call.

### BP-5 — Centralize status/type constants

- [ ] Add task-status constants (e.g. `EXECUTION_TASK_STATUS` /
      `TASK_STATUS`) next to `delivery.constants.ts` and replace literals in
      `execution.service.ts` and `poll-audience.service.ts`.
- [ ] Add trigger-type and action-type constants (`TRIGGER_TYPE.POLL_OPTION`,
      `TRIGGER_TYPE.POLL`, `ACTION_TYPE.SEND_MESSAGE`) and replace literals in
      `reminder.service.ts`, `poll-campaign.service.ts`, `poll-sync.service.ts`,
      `workflow.service.ts`.
- [ ] Replace subscription literal checks (`'ACTIVE'`) with `SUBSCRIPTION_STATUS`.
- [ ] No behavior change; covered by existing tests.

**Acceptance:** no raw status/type string literals remain in the affected services
(grep check).

---

## Phase 2 — Reproducible build/DB (BP-6, BP-10)

### BP-6 — Baseline Prisma migration

Selected: **baseline migration + `prisma migrate deploy`**.

- [ ] Create `prisma/migrations/0001_init/migration.sql` from the current schema
      (`prisma migrate diff --from-empty --to-schema-datamodel prisma/schema.prisma --script`),
      plus `prisma/migrations/migration_lock.toml` (provider `sqlite`).
- [ ] Mark the existing database as already migrated in deployed environments
      (`prisma migrate resolve --applied 0001_init`) or rebuild the DB from scratch.
- [ ] Update operations docs: replace the `db push` guidance with `prisma migrate deploy`
      for deployments; keep `prisma migrate dev` for local schema changes.
- [ ] Consider running `prisma migrate deploy` in the container entrypoint or a release
      step (document the chosen approach; avoid running it concurrently across replicas).
- [ ] Include the BP-8 column drop in a follow-up migration if done after baseline.

**Acceptance:** a fresh DB can be created from migrations only; an existing DB can be
baselined without data loss.

### BP-10 — Switch to pnpm only

Selected: **pnpm only**.

- [ ] Remove `package-lock.json`; keep `pnpm-lock.yaml`.
- [ ] Fix `pnpm-workspace.yaml`: its `allowBuilds` values are placeholders
      (`set this to true or false`). Set proper booleans for the packages allowed to
      run build scripts (or remove the block if not needed) and fix file permissions.
- [ ] Add `"packageManager": "pnpm@<version>"` to `package.json`.
- [ ] Update `.github/workflows/ci.yml`: `pnpm/action-setup`, `actions/setup-node`
      with `cache: pnpm`, then `pnpm install --frozen-lockfile`, `pnpm prisma generate`,
      `pnpm lint`, `pnpm typecheck`, `pnpm test` (or keep `npm run` — scripts still work).
- [ ] Update `Dockerfile`: enable pnpm (corepack), `pnpm install --frozen-lockfile`,
      `pnpm prisma generate && pnpm build`, production
      `pnpm install --frozen-lockfile --prod`.
- [ ] Verify local install, build, tests, and Docker build.

**Acceptance:** single lockfile; CI and Docker use pnpm with frozen lockfile.

---

## Phase 3 — Maintainability (BP-7, BP-8)

### BP-7 — Extract shared base service

Selected: **extract a shared base service**.

- [ ] Create a shared abstraction for the common reminder/campaign mechanics
      (workflow/trigger lookup, `payloadOf`, `currentRef`, `setCurrentRef`,
      `configureMessage`, `upsertWorkflow` skeleton, preview/date formatting).
      Candidate: an abstract `PollWorkflowService` or composition helper module.
- [ ] Keep feature-specific behavior in `ReminderService` (`POLL_OPTION`) and
      `PollCampaignService` (`POLL`).
- [ ] No behavior change; existing specs must stay green.
- [ ] Follow-up (separate change): split the remaining large services by use case
      (selection, messaging, status reporting).

**Acceptance:** duplicated helpers exist once; both services stay behaviorally
identical (tests unchanged except mocks if constructor changes).

### BP-8 — Remove dead code

- [ ] Remove `WorkflowService` and `WorkflowModule` if no caller is planned (it is
      currently unused). Remove import from `AppModule`.
- [ ] Drop `ExecutionTask.externalId` from `prisma/schema.prisma` via migration
      (coordinate with BP-6). Confirm no code/test references it.
- [ ] Remove any other unused exports revealed by typecheck/lint.

**Acceptance:** `pnpm typecheck` and `pnpm test` pass; no unused-provider warnings.

---

## Phase 4 — Configuration & runtime (BP-9, BP-12)

### BP-9 — Consistent configuration

- [ ] Read `PORT` and the logger options from the validated `ConfigService` after
      Nest creation (or validate env once in a small bootstrap helper) instead of
      direct `process.env` access in `main.ts` / `PinoLoggerService`.
- [ ] Make `SESSION_STRING` conditionally required only when
      `TELEGRAM_AUTOCONNECT !== 'false'` (Joi conditional), or make it optional with a
      clear runtime error when autoconnect is enabled without a session.
- [ ] Add a config-validation test (valid env, missing `API_ID`, bad `DATABASE_URL`,
      autoconnect off without session).
- [ ] Update `01-architecture.md` config table if validation changes.

**Acceptance:** all environment access goes through validated config; conditional
session rule tested.

### BP-12 — Standalone Nest context

Selected: **Nest standalone application context (no HTTP)**.

- [ ] In `main.ts` use `NestFactory.createApplicationContext(AppModule, { bufferLogs: true })`
      instead of `create` + `listen`; install logger, flush logs, `enableShutdownHooks`.
- [ ] Remove the global `ValidationPipe` and the `listen(PORT)` call; remove `PORT`
      from required config/docs (or keep optional/unused? prefer remove).
- [ ] Remove `@nestjs/platform-express` and `@nestjs/core`/`reflect-metadata` remain
      required; update `package.json`.
- [ ] Update `10-deployment-and-operations.md` (no HTTP port) and `.env.example`.
- [ ] Update `docker-compose.yml` (remove any port assumption; none currently).

**Acceptance:** app starts, connects Telegram, runs schedulers, and shuts down cleanly
with no listening socket.

---

## Phase 5 — Quality, data & docs (BP-3, BP-11, BP-13, BP-14)

### BP-3 — CSV export safety

- [ ] Neutralize spreadsheet formula injection in `csvEscape` (e.g. prefix cells
      starting with `=`, `+`, `-`, `@`, tab, CR with `'` or a leading space) before
      quoting.
- [ ] Add a test for formula-prefixed values.
- [ ] Document that `data/exports/` contains personal data; add a retention/cleanup
      policy (e.g. delete after N days or on `.sondage delete`) and keep it out of
      backups/source control (already git-ignored).

**Acceptance:** exported cells cannot execute as formulas; retention is documented
and (optionally) implemented.

### BP-11 — Query/performance improvements

- [ ] Replace in-JS counting (`findMany` then loop) with `prisma.*.count()` /
      `groupBy` in `countDeliveries`, `refreshCampaignRuns`, `deliveryOverview`
      counts, and campaign status counts.
- [ ] Add pagination/limits to queries that currently load full sets
      (e.g. `history` per-run counts, `latestDeliveryStatuses` if sets grow).
- [ ] Keep the sequential send loop (rate limiting) but avoid per-user N+1 writes
      where a batched `updateMany` is possible in `syncVoters` / `syncNonVoters`.
- [ ] Measure with representative data; ensure behavior parity via tests.

**Acceptance:** no unbounded `findMany` used only to count; tests still pass.

### BP-13 — CI & test coverage

- [ ] Add unit tests for `TelegramClientService` using mocks for the MTProto client
      (audience pagination, poll voters, profile, link building, error mapping).
- [ ] Add config-validation tests (see BP-9).
- [ ] Extend `lint` script to include `test/**/*.ts` (or a dedicated script).
- [ ] Add a dependency audit step in CI (`pnpm audit` / GitHub dependency review) and
      optionally a container scan.
- [ ] Consider running the CI job on a matrix only if needed (currently single Node 22).

**Acceptance:** new tests run in CI; lint covers tests; audit step present.

### BP-14 — Documentation

- [ ] Add a root `README.md` (overview, quick start, commands, pointer to `specs/`).
- [ ] Remove or refresh stale root docs: `todo.md` (outdated checkboxes), `status.md`,
      `track.md`; move still-relevant content into `specs/` or delete.
- [ ] Keep `specs/` as the single documentation source; update the index.

**Acceptance:** root README exists and links `specs/`; no stale contradicting docs.

---

## Legacy scripts (BP-2)

Selected: **move to `legacy/` + harmonize env**.

- [ ] Move `index.ts`, `draft.ts`, `liste.ts`, `send.ts`, `token.ts` to `legacy/`
      (keep `token.ts` wired to `npm run token` or update the script path).
- [ ] Replace hard-coded chat ids (`-1003619737088`, `-1001181402251`) and CSV paths
      with arguments or env vars; document them.
- [ ] Harmonize credentials env var: use `SESSION_STRING` (like the app) instead of
      `SESSION_TOKEN`; update `token.ts` messaging.
- [ ] Add `legacy/` to `tsconfig.json` `exclude` explicitly (currently the scripts are
      simply outside `include`) and document they are unmaintained.
- [ ] Ensure no secrets or personal data are referenced.

**Acceptance:** scripts moved, no hard-coded ids, consistent env var, app unaffected.

---

## Verification checklist (when applying)

- [ ] `pnpm install --frozen-lockfile`
- [ ] `pnpm prisma generate` and a fresh `prisma migrate deploy`
- [ ] `pnpm lint` (sources + tests)
- [ ] `pnpm typecheck`
- [ ] `pnpm test`
- [ ] `docker build -t telegram-userbot .`
- [ ] Manual smoke test: `.help`, `.rappel` selection, `.sondage` selection,
      `.rappel send` to a test chat, graceful shutdown.
- [ ] Re-scan history for secrets after BP-1.

## Out of scope / intentionally not changed

- The documented behavioral quirks (`.rappel send`/`planifier` not changing
  `Trigger.status`, `.group` placeholder, `.uncible` per-user opt-out) are recorded as
  current behavior in the specs and are not refactors unless explicitly requested.
- Legacy scripts are not reintroduced into the compiled application.
