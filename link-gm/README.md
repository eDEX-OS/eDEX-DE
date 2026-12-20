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
| `conversations` | `limit` | `conversations` `{items:[{id,name,snippet,time,unread,rcs}]}` |
| `messages` | `conversation`, `limit` | `messages` `{items:[…]}` |
| `send` | `to` (number) or `conversation`, `text`, `id` | `sent` `{id, ok, error}` |
| `unpair` | – | `unpaired` |

Every answer carries the request's `id` when one was given. Asynchronous events: `message`
(incoming/outgoing), `phone` (`responding` true/false), `session` (refreshed blob), `error`.
