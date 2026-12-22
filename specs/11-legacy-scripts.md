# 11 — Legacy Root Scripts

The repository root still contains standalone TypeScript scripts used before the
NestJS application existed. They are **not part of the compiled application**:
`tsconfig.json` only includes `src/**/*.ts` and `test/**/*.ts`, and `nest build` does
not compile them. They use the environment variable `SESSION_TOKEN` (whereas the
NestJS app uses `SESSION_STRING`).

They are documented here for completeness. None of them is referenced by `src/`.

| File | Purpose |
| --- | --- |
| `token.ts` | Interactive session generator (also wired as `npm run token`) |
| `liste.ts` | Lists the operator's conversations to discover chat ids |
| `index.ts` | Extracts group/channel participants to a CSV |
| `send.ts` | Sends a templated DM to ids listed in a CSV, with delays |
| `draft.ts` | Sends personalized DM "drafts" with per-row error tracking |

> These scripts contain hard-coded assumptions (group id, CSV paths, message
> templates). They are legacy tooling, not maintained features.

## `token.ts`

- Reads `API_ID` and `API_HASH` (required, validated), then uses `client.start(...)`
  interactively (phone number, login code, optional 2FA password).
- Prints `SESSION_STRING=<saved session>` to paste into `.env`.
- Uses `StringSession('')` initially; disconnects in `finally`.
- Invoked via `npm run token`.

## `liste.ts`

- Connects with `new StringSession(SESSION_TOKEN)`, `API_ID`, `API_HASH`.
- Calls `getDialogs({ limit: 50 })` and prints each dialog's name, id and approximate
  type (user / group / channel-supergroup).
- Prints guidance to copy the target group id (often negative, starting with `-100…`).

## `index.ts`

- Hard-coded `TARGET_CHAT_ID` and output file `participants_complet.csv`.
- Connects and streams group/channel participants to CSV with many columns (ID,
  username, first/last name, phone [usually empty due to privacy], bot, premium,
  verified, scam, status/online information, etc.).
- Includes helpers to escape CSV fields and translate `Api.User` statuses to French
  labels (online / offline / recently / last week / last month / etc.).

## `send.ts`

- Reads `global_participants_unique.csv` (identifier column `ID`).
- Sends a templated message (`MESSAGE_TEMPLATE`, placeholder syntax `{ColumnName}`) to
  each id using the user's CSV fields.
- Uses random delays between messages (`MIN_DELAY_SEC`..`MAX_DELAY_SEC`, default
  30–60 s) to reduce ban risk.
- Includes a CSV line parser tolerant of quoted fields.

## `draft.ts`

- Reads `global_participants_unique.csv` and writes failures to
  `echecs_brouillons.csv`.
- Same templated, personalized message idea as `send.ts` but with shorter random
  delays (default 2–5 s) and per-row error capture.
- Caches group members (`getParticipants`) before sending to improve id resolution.

## Relationship with the NestJS app

The NestJS application supersedes these scripts with a command-driven workflow:

- Telegram session is provided via `SESSION_STRING` (validated by Joi, used by
  `TelegramClientService`).
- Group audience discovery is done at runtime via `getChatAudience` / poll voters
  (no CSV pipeline).
- Sending is rate-limited by `CAMPAIGN_SEND_DELAY_MS`, retries and FloodWait handling
  in the execution engine, and persisted delivery state.
- No dependency exists from `src/` to these root files; they can be removed or moved
  to a `legacy/` folder without affecting the application.
