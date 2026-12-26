# eDEX Link protocol — version 1 (FROZEN; current text v1.2)

The wire contract between the laptop (`edex-linkd`, eDEX-DE) and the phone (eDEX Launcher module
`:edex:link`). It is the only cross-repo contract. **v1 is frozen**: changes are made by proposing
v1.x (additive only: new optional fields, new message types) or v2 (anything breaking), never by
editing v1 in place.

Reference implementation: the `link-proto` crate (`link-proto/`). Test vectors both sides must pass:
`link-proto/vectors/*.json` (§11).

Conventions: all JSON is UTF-8; field names are `snake_case`; times are **unix milliseconds** (i64);
binary values in JSON are **base64url without padding** (RFC 4648 §5) unless stated; "hex" is
lowercase. Unknown JSON fields MUST be ignored. Integers fit in an i64.

---

## 1. Roles and identities

- Two devices form a **pair**: the **laptop** and the **phone**. The laptop is the TLS **server** and
  the session **leader** (it picks the active link); the phone is the TLS **client**, on every link.
- Each device has a long-term **device key**: ECDSA **P-256** (secp256r1), in a self-signed X.509
  certificate (any subject; validity is ignored). The laptop keeps it in the Secret Service, the
  phone in the Android KeyStore.
- **Fingerprint** `fp` = SHA-256 of the certificate's **SubjectPublicKeyInfo DER** (the same bytes as
  Java's `PublicKey.getEncoded()`), base64url (43 chars). Peers are pinned by `fp`, never by CA.
- **device_id**: a random 128-bit id, hex (32 chars), made once per install.
- **pair_id** = hex SHA-256 of the two fingerprints' raw 32-byte digests, sorted byte-wise and
  concatenated (`min(a,b) || max(a,b)`). Both sides and the relay compute the same value.

