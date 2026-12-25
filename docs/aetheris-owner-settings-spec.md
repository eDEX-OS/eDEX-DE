# Spec: "Owner settings" device scope (`admin`) for the Aetheris web app

Requested by eDEX-DE (native Aetheris app, Settings parity). Additive; nothing changes for browsers,
phones or watches. eDEX-DE builds against this contract; until it is deployed eDEX shows "Grant
Owner settings to this desktop on the website" in the owner sections and everything else works.

## 1. The scope

`lib/scopes.ts`

- `SCOPES` gains `"admin"` (after `"phone"`).
- `SENSITIVE` gains `"admin"` (granting needs the passkey, or the password without one, exactly like `exec`).
- Never in `DEFAULT_SCOPES`.
- `SCOPE_TEXT.admin = "Owner settings from this device: devices and pairing, guests, groups, agent tokens and the audit log (eDEX-DE's Aetheris app). Signing-in changes (passkeys, password, authenticator) stay on the website."`

## 2. Auth helper

`lib/auth.ts`

```ts
/** The owner in a browser, or a paired device holding the `admin` scope. */
export async function requireAdmin(req: Request): Promise<Caller | NextResponse> {
  const c = await requireCaller(req);
  if (isResponse(c)) return c;
  return requireScope(c, "admin") ?? c;
}
```

`lib/fresh.ts`: `requireFresh(req?: Request)` passes (returns null) when the request carries a
Bearer token of a device with `admin` (the grant itself was passkey-confirmed). Browsers unchanged.

## 3. Routes switched from `requireOwner()` to `requireAdmin(req)`

| route | methods | note |
|---|---|---|
| `/api/devices` | GET, POST | all actions. `scopes` adding a SENSITIVE scope from a device caller keeps returning `403 {reauth:true}` (no passkey on a device), so a device can never widen any device's scopes, its own included. Removing scopes, `revoke`, `expiry`, `pair` work. |
| `/api/groups` | GET, POST | all actions |
| `/api/guests` | GET, POST | all actions (fresh check passes for admin devices, see 2) |
| `/api/audit` | GET | JSON and CSV |

Audit entries made by a device get `actor: "device:<id>"` (or the detail suffixed ` (via <device name>)`).

Proxy (`proxy.ts`): add `/api/devices`, `/api/groups`, `/api/guests`, `/api/audit`, `/api/owner/` to
`TOKEN_PREFIXES` so a Bearer token reaches the handler (handlers do the checks).

## 4. Group rooms in the thread list for devices that ask

`/api/a/threads` GET: today `withRooms` runs only for `caller.kind === "browser"`. Also run it when
the query has `rooms=1` and the caller is a device (status scope is already required). Phones don't
send it, so they keep the plain list. Room events/messages (`threads/group:<gid>/…`) already work
for devices.

## 5. One new read-only endpoint: the Settings page's server-side facts

`GET /api/owner/instance` (requireAdmin) →

```json
{
  "url": "https://aetheris.aricummings.com",
  "owner": "Ari",
  "version": "v0.5.31",
  "backend": { "version": "0.4.147", "tts": true, "provider": "kokoro", "discord": true } | null,
  "passkeys": [{ "id": "…", "name": "Passkey", "created_at": 0, "last_used": 0 }],
  "totp": false,
  "recoveryLeft": 0
}
```

(the same values `app/(app)/settings/page.tsx` passes to `<Settings>`; ids only, no secrets).

## 6. Website grant UI

`components/settings/Devices.tsx`: the desktop `SENSITIVE` list gains

```ts
{ scope: "admin", label: "Owner settings", hint: "eDEX-DE's Aetheris app may manage devices and pairing, guests, groups, agent tokens and read the audit log, like this Settings page. Signing-in changes stay here." }
```

Same toggle, same passkey flow as the other grants. `docs/protocol.md` "Devices" lists the scope.

## 7. Tests to add (web)

- device without `admin` → 403 `{scope:"admin"}` on each route in 3 and on `/api/owner/instance`.
- device with `admin` → 200 on GET; can revoke another device; cannot add `exec`/`admin` to any device (403 reauth).
- `/api/a/threads?rooms=1` with a device token includes `group:<gid>` rows; without `rooms=1` it does not.

## What eDEX-DE calls (all exactly as the website)

- `GET/POST /api/devices` (pair a phone/desktop with kind + ttlDays → code, link; revoke; expiry; scope removal)
- `GET/POST /api/groups`, `GET/POST /api/guests` (whole admin state; every action the Guests & groups page has)
- `GET /api/audit?guest=&group=&before=&limit=`
- `GET/PUT /api/settings` (already device-capable)
- `GET /api/owner/instance`
- `GET /api/a/threads?rooms=1` and the existing `/api/a/*` app API
