# 03 — Command Interface

## Triggering condition

`TelegramService` (in `src/telegram/telegram.service.ts`) registers a `NewMessage`
handler with `{ outgoing: true }`. Therefore the userbot only reacts to messages
**sent by the operator session itself** (userbot semantics).

Handler logic:

1. Read `event.message.rawText ?? event.message.text` and trim it.
2. Ignore messages that do not start with `.`.
3. Require a sender id and a chat id (`chatId ?? senderId`); otherwise log
   `command.ignored` and drop.
4. Dispatch via `CommandService.dispatch(text, BigInt(senderId), event)`.
5. Normalize the result with `toCommandReply` and truncate with `truncateReply`
   (max length `TELEGRAM_TEXT_LIMIT - 96 = 4000`, ellipsis `…`, entities beyond the
   cut removed).
6. Reply in the same chat:
   - if `reply.file` is set → `sendFile(chatId, file.path, reply.text, message.id)`;
   - otherwise `sendMessage(chatId, reply.text, { replyTo: message.id,
     entities: deserializeEntities(reply.entities), linkPreview: false })`.

`rawText` is used deliberately: `message.text` may be re-parsed as Markdown and shift
entity offsets.

```mermaid
sequenceDiagram
  participant TG as TelegramService
  participant P as CommandParser
  participant D as CommandService
  participant H as Handler
  participant S as Service
  participant C as TelegramClientService

  TG->>D: dispatch(text, senderId, event)
  D->>P: parse(text)
  alt invalid / unknown
    P-->>D: null
    D-->>TG: "Commande inconnue. Utilisez .help"
  else valid
    P-->>D: ParsedCommand
    D->>H: execute(command, userId, event)
    H->>S: domain call
    S-->>H: result (string | CommandReply)
    H-->>D: result
    D-->>TG: result
  end
  TG->>C: sendMessage(chatId, reply.text, {replyTo, entities})
```

## Parsing

`CommandParser.parse(input)`:

- Regex: `^\.([a-z]+)(?:\s+([\s\S]+))?$` (case-insensitive, multiline args allowed).
- Recognized command names (case-insensitive, stored lowercase): `rappel`, `sondage`,
  `uncible`, `group`, `help`. Anything else → `null`.
- `rawArgs`: trimmed full argument text (preserves newlines and internal spaces).
- `args`: `rawArgs.split(/\s+/)` if non-empty, else `[]`.

Example:

| Input | Result |
| --- | --- |
| `.rappel` | `{ name:'rappel', args:[], rawArgs:'' }` |
| `.rappel msg Bonjour tout le monde` | `{ name:'rappel', args:['msg','Bonjour','tout','le','monde'], rawArgs:'msg Bonjour tout le monde' }` |
| `.rappel msg ligne1\nligne2` | `rawArgs` keeps the newline |
| `.option 123 2` | `null` (removed) |

## Dispatch

`CommandService.dispatch`:

- Parses; on `null` logs `command.unknown` and returns
  `Commande inconnue. Utilisez .help`.
- Looks up the handler by command name; builds a `Map<CommandName, CommandHandler>`
  from the injected handlers.
- Calls `handler.execute(command, userId, context)` inside a `try/catch`.
- On success logs `command.completed` with `durationMs`.
- On error logs `command.failed` with `err` and returns
  `Une erreur est survenue lors du traitement de la commande.`

Handlers may convert expected errors (`NotFoundException`, `TelegramAudienceError`) to
friendly messages before returning (see `.sondage`).

## Command reference

### `.rappel` — reminder for a poll option

Implemented by `ReminderCommandHandler` → `ReminderService`.

| Usage | Behavior |
| --- | --- |
| `.rappel` (reply to a poll option) | Select current reminder: creates/reactivates workflow + subscription, sets `users.current_reminder_ref`. |
| `.rappel` (no reply) | `list` |
| `.rappel list` | Lists active reminders (sorted by workflow name), `→` marks current. |
| `.rappel select <n>` | Selects reminder at position `n` (1-based) from the list. |
| `.rappel users` | Shows up to 20 users with their current reminder and last delivery status. |
| `.rappel status` | Shows option state, message preview, next/last send, and per-user delivery overview. |
| `.rappel forget` | Clears current reminder and cancels its active deliveries. |
| `.rappel delete` | Permanently deletes the workflow and all its data. |
| `.rappel msg <message>` | Sets the reminder message, preserving Telegram formatting entities. |
| `.rappel send` | Immediately sends a DM to every active recipient (requires text). |
| `.rappel planifier <ISO date>` | Plans the DMs for all active recipients at the given date (≥ 1 min in future). |
| `.rappel set <state>` | Sets the option state (`EN_ATTENTE`, `SCHEDULED`, `EN_COURS`, `FERME` + aliases). |
| anything else | Replies with usage text. |

