# HANDOFF

State of eDEX-DE for the next maintainer or agent session. Updated 2026-12-28.

## Where things are

- **Released:** 4.17.1 (AUR `edex-de`, GitHub release with .deb/.rpm). `master` = the 4.17.1 merge.
  The maintainer's test laptop runs the AUR package (4.17.1).
- **Release process** (stable numbered releases only, no betas): fix → bump the workspace version
  in `Cargo.toml`, `packaging/aur/PKGBUILD` `pkgver`, `CHANGELOG.md`, `packaging/debian/changelog`,
  `packaging/rpm/edex-de.spec` `%changelog` → PR with CI green (cargo test, clippy+fmt, headless
  smoke, makepkg ~11–16 min) → merge → tag `vX.Y.Z` on `master` → the Release workflow (~30 min)
  builds deb/rpm and pushes the AUR → install the AUR package on the test laptop and check
  `edex-de ipc ping`. New installed files must also be listed in the RPM `%files` and
  `packaging/debian/rules`; packaging mistakes there only show up at release time.
- **Tests:** `cargo test --workspace` (579 tests at 4.16.6). The AUR package runs `cargo test` in
  `check()`, so tests must not depend on the build machine.

## Recent work (4.16.1 – 4.17.1)

- Settings: live Services filter, ellipsis for long values, "this computer" wording.
- Wispr Flow: an accidental short tap that Wispr drops clears quietly. Dictation into the SUPER+A
  sidebar and the full Aetheris window is confirmed on the laptop (log
  `typing the transcript into eDEX … overlay=Some(LeftSidebar|AetherisApp)`).
- eDEX Link pairing: a pair the phone left on the relay is dropped; PAIR AGAIN in the PHONE panel,
  the Link app and Settings → Bluetooth → eDEX Link; copyable `edexlink://pair` link; Forget this
  phone in Settings.
- eDEX Link Bluetooth: ~835 sessions/day of ~72 s (from 2026-12-26) stopped after a fresh pairing:
  5 Bluetooth sessions in the 17 h after 4.16.6. Root cause not proven from the laptop side;
  `edex-linkd` now logs `link ended … secs frames_in frames_out cause` for every link.
- Relay: the laptop pings its relay WebSocket every 60 s (the proxy in front of the relay closes
  sockets idle for 90 s; the laptop used to be cut off every ~91 s).

- Aetheris app parity with the website (4.17.0): the server's per-project `status` tag
  {kind, label, detail, tone} in fixed tone colours (ok #6fbf73, info #8dcbfa/#4aa8f5, warn #f2c94c,
  muted #7a7864/#262a22, danger #e5705c; never themed), the website's status-bar counts, and a
  thread-list refetch (debounced 300 ms) on run_state/turn_start/turn_end/worker_state.

## Open (agent-doable)

- **Aetheris parity:** 4.17.1 added sidebar folders, "shared with", Workers-list tags and the
  archived Done / Saved for later split. Compare with the website at >= 1100 px after each web
  release (the browser is the source of truth; the aetheris-app builder owns the web side).
- **Relay pair half-registered since the re-pair (2026-12-28 03:42 UTC):** by design, the eDEX
  Launcher registers a pair on the relay only at its first relay check (no other link, or a big
  file; `checkRelay` in its LinkManager.kt). Until then the laptop re-registers with a backoff up
  to once a minute (4.16.7; it was every 2 s). When the pair becomes active, confirm
  `relay: pair active, waiting for the phone` no longer repeats every ~91 s (the 4.16.6 fix).
- **Flaky test:** `link-daemon/tests/session.rs` `big_file_on_bt_raises_p2p` timed out once (one of
  its 10 s `next_matching` waits) in the v4.17.1 release run while passing on the PR and master
  for the same commit; a rerun passed. Find out whether a message can be lost there before
  raising the timeout.
- **Watcher:** `scripts/edex-watch.sh`, run daily at 09:00 by a systemd user timer on the
  maintainer's workstation (`~/.config/systemd/user/edex-watch.{service,timer}`, script copied to
  `~/.local/bin/edex-watch`, `EDEX_WATCH_HOST` set in the service). It checks that the laptop runs
  the AUR version, the edex-linkd Bluetooth session count (attention above 50/day), and CI on
  `master`. Reports in `~/.cache/edex-watch/latest.txt`; a failed `edex-watch.service` means
  attention. The first run flagged 79 sessions only because its 24 h window still covered the
  hours before the re-pair.

## Owner-only

- Optional: dictate once with Wispr into the SUPER+A sidebar on the laptop to confirm it yourself
  (agent test on 2026-12-25 passed; the full Aetheris window was confirmed by the owner 2026-12-26).
- When the phone is away from the laptop's Wi-Fi and Bluetooth, check that eDEX Link still connects
  (relay fallback, see above).