> Why P-256 and not Ed25519 (the plan's first choice): Ed25519 TLS client certificates aren't
> available on every supported Android version's TLS stack and KeyStore; P-256 is supported by
> Conscrypt, the Android KeyStore and rustls everywhere.

## 2. Layers

```
 features (texts, notifications, files, clipboard, status, find, media, calls)
 session   (§5: sequence numbers, acks, outbox replay, resume across links)
 framing   (§4: u32 length + kind byte)
 TLS 1.3   (§3: mutual, pinned fingerprints, ALPN "edexlink/1")
 link      (§6: LAN TCP, Bluetooth RFCOMM/L2CAP, Wi-Fi Direct TCP, tailnet TCP, relay WebSocket)
```

The same TLS + framing + session runs on every link: a link is just a byte stream.

## 3. TLS

- TLS **1.3 only**, ALPN `edexlink/1`, mutual authentication with the device certificates above.
  Cipher suites: any TLS 1.3 suite; signature scheme `ecdsa_secp256r1_sha256`.
- Verification is by **pinning only**: the server accepts a client certificate whose `fp` is a paired
  phone (or any certificate while a pairing window is open, §7); the client accepts the server only if
  its `fp` equals the pinned laptop `fp` (from the QR code at pairing). No hostname or CA checks.
- Session tickets / resumption are allowed (faster link switches) but not required.

## 4. Framing (inside TLS)

Every frame: `u32 length` (big-endian, counts the bytes after it) then `u8 kind` then the payload.

| kind | name | payload |
|---|---|---|
| `0x4A` (`'J'`) | JSON | one UTF-8 JSON object: the **envelope** (§5.1) |
| `0x42` (`'B'`) | binary | `u32 header_len` (big-endian), a UTF-8 JSON header object, then raw bytes (file chunks, §9.6) |

Limits: `length` ≤ **1 048 576** (1 MiB) for JSON frames and ≤ **1 048 576 + 4096** for binary
frames. A receiver MUST close the link on a larger length, an unknown kind or invalid JSON.

## 5. Session

### 5.1 Envelope

```json
{"t": "notif.posted", "seq": 12, "ack": 40, "b": { … }}
```

| field | meaning |
|---|---|
| `t` | message type (§8–§9). Unknown types are acknowledged and ignored. |
| `seq` | sender's sequence number for **reliable** messages, starting at 1 per session and +1 each; `0` (or absent) = unsequenced (control: `hello`, `ack`, `ping`, `pong`, `link.*`, `pair.*`, file chunks). |
| `ack` | highest **contiguous** `seq` received from the peer in this session (0 = none). Optional on every frame. |
| `b` | body object (may be `{}`; absent = `{}`). |

### 5.2 Reliability

- Each side keeps an **outbox** of its reliable frames until the peer's `ack` covers them, **persisted**
  across restarts (phone: Room; laptop: SQLite). Retransmit unacked frames, in order, after every
  `hello` exchange (§5.3), on whatever link is up.
- A receiver processes a reliable frame only if `seq == last_rx + 1`; it ignores `seq ≤ last_rx`
  (duplicate) and drops `seq > last_rx + 1` (gap; the sender will replay). It acknowledges with `ack`
  on its next frame, or with an `ack` message within **200 ms** if it has nothing to send.
- Feature messages also carry their own ids (notification `key`, message `id`, `xfer_id`, `client_id`)
  so a replay after a session reset is still idempotent.

### 5.3 `hello` (first frame on every link, both directions, unsequenced)

```json
{"t":"hello","b":{"proto":1,"min_proto":1,"device_id":"…","name":"nullsector","kind":"laptop",
 "app":"edex-linkd 4.13.0","link":"lan","session":"9f…","last_rx":40,"features":["status","notif","clip","files","find","texts","media","calls"]}}
```

- `kind`: `laptop` | `phone`. `link`: the link type it was sent on (§6). `features`: what this side
  supports; a feature is used only if both list it.
- `session`: the sender's current session id (hex, 128-bit random, made at pairing and on reset).
  `last_rx`: the highest contiguous seq it has received in that session.
- If both `session` values are equal, the session **resumes**: each side retransmits its outbox
  frames with `seq > peer.last_rx`. If they differ, the **laptop** sends `session.reset` with a new id
  (both sides then drop their outbox, reset `seq`/`last_rx` to 0 and use the new id).
- Version: each side uses `min(proto, peer.proto)`; if that is below either `min_proto`, send
  `error` with code `proto` and close.

### 5.4 Keepalive and link health

- `ping` `{"n": <u32>}` → `pong` `{"n": same}`, unsequenced. Interval: **25 s** while active, **240 s**
  idle (the phone decides, see `link.policy`); a link with no frames for **2 intervals + 5 s** is dead.
  *v1.2:* the phone sends `link.policy` again whenever its interval changes (25 s while the screen is
  on, a transfer runs or a feature message moved in the last 2 minutes; 240 s otherwise), and the
  laptop's dead-link timer follows the latest `keepalive_s` of that link.
- `ack` `{}`: unsequenced, carries only the envelope's `ack`.

## 6. Links and the active link

Link types (`link` field values): `lan`, `bt` (RFCOMM, or L2CAP CoC fallback), `p2p` (Wi-Fi Direct or
the phone's LocalOnlyHotspot), `tailnet`, `relay`.

- Several links may be authenticated at once (e.g. `lan` active + `bt` standby). Reliable frames are
  sent **only on the active link**; a receiver accepts frames from any authenticated link of the pair
  (seq dedupes them).
- The **laptop** chooses the active link and announces it: `link.use` `{"link":"lan"}`. The phone
  switches immediately; frames already in flight on the old link are harmless (dedupe).
  Priority (Ari's decision): **lan + bt** (lan active, bt hot standby) → **tailnet** → **relay**.
  `p2p` is raised on demand for bulk transfer only (§6.4).
- Make-before-break: a new link is authenticated (TLS + `hello`) before `link.use` moves to it; the
  old link is closed only after that.

### 6.1 LAN and tailnet

- Laptop listens on TCP **47820** on its LAN and `tailscale0` addresses.
- LAN discovery: mDNS service `_edexlink._tcp.local.`, TXT `id=<laptop device_id>`, `v=1`. The phone
  also dials the last known addresses directly.
- `link.candidates` (laptop → phone, unsequenced, sent after `hello` and whenever they change):

```json
{"t":"link.candidates","b":{"lan":[{"host":"192.168.25.77","port":47820}],
 "tailnet":[{"host":"100.90.62.61","port":47820},{"host":"nullsector.tail1234.ts.net","port":47820}],
 "bt":{"addr":"AA:BB:CC:DD:EE:FF","rfcomm_uuid":"8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c10","psm":0},
 "relay":{"url":"wss://link-relay.aricummings.com/v1"}}}
```

### 6.2 Bluetooth

- RFCOMM service UUID **`8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c10`** (registered by the laptop with
  BlueZ `ProfileManager1`). L2CAP CoC fallback: the PSM is in the GATT characteristic below.
- BLE presence: the laptop advertises service UUID **`8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c11`** with
  service data = the 8-byte **rotating id** (§10.5). GATT service of the same UUID, one read-only
  characteristic **`8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c12`** = JSON `{"v":1,"psm":<u16 or 0>}`.
- Bulk chunk size on `bt`: **16 KiB**.

### 6.3 Relay

The relay is a blind WebSocket forwarder at `wss://link-relay.aricummings.com/v1` (§10). Inside the
WebSocket the bytes are the normal TLS stream, so the relay only sees ciphertext.

### 6.4 Wi-Fi Direct / hotspot (bulk on demand)

- `link.p2p.offer` (laptop → phone): `{"mode":"p2p","ssid":"DIRECT-xy-eDEX","passphrase":"…",
  "freq":5180,"host":"192.168.49.1","port":47820}`; or (phone → laptop) `{"mode":"hotspot","ssid":
  "…","passphrase":"…"}` when the phone raised a LocalOnlyHotspot. The laptop joins that network and
  sends `link.candidates` with its address there; the phone dials it on 47820 as usual (the phone
  always dials, the laptop always listens).
- `link.p2p.result` `{"ok":true}` or `{"ok":false,"error":"…"}`. The group is torn down after 60 s
  without bulk traffic.
- *v1.2:*
  - For `mode: "p2p"` the phone joins the group and dials the offer's `host`:`port`.
  - `link.p2p.request` (laptop → phone) `{"mode":"hotspot"}`: the laptop can't raise a group (or the
    phone answered the p2p offer with `ok:false`); the phone raises a LocalOnlyHotspot and answers
    with `link.p2p.offer` `mode: "hotspot"`, or `link.p2p.result` `ok:false`.
  - After joining a hotspot the laptop sends `link.candidates` with a `p2p` list
    (`[{"host":"…","port":47820}]`): its address on that network. Older phones ignore the key.
  - `link.p2p.close` (either side) `{}`: tear the group/hotspot down now (bulk finished or 60 s idle).
  - The bulk rule (§6.5): a file larger than `bulk_max_bt_bytes` doesn't start while `bt` is the only
    fast-enough link; the sender first raises p2p (or the hotspot), then tries the relay, and only
    then trickles over `bt`. Chunks go on the fastest authenticated link (p2p > lan > tailnet > relay >
    bt).

### 6.5 Policy

`link.policy` (phone → laptop, unsequenced) `{"keepalive_s":25,"bulk_max_bt_bytes":26214400}`: the
phone's current keepalive interval and the largest file it accepts over `bt` alone (default 25 MB).

## 7. Pairing

### 7.1 QR code (shown by eDEX)

```
edexlink://pair?v=1&id=<laptop device_id>&n=<name>&fp=<laptop fp>&c=<code>&p=47820
  &h=<host>,<host>…&bt=<BT address>&r=<relay URL>
```

- Query values are percent-encoded; `h` is a comma list (LAN first, then tailnet addresses/names);
  `bt`, `h` and `r` may be absent. `c` = one-time **pairing code**: 10 characters from the alphabet
  `23456789abcdefghjkmnpqrstuvwxyz` (no 0/1/i/l/o), valid **10 minutes**, single use.

### 7.2 Exchange (over the first link that works: LAN, then BT, then the relay rendezvous §10.4)

The phone connects with its own certificate and pins the laptop `fp` from the QR. The laptop has a
pairing window open, so it accepts the unknown client certificate for this exchange only.

1. phone → `pair.request` `{"code":"…","device_id":"…","name":"Pixel 11 Pro XL","model":"…",
   "os":"Android 17","app":"edex-launcher 0.2.0"}`
2. laptop checks the code (wrong → `pair.result` `{"ok":false,"error":"code"}` and close). Both sides
   compute the **SAS** (§7.3) and show it. The user confirms on the laptop.
3. laptop → `pair.result` `{"ok":true,"device_id":"…","name":"…","session":"<new session id>",
   "pair_id":"…","relay":"wss://…/v1"}` (or `{"ok":false,"error":"rejected"}`).
4. Both persist the peer `fp`, `device_id`, `name` and `session`, then exchange `hello` and continue as
   a normal session. Afterwards (in-session, not part of the handshake): the phone runs the Android
   CompanionDeviceManager association and the OS Bluetooth bond; both register the pair on the relay
   (§10.2).

`pair.*` frames are unsequenced. Unpairing: `pair.revoke` `{}` (either side, reliable); both delete the
pairing, the relay registration and the BT bond.

### 7.3 SAS (the 6-digit check)

`SAS = u32_be(SHA-256("edexlink-sas-v1" || fp_laptop_raw || fp_phone_raw || code_utf8)[0..4]) mod 1 000 000`,
shown as 6 digits with leading zeros (`fp_*_raw` = the 32-byte digests).

## 8. Control messages (summary)

| type | dir | seq | body |
|---|---|---|---|
| `hello` | both | – | §5.3 |
| `session.reset` | L→P | – | `{"session":"<new id>"}` |
| `ack` | both | – | `{}` |
| `ping` / `pong` | both | – | `{"n":u32}` |
| `link.candidates` | L→P | – | §6.1 |
| `link.use` | L→P | – | `{"link":"lan"}` |
| `link.policy` | P→L | – | §6.5 |
| `link.p2p.offer` / `link.p2p.result` | both | – | §6.4 |
| `link.p2p.request` | L→P | – | §6.4 (v1.2) `{"mode":"hotspot"}` |
| `link.p2p.close` | both | – | §6.4 (v1.2) `{}` |
| `pair.request` / `pair.result` | – | – | §7.2 |
| `pair.revoke` | both | ✓ | `{}` |
| `error` | both | – | `{"code":"proto|bad_frame|unsupported|internal","message":"…","ref":<seq>}` |

## 9. Feature messages (all reliable: `seq` > 0)

### 9.1 Status (`status`)
- `status.battery` P→L `{"level":0-100,"charging":bool,"plugged":"ac|usb|wireless|none"}`: on change.
- `status.device` P→L `{"network":"wifi|cell|none","signal":0-4,"carrier":"…","dnd":bool,"ringer":"normal|vibrate|silent"}`.
- `status.laptop` L→P `{"battery":0-100|null,"charging":bool|null,"locked":bool}`.

### 9.2 Notifications (`notif`)
- `notif.posted` P→L `{"key":"…","pkg":"com.whatsapp","app":"WhatsApp","title":"…","text":"…",
  "time":ms,"group":"…","ongoing":bool,"silent":bool,"icon":"<base64 PNG, ≤ 64×64>"|null,
  "actions":[{"id":"0","title":"Reply","input":true},{"id":"1","title":"Mark as read","input":false}]}`.
  The same `key` again = update.
- `notif.removed` P→L `{"key":"…"}`.
- `notif.action` L→P `{"key":"…","action":"0","text":"reply text"|null}`.
- `notif.dismiss` L→P `{"key":"…"}`.

### 9.3 Texts via the phone's SMS database (`texts`; GitHub build only; the laptop's primary text
engine is Google Messages pairing, which does not use this protocol)
- `text.threads.get` L→P `{"before":ms|null,"limit":n}` → `text.threads` P→L `{"threads":[{"id":"…",
  "addresses":["+1…"],"names":["…"],"snippet":"…","time":ms,"unread":n}],"more":bool}`.
- `text.messages.get` L→P `{"thread":"…","before":ms|null,"limit":n}` → `text.messages` P→L
  `{"thread":"…","messages":[<message>],"more":bool}`.
- `<message>` = `{"id":"sms:123|mms:45","thread":"…","from_me":bool,"address":"+1…","body":"…",
  "time":ms,"status":"received|sending|sent|failed|read","attachments":[{"id":"…","mime":"image/jpeg",
  "size":n,"name":"…"}]}`.
- `text.received` P→L `{"message":<message>}` (new incoming or sent-from-phone message).
- `text.send` L→P `{"client_id":"…","addresses":["+1…"],"body":"…","attachments":["<xfer_id>"]}` →
  `text.send.result` P→L `{"client_id":"…","ok":bool,"message":<message>|null,"error":"…"|null}`.
- `text.read` L→P `{"thread":"…"}`. Attachment bytes come by `file.get` (§9.6) with the attachment id.

### 9.4 Clipboard (`clip`)
- `clip.set` both `{"text":"…","time":ms}` (text only in v1; ≤ 256 KiB).

### 9.5 Find (`find`)
- `find.ring` both `{"on":bool}`: ring the receiver at full volume (phone: through DND, plus torch).
- `find.state` both `{"ringing":bool}`.

### 9.6 Files (`files`)
- `file.offer` sender→receiver `{"xfer_id":"…","name":"…","size":n,"mime":"…","sha256":"hex",
  "mtime":ms}` → `file.accept` `{"xfer_id":"…","offset":n}` (resume point: bytes already held) or
  `file.reject` `{"xfer_id":"…","reason":"declined|space|too_big"}`.
- Chunks: **binary frames** (§4), unsequenced, header `{"xfer_id":"…","offset":n}`, data ≤ 256 KiB
  (16 KiB on `bt`). They may go on any authenticated link (the fastest), not only the active one.
- `file.progress` receiver→sender `{"xfer_id":"…","received":n}` (contiguous bytes held), at least
  every 1 MiB and at the end; the sender resumes from `received` after any link switch.
- `file.done` receiver→sender `{"xfer_id":"…","ok":bool,"error":"sha256"|null}`; `file.cancel` either
  side `{"xfer_id":"…"}`.
- `file.get` L→P `{"xfer_id":"…","ref":"<attachment id>"}`: the phone answers with `file.offer` using
  that `xfer_id`.
- `xfer_id`: 128-bit random hex. Content identity is `sha256`, so an interrupted transfer resumes even
  under a new `xfer_id` when `sha256` and `size` match.

### 9.7 Media (`media`)
- `media.state` P→L / L→P `{"sessions":[{"id":"…","app":"…","title":"…","artist":"…","album":"…",
  "playing":bool,"position_ms":n,"duration_ms":n,"can":["play","pause","next","prev","seek"]}]}`.
- `media.control` `{"id":"…","action":"play|pause|toggle|next|prev|seek","position_ms":n|null}`.

### 9.8 Calls (`calls`)
- `call.state` P→L `{"state":"ringing|offhook|idle","name":"…"|null,"number":"…"|null}`.
- `call.silence` L→P `{}`.

## 10. Relay (`wss://link-relay.aricummings.com/v1`)

Text WebSocket messages are JSON control; **binary** messages are the forwarded byte stream (the inner
TLS). The relay never stores messages.

*Connection health (no wire change):* WebSocket ping/pong is below this layer. The relay pings a
connection nothing was received from for 330 s and closes it when nothing arrives within 30 s more
(then tells the other side `present: false`); a connection that neither authenticates nor sends
`rendezvous` within 15 s is closed. A device's reconnect replaces and closes its old connection
without a new epoch. The laptop pings the relay after 270 s without sending, so the proxy in front
(idle timeout ≥ 600 s) keeps its socket while no phone is present.

### 10.1 Authentication
1. relay → `{"t":"challenge","nonce":"<b64url 32 bytes>"}`
2. client → `{"t":"auth","cert":"<b64url DER certificate>","sig":"<b64url DER ECDSA-SHA256 signature>"}`
   over `"edexlink-relay-v1" || nonce_raw`. The relay's identity of the client is its `fp`.
3. relay → `{"t":"ok","fp":"…"}` or `{"t":"error","code":"auth"}` and close.

### 10.2 Registering a pair
`{"t":"register","pair_id":"…","peer_fp":"…"}` from **both** devices (each authenticated). The pair is
active once both registrations agree (`pair_id` = §1 over the two fps). `{"t":"unregister","pair_id"}`
from either side revokes it. Replies: `{"t":"registered","pair_id","active":bool}`.

### 10.3 Joining
`{"t":"join","pair_id":"…"}` → `{"t":"peer","present":bool,"epoch":n}`, and again to both sides whenever
the peer joins or leaves. Each time both are present the relay starts a new **epoch**: binary messages
are forwarded only within the same epoch, and a new epoch means a new TLS connection (the phone starts
it). Limits are per pair (a byte rate with a burst); a sender over the limit is slowed down, never
dropped, since the messages carry the inner TLS stream.

### 10.4 Pairing rendezvous (before a pair exists)
`{"t":"rendezvous","id":"<hex SHA-256("edexlink-pair-v1" || code_utf8)>"}` without `auth`; the laptop
joins the same id while its pairing window is open, then the bytes are forwarded as in §10.3 so the
§7.2 exchange runs over TLS through the relay. Rendezvous ids expire after 10 minutes.

*v1.1 clarification (no wire change):* after `rendezvous`, the relay answers each side with
`{"t":"peer","present":bool,"epoch":n}` exactly as for `join` (§10.3), and again whenever the other
side arrives or leaves. The phone waits for `present: true` before it starts TLS, and starts a new TLS
connection on every new epoch; the laptop (TLS server) just waits for the ClientHello.

### 10.5 BLE rotating id (not relay-related; used by §6.2)
First 8 bytes of `HMAC-SHA256(key = pair_id_raw (32 bytes), msg = "edexlink-ble-v1" ||
u64_be(floor(unix_seconds / 900)))`. The phone accepts the current and the previous 15-minute epoch.

## 11. Test vectors

`link-proto/vectors/`:
- `frames.json`: envelopes with their exact frame bytes (hex), including a binary chunk frame.
- `pairing.json`: fingerprints, `pair_id`, SAS, rendezvous id, QR URI build/parse, BLE rotating ids.
- `messages.json`: one example body for every message type above; each must parse and re-encode.

Both implementations run all vectors in their unit tests.

## 12. Revisions

- **v1.0** (2026-12-20): frozen.
- **v1.1** (2026-12-20): §10.4 states that the relay sends `peer` messages on a rendezvous as on
  `join`, and that the phone waits for `present: true` before TLS. Clarification only; no wire or
  vector change.
- **v1.2** (2026-12-24): additive. `link.p2p.request`, `link.p2p.close`, the `p2p` candidates key,
  dialing the offer's host for `mode:"p2p"`, the bulk rule wording (§6.4), and `link.policy` resent on
  keepalive changes (§5.4). `proto` stays 1; older peers ignore the new types and key.