Details and data payloads: [04-reminders.md](./04-reminders.md).

### `.sondage` — poll campaign (non-voter re-engagement)

Implemented by `PollCommandHandler` → `PollCampaignService`.

| Usage | Behavior |
| --- | --- |
| `.sondage` (reply to a poll message) | Select current campaign; stores coordinates and options. |
| `.sondage` (no reply) | `list` |
| `.sondage list` | Lists campaigns with their option status. |
| `.sondage select <n>` | Selects campaign at position `n` (1-based). |
| `.sondage msg <message>` | Sets the campaign message (entities preserved). |
| `.sondage send` | Launches a run targeting members who have not responded. |
| `.sondage status` | Live status: audience, voters, non-voters, latest run counters and first 20 recipients. |
| `.sondage users [page]` | Paginates recipients of the latest run (20 per page). |
| `.sondage history` | Last 10 runs with counts. |
| `.sondage retry` | New run targeting recipients whose latest delivery is `FAILED`. |
| `.sondage export` | Writes a CSV export and sends it as a document. |
| `.sondage stop` | Cancels active deliveries, marks trigger `FERME`, stops running runs. |
| `.sondage delete` | Permanently deletes the campaign and its data. |
| anything else | Replies with usage text. |

`NotFoundException` and `TelegramAudienceError` are caught in the handler and their
`message` is returned to the user.

Details: [05-poll-campaigns.md](./05-poll-campaigns.md).

### `.uncible` — opt out of a reminder

Implemented by `UncibleCommandHandler` → `ReminderService.removeFromReply`.

- Requires the command to be a reply to a poll option (`replyTo.pollOption`).
  Otherwise returns `Usage: répondez au message de l’option avec .uncible`.
- Resolves the option's trigger and calls `PollAudienceService.markOptOut`
  (cancels active deliveries, sets subscription to `OPT_OUT`).
- Clears the operator's `current_reminder_ref` if it matches the option.
- Returns `Rappel supprimé : <option text>`.

Note: despite the name, it does **not** deactivate the global trigger; it opts out the
calling user's subscription only.

### `.group <chat_id>`

Implemented by `GroupCommandHandler`. Currently a placeholder returning
`Template .group prêt à être implémenté.` No argument validation or persistence is
implemented yet.

### `.help`

Implemented by `HelpCommandHandler`. Returns the static `HELP_TEXT` listing all
commands (exported from `command.service.ts`).

## Reply formatting helpers

### `TextBuilder` (`command.reply.ts`)

Builds a message while tracking link entity offsets:

- `push(text)` / `line(text?)` append text / text + `\n`.
- `link(text, url)` appends `MessageEntityTextUrl` and text.
- `pushLabel(text, url?)` links only if a URL is provided.
- `append(reply)` appends another reply, shifting its entity offsets.
- `build()` trims trailing newlines and returns `{ text, entities? }`.

### `truncateReply`

If `text.length > limit`, keeps `limit - 1` chars + `…` and filters entities whose end
offset exceeds the new text length.

### `entity.util`

- `serializeEntities` stores each Telegram entity as JSON
  `{ className, ...fields }`, dropping internal fields
  (`className`, `CONSTRUCTOR_ID`, `SUBCLASS_OF_ID`, `classType`, `originalArgs`,
  `_`-prefixed, functions, `undefined`).
- `deserializeEntities` rebuilds entities with `new Api[className](fields)`; invalid
  or unknown entities are skipped.
- `sliceEntities(entities, fullText, slice, startIndex?)` keeps entities wholly inside
  the retained substring and shifts offsets by `-start`; returns `undefined` if none.

### `user-format`

- `userLabel(user, userId)`: `@username` if present, else `displayName`, else `#<id>`.
- `userLink(user, userId?)`: `https://t.me/<username>` if username, else
  `tg://user?id=<id>`.
- `resolveProfiles(telegram, prisma, subscriptions)`: for each subscription missing a
  display name or username, fetches the Telegram profile and updates the cached
  `users` row best-effort (failures swallowed).

## Adding a new command (extension point)

1. Add the name to `CommandName` and to the parser allow-list.
2. Create a handler implementing `CommandHandler` (`command` + `execute`).
3. Register it in `CommandModule.providers` and in `CommandService`'s handler map.
4. Document it in `HELP_TEXT`.
