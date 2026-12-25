# edex-link-gm

The Google Messages sidecar of eDEX Link: a small Go program around
[`libgm`](https://github.com/mautrix/gmessages) (pinned release tag) that speaks JSON lines over
stdin/stdout to `edex-linkd`. It gives eDEX full SMS + RCS + MMS through Google Messages' device
pairing, with no SMS permission on the phone.

**License: AGPL-3.0-or-later** (libgm is AGPL). It is a separate program, run as a subprocess; eDEX-DE
itself stays GPL-3.0. Source is shipped with every binary build.

It never stores anything: the pairing session is emitted as an opaque blob (`{"event":"session"}`)
and loaded back with `{"cmd":"load"}`; `edex-linkd` keeps it in the Secret Service.

## Commands (one JSON object per line on stdin)

| cmd | fields | answers |
|---|---|---|
| `pair` | – | `qr` events (a new URL every 30 s), then `paired` and `session` |
| `load` | `session` (blob) | `ready` (or `error`) |
| `conversations` | `limit` | `conversations` `{items:[{id,name,snippet,time,unread,rcs,group,addresses,names}]}` |
| `messages` | `conversation`, `limit`, optional `cursor_id` + `cursor_ts` (page older than that message) | `messages` `{conversation, items:[message], more, cursor_id?, cursor_ts?}` |
| `send` | `to` (number) or `conversation`, `text`, optional `attachments:[path]` (uploaded first) | `sent` `{id, ok, status, conversation, tmp_id, error}` |
| `react` | `conversation`, `message`, `emoji`, optional `remove` | `reacted` `{ok, error}` |
| `read` | `conversation`, optional `message` (default: the latest) | `read` `{ok, conversation, error}` |
| `download` | `media_id`, `key` (base64), `path` | `downloaded` `{ok, path, size, error}` (decrypted, written 0600) |
| `unpair` | – | `unpaired` |

A message is `{id, tmp_id, conversation, conversation_name, from_me, sender, sender_name, text,
time (ms), ts (µs, for cursors), status (received|sending|sent|delivered|read|failed|deleted),
gm_status, attachments:[{id, key, name, mime, size}], reactions:[{emoji, count, from_me}]}`.
Tombstones (system lines) are left out.

Every answer carries the request's `id` when one was given. Asynchronous events: `message`
(incoming/outgoing; `old` for history replayed on connect), `conversation` (a changed conversation), `phone` (`responding` true/false), `session` (refreshed blob), `error`.
