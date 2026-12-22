# 08 — Telegram Integration

The Telegram layer wraps `teleproto` (MTProto user client). It is split into:

- `TelegramClientService` (`src/telegram/telegram-client.service.ts`) — low-level
  client wrapper (connection, sending, audience, poll voters, profiles).
- `TelegramService` (`src/telegram/telegram.service.ts`) — the command listener
  (documented in [03-command-interface.md](./03-command-interface.md)).
- `TelegramClientModule` / `TelegramModule` — DI wiring.

## Connection lifecycle

`TelegramClientService`:

- `onModuleInit`: if `TELEGRAM_AUTOCONNECT !== 'false'`, builds a
  `TelegramClient(new StringSession(SESSION_STRING), API_ID, API_HASH, { connectionRetries: 5 })`,
  calls `connect()`, logs `telegram.connected`. If autoconnect is disabled, no client
  is created.
- `onModuleDestroy`: disconnects if connected.
- `getClient()`: throws `Le client Telegram n’est pas connecté` if not connected.
- `connected` getter: `client !== undefined`.

`getSelfId()`: calls `getMe()` and caches the operator's id as a string; return type is
`string | null` (returns `null` on failure, logging `telegram.self_unavailable` at
debug). Used everywhere to exclude the operator.

## Sending methods

| Method | Purpose |
| --- | --- |
| `sendMessage(chatId, text, options?)` | Send text. Options: `replyTo`, `schedule` (converted to Unix seconds), `entities` (`formattingEntities`), `linkPreview` (default `true`). |
| `sendFile(chatId, file, caption?, replyTo?)` | Send a document (`forceDocument: true`). Used for CSV exports. |
| `deleteScheduledMessage(chatId, messageId)` | Delete a native scheduled message (legacy reconciliation/cancel). |
| `getScheduledMessage(chatId, messageId)` | Fetch a native scheduled message or `null`. |

`TelegramService` replies with `linkPreview: false` for command responses; the
execution engine uses the default (`true`) for reminder/campaign messages.

## Poll and audience API

### `getPollMessage(chatId, messageId)`

Returns the `Api.Message` or `null`.

### `buildMessageLink(chatId, messageId)`

- Resolves the entity; returns `null` if it is not an `Api.Channel`.
- If the channel has a username → `https://t.me/<username>/<messageId>`.
- Else → `https://t.me/c/<channelId>/<messageId>`.
- Errors log `telegram.message_link_failed` and return `null`.

### `getProfile(userId)` → `{ displayName, username } | null`

- If `userId == selfId` uses `getMe()`; else `getEntity(Number(userId))` and keeps it
  only if it is an `Api.User`.
- `displayName` = `${firstName} ${lastName}` trimmed, falling back to `username`.
- Failures log `telegram.profile_failed` and return `null`.
- `getDisplayName(userId)` returns `profile?.displayName ?? null`.

### `getChatAudience(chatId)` → `ChatAudienceResult`

Returns `{ members: Map<userIdString, PollAudienceMember>, complete, total }`.

- Entity must be an `Api.Channel` (supergroup/channel); otherwise throws
  `TelegramAudienceError('unsupported_chat', ...)`.
- If the operator left the channel → `'channel_private'`.
- Fetches participants with filter `ChannelParticipantsRecent`, `showTotal: true`.
- `complete = total === null || participants.length >= total`; warns
  `telegram.audience_incomplete` when incomplete.
- Keeps only `Api.User` entries, excludes bots, deleted accounts, and the operator
  session.
- Each member: `{ userId: BigInt, displayName, username }`.

Error mapping (`mapAudienceError`) → `TelegramAudienceError` with codes:

| Code | Trigger | Message (French) |
| --- | --- | --- |
| `flood_wait` | `FloodWaitError` | `Telegram limite les requêtes : réessayez dans N s.` |
| `admin_required` | message contains `CHAT_ADMIN_REQUIRED` | operator must be admin |
| `channel_private` | `CHANNEL_PRIVATE` / `CHANNEL_INVALID` | cannot access group/channel |
| `unavailable` | any other error | generic failure (logs `telegram.audience_unavailable`) |

### `getPollVoters(chatId, messageId, option)` → `Map<userIdString, PollVoter> | null`

- Fetches the poll message; returns `null` if not a poll.
- If the poll is not `publicVoters` → returns `null` (logs `poll.anonymous` at debug).
- Otherwise collects voters for the given option bytes.
- Any error → logs `poll.voters_unavailable` and returns `null`.

`PollVoter = { displayName: string | null, username: string | null }`.

### `getPollVotersAll(chatId, messageId, options)` → union or `null`

Same as above but unions voters across all option byte buffers. Returns `null` if the
poll is anonymous, if any option collection is incomplete, or on error.

### `collectPollVoters(chatId, messageId, option)`

- Loops `client.invoke(new Api.messages.GetPollVotes({ peer, id, option, limit: 100, offset }))`
  for up to **50 pages**.
- Builds a user map from the returned users; for each `vote.peer` that is a
  `PeerUser`, stores `{ displayName, username }` keyed by user id string.
- Stops when `nextOffset` is absent (`complete = true`).
- If the loop ends without completion, warns `poll.voters_incomplete` and returns
  `null` (callers then skip syncing).

```mermaid
sequenceDiagram
  participant S as PollSyncService
  participant T as TelegramClientService
  participant TG as Telegram

  S->>T: getChatAudience(chatId)
  T->>TG: getEntity + getParticipants(ChannelParticipantsRecent)
  TG-->>T: users + total
  T-->>S: { members, complete, total }

  S->>T: getPollVotersAll(chatId, msgId, options)
  loop each option (<= 50 pages of 100)
    T->>TG: messages.GetPollVotes
    TG-->>T: votes + users + nextOffset
  end
  T-->>S: Map<userId, profile> or null
```

## Entity (formatting) handling

Detailed in [03-command-interface.md](./03-command-interface.md) (`entity.util`):

- Message bodies `.rappel msg` / `.sondage msg` are stored from `rawText` to keep
  entity offsets valid.
- Entities are serialized as JSON (`{ className, ...fields }`) inside
  `config_payload.entities`.
- On send, they are rebuilt via `deserializeEntities` and passed as
  `formattingEntities` — no Markdown re-parsing.
- When a message link is appended by the execution engine, the new link entity's
  offset is computed from the final text length.

## Profile and label helpers

`user-format.ts` (shared by reminders and campaigns):

- `userLabel`: `@username` → `displayName` → `#id`.
- `userLink`: `https://t.me/<username>` (only 100% reliable link) → fallback
  `tg://user?id=<id>`.
- `resolveProfiles`: resolves missing profile fields via `getProfile` and caches them
  in `users` (best-effort; never throws).

## Listener details

- Event: `NewMessage` with `{ outgoing: true }`.
- Only messages whose trimmed `rawText ?? text` start with `.` are handled.
- Replies are sent with `replyTo = message.id`.
- If the command reply carries a `file`, the listener sends it as a document with the
  reply text as caption (used by `.sondage export`).
- `linkPreview` is disabled on command replies.
