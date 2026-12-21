# Patches to the vendored libgm (AGPL-3.0; source shipped with every build)

- `vendor/go.mau.fi/mautrix-gmessages/pkg/libgm/client.go`: `AuthData.AuthUser` →
  `X-Goog-AuthUser` header on every request, so a browser session signed in to several Google
  accounts can pair the account whose phone it is (Google Messages' account-based Device
  pairing). Upstream libgm always acts as the first account. `build.sh` re-vendors and applies `patches/*.patch`.
- `vendor/go.mau.fi/mautrix-gmessages/pkg/libgm/gaia_check.go` (new): `Client.GaiaPhoneCount`
  asks Google which phones the account has, without starting a pairing, so the sidecar can check
  the session cookies (and the account) before a pairing attempt.
