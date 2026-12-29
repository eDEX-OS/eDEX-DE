# Changelog

## 4.17.1 — 2026-12-28

* **Aetheris app, closer to the website:** projects are grouped in your sidebar folders (as on the
  website), projects shared with a guest say so ("shared with Andrew"), the status tag sits above
  what the project is doing, the inspector's Workers list shows each project's tag (working
  first), and the archived section is split into "Done" and "Saved for later".

## 4.17.0 — 2026-12-28

* **Aetheris app, like the website:** each project shows the server's status tag (working,
  between turns, awaiting approval, scheduled, blocked, alert, archived, …) in the web app's
  fixed colours: green, blue, yellow, red and grey mean the same in every look (only the
  background and accent follow the theme). The dot before a project blinks while it works, and
  the inspector shows what the tag means.
* The status bar counts projects the way the website does: "live · 10 working · 5 between turns ·
  8 blocked · 3 alert", then questions, the last event and weekly usage.
* Tags update live: the project list is refetched within a fraction of a second when a project's
  run, turn or worker changes (it waited for a "threads changed" event before).

## 4.16.7 — 2026-12-28

* **eDEX Link relay:** after a new pairing, until the phone first uses the relay, the laptop asks
  the relay whether the pair is ready once a minute instead of every 2 seconds.

## 4.16.6 — 2026-12-27

* **eDEX Link relay:** the laptop's relay connection no longer drops and reconnects every 90
  seconds while the phone is away: it pings every 60 s, inside the proxy's idle timeout (it
  pinged every 270 s), so the phone finds the laptop on the relay right away.

## 4.16.5 — 2026-12-27

* **eDEX Link diagnostics:** every link that ends logs how long it lasted, how many frames went
  each way and why it ended (the phone closed it, a read or write failed, or the laptop closed
  it), so short Bluetooth sessions can be told apart from the laptop's log alone.

## 4.16.4 — 2026-12-27

* **eDEX Link pairing:**
  * A phone that unpaired (or was reset) while away from the laptop is now forgotten on the
    laptop too, once the relay shows the phone left the pair, so a fresh pairing is offered
    instead of a phone that stays "paired" forever.
  * Pairing again is always possible: PAIR AGAIN in the PHONE panel and the Link app, and Pair
    in Settings → Bluetooth → eDEX Link, even while a phone is listed as paired (the new pairing
    replaces it).
  * The pairing offer shows its `edexlink://pair` link as text under the QR code, with COPY
    PAIRING LINK (also in Settings), for a phone that can't scan the screen.
  * Settings → Bluetooth → eDEX Link has Forget this phone (UNPAIR), like the PHONE panel.

## 4.16.3 — 2026-12-27

* **Wispr Flow:** an accidental Caps Lock tap that Wispr drops without a trace no longer shows
  "writing…" for 20 seconds followed by "Wispr didn't finish this dictation"; the bubble clears
  quietly after a few seconds, like other accidental taps.

## 4.16.2 — 2026-12-26

* **Settings → About:** a long value (like the GPU name) ends in "…" instead of being cut off
  mid-word at the edge of the panel; the same applies to every read-only value in Settings.
* Desktops are no longer called "this laptop" in Settings → Bluetooth and in eDEX Link pairing.

## 4.16.1 — 2026-12-26

* **Settings → Services:** the filter narrows the unit list as you type, as its "type to filter"
  hint says (it used to wait for Enter).

## 4.16.0 — 2026-12-26

* **eDEX Link 1.2** (needs the eDEX Launcher with Link 1.2 on the phone):
  * The link keeps its keepalive in step with the phone (longer on Bluetooth or with the screen
    off), and big files can go over Wi-Fi Direct or the phone's hotspot.
  * **Bluetooth Low Energy:** the laptop finds the phone faster and stays connected over
    Bluetooth with less battery use.
  * **Texts:** one inbox from Google Messages or the phone's own SMS, cached on the laptop, with
    photos, older messages as you scroll, and fewer false "disconnected" states.
  * **Link app and bar:** a Link mark in the bar, Link app panes for devices, calls, transfers and
    texts, "Send to phone" in the file menus, inline replies in phone notifications, phone app
    icons on toasts, phone media in the MEDIA panel, and a new eDEX Link section in Settings.
  * Faster fallback to the relay on laptops with Docker or virtual machines (their network
    addresses are no longer offered to the phone), and control actions no longer wait behind
    file transfers on the relay.

## 4.15.3 — 2026-12-25

* **Notifications show images:** the sender's picture or app icon appears beside the text on the
  pop-up and in the notification history.
* **Join a hidden Wi-Fi network** from Settings → Network: type its name and password and press
  JOIN (the password never appears on the command line or in error messages).
* **Safer updates:** updating eDEX from Settings no longer refreshes the package databases while
  installing only eDEX (an Arch partial upgrade that could break the system); if newer system
  packages are needed the tab says to update the whole system first. The Update button no longer
  sticks when the new version can't be read.
* **Texts (eDEX Link):** a new text notifies once, not again when it's delivered, read on the
  phone or the link reconnects; texts show as disconnected when Google rejects the session or
  you sign out; switching conversations quickly no longer shows one conversation's messages under
  another; sending to a number Google can't find says so.
* **eDEX Link:** when the Link service stops or restarts, the PHONE panel drops the old pairing QR
  code, battery and texts state; a file transfer cancelled on the phone no longer shows "sending
  the file…" forever.
* **Login screen:** the panel fits its user list (LOG IN no longer hangs below it), no longer slides
  under the power buttons on small or high-scale screens, and long names end in "…".
* **Aetheris Settings:** OLDER clicked twice, or a filter change while rows load, no longer repeats
  or mixes audit rows; switching Owner settings off for this desktop, or unpairing this desktop,
  asks first and explains what happens.
* **Desktop bar:** a long window title no longer pushes the clock off the screen; with the bar at
  the bottom, clicking another bar item while a popover is open opens it.
* **Classic layout:** network speeds show the right unit and scale (KiB/s, MiB/s, GiB/s); long
  process names no longer overlap the CPU% column; the on-screen keyboard's labels match what
  Caps Lock and Shift actually type.
* **Debian/Ubuntu and Fedora:** `sudo`-group admins show as admin in Settings → Users; the Fedora
  RPM runs Tor as `toranon` and the login screen as `greetd`; python3 is listed as optional for
  the eDEX Link Google sign-in window.

## 4.15.2 — 2026-12-25

* **eDEX Link relay keepalive:** the laptop stays connected to the relay while no phone is around
  (no more reconnecting every 90 seconds), follows the phone's own keepalive interval instead of
  waking an idle phone with extra pings, and the relay closes dead or silent connections and a
  replaced connection when the phone reconnects. Lower relay memory use with slow devices.
* **Security:** connecting to Wi-Fi no longer exposes the password to other users through the
  process list.
* **Terminal:** text after CJK characters or emoji no longer shifts right and the cursor covers the
  whole wide character; middle/right-button drags in vim/tmux report the right button; apps using
  UTF-8 mouse mode get correct clicks past column 95; an app reading the clipboard (OSC 52) gets the
  answer itself instead of it being pasted into the focused Aetheris or Notes panel.
* **Reliability:** saving config.toml with a syntax error keeps the running settings until it's
  fixed; eDEX no longer spins a CPU core after Hyprland's event socket closes and reconnects to it;
  a program that connects to the IPC socket and sends nothing no longer freezes the desktop;
  logging out no longer loses the last minute of launcher history or unsaved notes, and no longer
  leaves eDEX/Hyprland variables behind for the next desktop session; huge or very stretched SVG
  images no longer crash the desktop.
* **Battery:** plugged in but held below full by a charge limit now shows as plugged in.
* **Notifications:** apps are told when their notification is pushed off screen or held back by
  Do Not Disturb, so they don't wait forever; deleting a live notification tells the app;
  clicking a notification selects that one even when another has the same id.
* **Settings:** fingerprint enrolment gives up after 60 seconds without a touch and no longer
  freezes other settings; a Bluetooth pairing cancelled on the other device disappears at once;
  VPN autoconnect, VPN off and server switching act on the exact tunnel even when names repeat;
  Input shows a multi-layout keyboard setting (e.g. "custom: us,de") instead of the first entry;
  switching look presets on battery no longer saves a custom preset with effects turned off.
* **Desktop:** media controls dim buttons the player doesn't support; the overview shows windows
  from other monitors in their real place; the look gallery and overview fit short screens;
  scrolling over a bar popover no longer changes the calendar month; centred multi-line text
  aligns every line; the files panel scrolls to the last entries and keeps the selection on
  screen; notes are no longer wiped when notes.md is unreadable; dropping files twice quickly no
  longer loses the first drop.
* **Other:** Brave and the new-tab page no longer stay on the previous theme after quick theme
  changes; Qt/GTK theming no longer overwrites your own non-UTF-8 config files; a failed update
  check is retried after 10 minutes; apps started from a folder with spaces log under their own
  name; `edex-de ipc` rejects extra words after a command; Aetheris groups that are each other's
  parent stay visible; closed windows no longer pile up in the urgent list.
* **Debian/Ubuntu:** admins in the `sudo` group can switch Tor modes without a password prompt;
  eDEX's Tor service runs as `debian-tor`; the greeter uses Debian's `_greetd` user.

## 4.15.1 — 2026-12-25

* **Terminal:** the mouse wheel and Shift+PageUp scroll in the right direction (including in less,
  man and mouse-aware apps); dragging a selection leftwards or upwards includes both end
  characters; Shift+drag selects text in vim, tmux and other mouse-aware apps; a clipboard read
  from a background tab no longer types your clipboard into the active tab; coloured or underlined
  CJK characters and emoji are coloured across their full width; bold text uses the bright colours
  set by shell colour themes (OSC 4).
* **Aetheris:** a question's notification goes away once it is answered anywhere; an answered
  question no longer shows as open again after loading older messages; pairing again (or with
  another instance) starts clean; approval cards close when the desktop is unpaired; keys no longer
  reach the hidden message box while a Stop confirmation is open; End jumps to the newest message;
  long project names no longer run over the header buttons; pairing links with a stray '%' are
  read correctly.
* **Keyboard:** Ctrl, Shift, Alt and SUPER no longer stay stuck on in eDEX (or turn the next click
  into a Ctrl/Shift-click) after switching to another window; a key held while closing an overlay
  no longer stays lit on the on-screen keyboard; the keyboard layout indicator no longer shows ERR
  after a Wispr Flow paste.
* **Settings:** Display APPLY uses the monitor's real scale, position and rotation and keeps the
  saved mode; an invalid monitor position or accent colour is refused instead of breaking the
  Hyprland config or crashing eDEX; MOVE UP works after removing the last System panel section;
  REMOVE right after saving a shortcut removes the new keys; the volume slider goes up to 150% and
  volume keys no longer pull a louder volume down to 100%; a typo in config.toml or a custom look
  preset only resets that one setting instead of every setting.
* **Battery and hardware:** laptops with two batteries show their combined charge and batteries not
  named BAT0/BAT1 are found; eDEX no longer wakes a sleeping hybrid-laptop graphics card to read its
  stats (saves battery); USB drives show how full they are; a missing configured font really falls
  back to monospace.
* **Network and privacy:** a failed Wi-Fi connection no longer shows the password in the error;
  WireGuard tunnels sharing a name show their public key; Tailscale exit nodes with spaces or
  capitals in their names can be selected; the Privacy panel no longer claims encrypted DNS when
  only systemd-resolved is running.
* **Notifications and media:** text containing '<' (like "a < b" or "<3") keeps its full body;
  numeric character codes (&#39;) display correctly; notifications that ask to stay (media
  controls) remain after you click a button; buttons always show readable labels; media controls
  no longer disappear when an idle browser sits next to a paused player; a bogus playback rate can
  no longer crash the bar; the progress bar starts at 0:00 on a new track.
* **Launcher:** typing after opening it from the overview or the emoji/clipboard shortcut adds to
  the search instead of going in front of it; pasting a search selects the best match; "Run in the
  terminal" opens a new tab when no shell is running.
* **Hyprland:** window tabs keep updating while an older X11/Wine app with a non-UTF-8 title is
  open, and follow the right workspace after a workspace moves to another monitor.
* **eDEX Link:** files from the phone no longer stall when the connection switches mid-transfer
  (Bluetooth to Wi-Fi); long non-Latin file names are shortened instead of rejected; a file that
  can't be moved into Downloads is reported as failed; received-file temp names are hardened
  against malformed data.
* **`edex-de ipc help`** lists every command, target and exit status; `edex-de ipc` finds the shell
  even when XDG_RUNTIME_DIR is set but empty; docs/ipc.md covers every command.
* **Packages:** the .deb and .rpm now include Tor modes, eDEX Link texts pairing and the stock
  Hyprland config like the AUR package; installing the .deb no longer starts eDEX's Tor service,
  the Brave policy watcher or eDEX Link on its own; xdg-utils is a dependency.

## 4.15.0 — 2026-12-25

* **Wispr Flow dictation works in the Aetheris window and the SUPER+A sidebar.** The transcript
  lands in the visible message box (eDEX types it itself; Wispr's own paste can't reach eDEX's
  overlays). Where an open overlay has no text field, it goes to the clipboard with a notice.
* **Aetheris owner controls, as in the web app:** Stop Aetheris, Resume (with an "on hold" banner),
  Stop all agents (asks first), a per-project **Stop agent**, and "N messages waiting · Read now"
  above the composer. Hidden when the Aetheris instance doesn't offer them yet.
* **Resizable Aetheris panels:** drag the edges of the thread list and the inspector; double-click
  an edge to reset it. The widths are remembered.
* Aetheris: clicking in the message box puts the caret where you clicked; wide characters (CJK,
  emoji) no longer throw the caret off; "Show in transcript" scrolls to the right step; new
  conversations show as unread; the chat reloads cleanly after a long disconnect; unpairing fully
  forgets the old instance; tool output no longer goes missing when scrolling back through long
  turns, and one unreadable event no longer blanks a whole thread.
* Text boxes: Home/End in Notes and the Aetheris composer move within the current line
  (Ctrl+Home/End for the whole text).
* Terminal: mouse clicks past column 95 work in apps using old-style mouse reports; selecting wide
  characters highlights them fully; a crafted paste can no longer end bracketed paste early and
  run as typed commands.
* Notifications: updating notifications (progress, now playing) no longer flood the history;
  eDEX's own notifications no longer replace each other; deleting one history entry no longer
  deletes others; long button labels stay inside the notification; the last one slides away
  smoothly; odd album-art file names no longer crash the shell.
* Tray icons from apps that start slowly now appear, re-created icons update, and withdrawn ones
  disappear.
* Launcher: hiding an app with your own .desktop copy hides it; app names use the right
  translation for your language and region; Wine shortcuts with Windows paths launch; uninstalled
  apps no longer push recent ones off the list.
* Settings: sliders stay on their step and show the right decimals (1.25x); Page Down stops at the
  end of the page; saving a full name in Users saves the right account's name; Audio greys out
  volume and mute when PipeWire isn't running; the Services filter keeps a valid highlight; the
  Privacy VPN row says it covers WireGuard and OpenVPN; shortcuts typed in lower case
  (ctrl+shift+tab) work; a line break in keyboard options can't break the Hyprland config.
* System: the connected Wi-Fi network shows DISCONNECT even when a stronger access point of the
  same network is nearby; audio devices keep their full names (two HDMI outputs are told apart);
  fingerprint enrolment no longer hangs.
* Hyprland: window and workspace events split across reads are no longer lost under bursts; named
  workspaces stay on the workspace strip.
* `edex-de ipc`: `hide notifications` closes what `show` opened; failed actions report an error; a
  script that never reads the reply can no longer freeze the desktop. The updater treats 4.15 and
  4.15.0 as the same version.
* Login screen: logging in starts your session once and exits cleanly; X11 sessions start the
  chosen desktop; session commands with quotes work.
* eDEX Link: large transfers over the relay no longer break the connection; a phone changing
  networks keeps its relay session; relay pairing survives brief drops; confirming a pairing after
  the phone gave up no longer replaces your paired phone.
* Dragging some files no longer crashes the desktop on scaled displays; unplugging a monitor no
  longer leaves a stray overlay on another screen; network speed no longer counts loopback traffic.

## 4.14.1 — 2026-12-25

* The full Aetheris window opens like the website's workspace, with the thread list (rail) and the
  inspector shown; 4.14.0 started with both folded away.

## 4.14.0 — 2026-12-25

* **The Aetheris app is the Aetheris web app, natively.** The sidebar (SUPER+A), the classic panel
  tab and the full window now have the website's structure, drawn with the eDEX theme:
  * **Threads as the website lists them:** Aetheris first, the projects, then **Groups** as a tree:
    each group's agents nested under it (subgroups inside their parent), every agent shown once,
    under its deepest group (Andrew Aetheris sits under Groups → Andrew). Archived threads fold
    away; groups fold with a click. Unread dots, open questions, "now/3m/1h" times and the
    worker's live status line on every row. **Jump to…** (Ctrl+K) filters threads by name.
  * **Conversations like the website:** each finished turn is one line ("Thought for 12 s, ran 3
    tool calls · 05:50 PM") that expands into its tool calls (`Bash(cargo test)` with the first
    output lines) and thinking; the running turn shows the spinner ("✳ Pondering… (15 s · 3 steps ·
    Aetheris)") with the live thinking behind a click, questions with their options, notices,
    "Seen", and your message at once while it sends. Older history loads as you scroll up.
  * **Wide window = the website's desktop workspace:** the rail, the transcript, and an
    inspector with the worker's facts and controls (interrupt, pause/resume, archive, stop), open
    questions, images, and a selected tool call's full input and output (copy), plus a status bar
    (live, running/background/idle counts, questions, last event, weekly usage with its panel).
    Narrow places get the website's phone layout: list, conversation with a back arrow, Settings.
  * **Project threads:** the composer writes to the worker or, with one click, to Aetheris about it.
* **Settings inside the app (⚙):** the website's Settings: the app switches (voice replies,
  dictation, thinking, notifications), Devices (pair a phone or desktop with a code and expiry,
  online state, scopes and grants, unpair), Guests & groups (groups, agents, parent group, default
  agent, rules, sync; guests, invite links, agent tokens), Permissions, the audit log, signing in,
  this instance, and this desktop's own options. The owner pages need the new "Owner settings"
  grant for this desktop on the website (Settings → Devices); until the web app has it, they say so.
* **Wispr Flow dictation** lands in the visible Aetheris message box in every layout (sidebar,
  classic panel, full window), bringing the conversation on screen if the list was showing; where
  no field can take it, the text goes to the clipboard and the bubble says so.

## 4.13.1 — 2026-12-21

* **Bluetooth pairing works from the phone.** eDEX now runs a Bluetooth pairing agent: when a
  phone or headset pairs, the code shows on screen (a notification and Settings → Bluetooth) to
  confirm, and the device is trusted afterwards, so audio and hands-free connect without BlueZ's
  "Authentication attempt without agent". Pairing from the laptop uses the same confirmation.
* **Make discoverable** in Settings → Bluetooth makes the laptop visible and pairable for three
  minutes, with a countdown and a STOP button. The page lists paired devices (connect,
  disconnect, forget) and nearby ones (pair) separately.
* **eDEX Link:** the paired phone becomes a trusted Bluetooth device the first time its eDEX Link
  Bluetooth connection authenticates, and pairing offers now carry the laptop's Bluetooth
  address (`bt=`), so the phone can use Bluetooth right after pairing.
* **eDEX Link texts:** a text sent from the laptop showed up once per status update (sending,
  sent, delivered). Messages are now kept once per message id; only one text was ever sent.

## 4.13.0 — 2026-12-21

* **eDEX Link: your phone on the desktop.** Pair an Android phone running the eDEX Launcher (0.2.0
  or newer) and the laptop shows its battery, notifications and media, takes its clipboard,
  receives and sends files, and rings it ("find my phone"); the phone can ring the laptop too.
  * Turn it on in **Settings → Bluetooth → eDEX Link**. That starts the `edex-linkd` user service;
    turning it off stops it.
  * **PHONE side panel** (status, QR pairing, ring, send clipboard, drop a file to send) and the
    full **Link app** (SUPER+SHIFT+P, `edex-de ipc show link`, or "eDEX Link" in the app menu).
  * The link picks the best path by itself and switches without dropping anything: local network,
    then Bluetooth, then Tailscale, then an end-to-end encrypted relay
    (`wss://link-relay.aricummings.com/v1`, it only forwards ciphertext). Pairing pins both
    devices' keys; nothing else can join.
  * Local network on any network: the laptop advertises itself over mDNS on every interface
    (`_edexlink._tcp`, through Avahi) and sends the phone its current addresses whenever they
    change, so a new Wi-Fi, hotspot or subnet needs no new pairing.
  * `edex-link` command line: `status`, `pair [--ttl SECONDS]`, `unpair`, `ring`, `clip TEXT`,
    `send-file PATH`, `events`.
* **Texts through Google Messages** are built in but not offered yet: Google currently refuses the
  account pairing step (attestation). They arrive in a point release once pairing works. The
  helper (`/usr/lib/edex-de/edex-link-gm`, AGPL-3.0, built from mautrix-gmessages' libgm) and the
  Google sign-in window are installed already.
* Packaging: new optional dependencies `webkit2gtk-4.1` and `python-gobject` (Google sign-in
  window), `avahi` (LAN discovery) and `bluez` (Bluetooth link).

## 4.12.4 — 2026-12-21

* **Aetheris knows where you're writing from.** Messages carry the protocol's `surface`:
  `desktop-sidebar` from the chat sidebar and the classic side panel, `desktop-app` from the full
  Aetheris app, `launcher-search` from the launcher's question. An older server that rejects the
  field gets the message again without it.
* **eDEX Link groundwork** (not switched on yet; the phone side ships with the eDEX Launcher): the
  frozen wire protocol (`docs/link/PROTOCOL.md` v1.1), the `link-proto`, `link-net`, `link-daemon`
  (`edex-linkd`, `edex-link`) and `link-relay` crates, and the relay's container image, published
  as `ghcr.io/edex-os/edex-link-relay` from release tags. Nothing new is installed or started.

## 4.12.3 — 2026-12-20

* **Wispr Flow dictation into the Aetheris app.** The full Aetheris app's composer never received
  the dictated text (its overlay had no paste route), while the bubble still said "typed". The
  app and the sidebar chat now share the paste route.
* The Wispr bubble only says "typed" when an eDEX text field took the text; otherwise the text is
  put on the clipboard and the bubble says so.

## 4.12.2 — 2026-12-20

* The keyboard layout indicator no longer shows ERR after Wispr Flow pastes: virtual keyboards
  (wtype, ydotool) bring their own one-off keymap, which Hyprland reports as "error"; eDEX now
  ignores layout changes from virtual keyboards.

## 4.12.1 — 2026-12-20

* **Super + Left Alt no longer opens the launcher.** Hyprland's release bind for a tap of Super
  still fired after Super was combined with another modifier, so switching the theme pair also
  opened the launcher. The tap now goes through `edex-de ipc action launcher-tap`, which eDEX
  ignores right after any other shortcut reached it. A clean tap of Super still opens the
  launcher; Super+number and the other combinations never did.
* **Wispr Flow dictation lands in the eDEX terminal.** Wispr marks a dictation `processing` before
  `formatted`; 4.12.0 took `processing` as the end, so the bubble said "no text" and the terminal
  got Wispr's `^V`. Only `formatted`, `no_audio` and `dismissed` end a dictation now.

## 4.12.0 — 2026-12-20

* **Wispr Flow runs stock.** eDEX no longer captures Caps Lock or drives Wispr over D-Bus: Wispr
  keeps its own hotkey (Caps Lock or Ctrl+Space), recording and pasting, exactly as its Linux
  install expects. eDEX's own Caps Lock binding was what stopped Wispr's hotkey: Wispr leaves Caps
  Lock alone when something else binds it.
* **The bubble follows Wispr's real state.** Listening comes from Wispr's `Dictating` property
  (followed through its D-Bus signal), "transcribing" lasts until Wispr stores the transcript, and
  every dictation ends visibly: typed, pasted into an app, "nothing heard", "cancelled", or an
  error if Wispr never finishes (after 20 s). Every outcome times out, and accidental taps show
  nothing. Each step is logged (`wispr:` in the eDEX log) with the dictation it belongs to.
* **Dictation into the eDEX terminal.** Wispr pastes with Ctrl+V, which a terminal passes to the
  shell as `^V`, so nothing landed. While a dictation is being transcribed eDEX swallows that
  chord and types the dictation's own transcript, once. Nothing is typed outside that window, so
  a stale or late result can never appear later.
* **Caps Lock never latches** when Wispr uses it as push-to-talk (Hyprland keeps the lock per
  keyboard, so Wispr can't undo it): eDEX gives Hyprland a keymap where Caps Lock still sends its
  key but has no lock. Settings → Input → Wispr Flow.
* `wtype` is now a dependency: Wispr needs it to paste on Hyprland.

## 4.11.2 — 2026-12-20

* **Wispr Flow dictation lands in eDEX.** Wispr runs under XWayland and pastes with X11 input,
  which can't reach Wayland windows, so dictating into the eDEX terminal typed nothing. eDEX now
  types the finished text itself when it has the keyboard (the terminal gets it as a paste, so
  nothing runs by itself; the chat composer, notes and launcher take it too). With a Wayland app
  focused the text is put on the clipboard.
* The bubble no longer closes the moment dictation stops: it waits for Wispr's transcript (Wispr
  stores an empty entry first and fills it in).

## 4.11.1 — 2026-12-20

* Packaging: the Hyprland config tests no longer depend on whether Wispr Flow is installed on the
  build machine (4.11.0 failed `check()` when building from the AUR on a machine with Wispr).

## 4.11.0 — 2026-12-20

* **Aetheris notifications follow you.** While you are using another Aetheris client (the web
  app, the phone or the watch), eDEX holds its own Aetheris toasts: they still land in the
  notification history, just without popping up. eDEX learns this from each presence heartbeat
  reply and from the device channel's `presence` events; when its last answer is older than
  20 s it asks the server (`GET /api/device/presence`) before showing a toast. An unreachable
  server or an unreadable answer shows the toast, as before.
* The heartbeat itself is unchanged (`{"client": "edex", "active": …}` while the chat is in use).
* `aetheris-client` reads the new presence fields leniently (`hold`, `held_until`, `active[]`)
  and parses the channel's `presence` event.

## 4.10.0 — 2026-12-20

* **Wispr Flow, driven by eDEX.** With Wispr Flow installed, Caps Lock controls dictation: a
  double tap starts and stops hands-free dictation (or a single tap; Settings → Input → Wispr
  Flow), and holding it dictates while held. eDEX talks to Wispr over its D-Bus interface
  (`ai.wispr.Flow.Dictation`: Start, Stop, Toggle, `Dictating`), so it works on Hyprland where
  Wispr's own hotkey helper doesn't, and starts Wispr when it isn't running.
  - eDEX shows its own bubble: a breathing dot and the seconds while listening, "writing…"
    while Wispr transcribes, then the text it typed (read from Wispr's history, needs
    `sqlite3`).
  - Wispr's floating box is kept invisible and unfocusable (a Hyprland window rule).
  - Caps Lock becomes a plain key while the control is on (`caps:none`, bound by keycode), so
    capitals and the LED never get stuck.

## 4.9.2 — 2026-12-20

* **Darker, calmer eDEX.** Translucent fills, glows, backdrops and highlights now blend the way
  a browser does (gamma space) instead of in linear light, where a 10 % tint read as a bright
  slab and every glow was stronger than designed. Every theme becomes softer; dark themes stay
  dark. Text uses the matching colour mode.
* **Navy Deep, darker.** A deep navy-black background and surfaces, calm grey-blue text and one
  restrained blue, in the family of the Aetheris site, still with eDEX's fonts, frames and
  layout. Other themes are unchanged and still available in Settings → Look.
* **Look changes queued for the next start.** `~/.config/edex-de/pending-look` (`theme = …`,
  `accent = …`) is applied once when eDEX starts, for themes that arrive with an update.

## 4.9.1 — 2026-12-20

* **New themes apply without a restart.** Themes were read only when eDEX started, so a theme
  that an update had just installed (Navy Deep) fell back to the default look when chosen;
  eDEX now reads the theme folders again when the chosen theme is unknown.

## 4.9.0 — 2026-12-20

* **The Aetheris app, built into eDEX.** A full window (SUPER+SHIFT+A, "Aetheris" in the
  launcher, or `edex-de ipc show aetheris`) next to the side panels, laid out like the Aetheris
  web app and drawn in the eDEX theme:
  - left: the main conversation and every project with its worker state (RUNNING, WAITING,
    SUSPENDED…), what it is doing, and a "?" when it has an open question; the weekly usage
    and a live/offline mark;
  - middle: the open conversation with the full composer (screenshots, region, window,
    clipboard, dictation, send / stop);
  - right: live activity of the running turn (every tool step, the thinking line), the last
    turn's details, and the workers that are busy.
  It talks to your instance directly, like the panels; typing goes straight to the message
  box, Escape closes it, and while it is open eDEX counts the chat as in use (no toasts,
  phone pushes held).
* **Calmer tints.** Chat bubbles and highlights are opaque tints mixed in sRGB; translucent
  fills were blended in linear light, so a "10 %" accent tint read as a bright slab.

## 4.8.4 — 2026-12-20

* **Navy Deep theme.** Navy's hues, darker and lower in contrast: a deeper background, softer
  text and a calmer cyan (pick it in Settings → Look → Colour theme; with an accent override
  set, use a muted one such as #2aa3c2).
* **Quieter Aetheris chat.** Message bubbles are a lighter tint over the panel, so the text
  carries the contrast instead of bright slabs.

## 4.8.3 — 2026-12-19

* **Phone pushes stay held while you work next to the chat.** The presence heartbeat counted
  you as present only after input on eDEX itself, so reading the Aetheris chat while typing in
  a browser beside it let phone pushes through again after five minutes. eDEX now asks the
  compositor (ext-idle-notify) whether there was any input to any app in the last five
  minutes; without that protocol it falls back to input on eDEX.
* **Connecting and disconnecting saved networks with the same name.** Wi-Fi and VPN actions
  addressed profiles by name, and with two profiles of the same name (a network saved twice)
  DISCONNECT picked the inactive one ("not an active connection"). They now use the profile's
  UUID.

## 4.8.2 — 2026-12-19

* **No grip bars on the panel edges.** The small bright bars on either side of the terminal
  are gone; the edges still drag (the cursor shows where).
* **Choice buttons fit their labels.** Their width was estimated from the terminal font's
  character width, smaller than the UI font's, so longer labels were cut ("transpare…").
* **Tor, switched off, no longer reads like an error** when the system's own tor service is
  running: the status says "off" and a note explains that service is separate, instead of a
  control-cookie "permission denied" message.

## 4.8.1 — 2026-12-19

* **System panel keeps its layout.** Sections are kept in order until one doesn't fit, and
  only sections at the bottom are left out; the bottom section no longer flips between
  PROCESSES and STORAGE when the panel height changes by a pixel. PROCESSES always lists at
  least three processes and grows into the room left (it showed one).
* **STORAGE lists every drive.** One row per physical drive, with its main filesystem (btrfs
  subvolumes and other mounts of the same filesystem count once), and drives with nothing
  mounted shown dimmed with their size ("nvme1n1 KINGSTON (not mounted)  1.9 TB").
* **Add, remove, reorder sections from the panel.** Right click a section header: ▲ ▼ move it,
  + adds a hidden section below it, ✕ removes it, ⚙ opens Settings → Look → System panel
  (which lists every section with REMOVE, MOVE UP / DOWN, and the hidden ones to ADD).
* **Integrated GPU memory** counts the shared system memory it uses (MEM), not only the
  512 MiB carve-out that is always nearly full and drew a permanently red bar.
* **NVMe temperatures** show each drive's Composite reading as "NVMe <maker>"; the extra
  controller sensors, which run hot by design (80 °C+), are left out.
* GPU and storage figures are no longer cut off by their meters (widths are measured).
* **No stuck bright bar while resizing a panel.** The grabbed resize handle stays where the
  drag began (that keeps the drag smooth) but kept drawing its grip there; the canvas draws
  the grip at the live edge, so the handle now hides its own while dragged.
* **No stray band in the Aetheris message box.** The hover highlight stayed where the box was
  before it grew upward as you typed; highlights now follow each frame's layout.

## 4.8.0 — 2026-12-19

* **Drag and drop in the file panel.** Drag a file or folder out of the panel into another
  app: a browser upload page, a chat, a file manager (it offers copy or move), a terminal (it
  types the path). Ctrl+click picks several files and Shift+click a range; dragging one of them
  takes them all, and the drag shows the file's icon with a count. Files dragged in from other
  apps land in the folder row under the pointer (it lights up) or in the folder shown; Shift
  while dropping moves instead of copying, and when a name already exists eDEX asks first
  (Replace, Skip existing or Cancel). Files dropped on the eDEX terminal type their quoted
  paths. This is the standard Wayland drag and drop with `text/uri-list` (`file://` URIs), so it
  works with Chromium/Brave, Firefox, GTK and Qt apps.
* Notices that ask something (replace files, update, restart) stay until answered.
* **Open on Aetheris notices from a project thread works.** Thread ids contain a colon
  (`project:edex-de`), and the Open button's action was split on every colon, so for project
  threads it matched nothing and did nothing (main-thread notices worked, which is what the
  earlier test covered). It now opens the SUPER+A panel on that thread.
* **Fewer Aetheris toasts.** Only Aetheris's own messages in the main conversation, questions
  and worker milestone notes notify; a worker's running commentary in a project thread no
  longer toasts every few minutes. None of them toast while a chat is on screen.
* **Tailscale exit node:** the top-bar menu says when no exit nodes are advertised in the
  tailnet (and how to add one) instead of a picker with only "none".
* The Aetheris message box has more room above the button row.
* **Less GPU and power at rest.** The border pulse repainted every shell surface about eight
  times a second, forever (about 40 surface redraws a second at idle). It now pauses after 30
  seconds without input on eDEX, and the terminal cursor stops blinking then; at rest eDEX
  redraws about once a second (clock and monitors), roughly 85% fewer frames. On hybrid laptops
  eDEX no longer opens the NVIDIA driver for its own renderer (it draws on the integrated GPU),
  so it doesn't hold a context on the discrete GPU or show up in nvidia-smi, unless the
  discrete GPU is chosen in Settings → Display. `edex-de ipc state` reports frames per
  surface type.
* **Tailscale UP no longer fails with a wrong "not its operator" error.** After DOWN, Tailscale
  asks for its non-default flags to be repeated and suggests a command that already contains
  `--timeout`; eDEX added its own, Tailscale rejected the doubled flag and printed its usage
  text, and eDEX mistook the `--operator` line in it for a permission problem. The suggested
  flags are now used without the duplicate, the permission hint only appears for a real
  refusal, and a slow relay warm-up (reaching a DERP relay can take most of a minute on some networks)
  shows as "connecting…" instead of an error.
* **Hotkeys tab (Settings → Hotkeys).** Every shortcut in one list: the Hyprland key bindings
  (SUPER+…) and eDEX's own terminal shortcuts (CTRL+SHIFT+C/V/T/W, CTRL+Tab, …). Click one to
  change its keys or action, or REMOVE it (eDEX ones go back to their default). NEW adds your
  own: pick a kind (open a panel, looks & modes, window, command / macro, eDEX terminal), then
  the action. Macros run several steps in order (`run:` a program, `edex:` an eDEX command,
  `wait:` milliseconds). Your shortcuts are written into the Hyprland config and apply at once.
* **SUPER+S opens Settings** (as SUPER+comma did), alongside SUPER+P (Privacy), SUPER+N
  (Notifications), SUPER+A (Aetheris), SUPER+grave (drop-down terminal). The scratchpad moved
  to SUPER+Z.
* **SUPER+Left Alt switches between two looks.** The pair is set in the Hotkeys tab (default:
  classic eDEX and hybrid; your customised version of a look is used when you have one).
* **Updates (Settings → About).** Shows the running and the latest AUR version, checks every
  6 hours when enabled (and says when there is a new one), CHECK NOW, and UPDATE, which runs
  paru (or yay) in an eDEX terminal tab where it can ask for your password. When it is done,
  eDEX offers a restart (RESTART EDEX, or the button on the notice); it never restarts by
  itself, since that closes its terminal tabs.

## 4.7.5 — 2026-12-19

* **Really no laptop toasts while you're in the chat.** Messages Aetheris *delivers* to you
  (notices, answers to worker events, digests: the ones with an urgency) toasted even with the
  chat open, and so did worker milestone notes and questions shown in another thread. Now no
  Aetheris toast appears while any chat is on screen; the message is in the chat.
* **Tor:** turning Tor off in eDEX starts the system's tor.service again when eDEX's Tor had
  stopped it. The top-bar status lines are short (they were cut off); the explanations wrap
  below them.
* **Choices no longer cut their labels short** with a monospace UI font ("ProtonVPN-…" in the
  VPN picker); the VPN status says "connected" (the picker shows which tunnel).

## 4.7.4 — 2026-12-19

* **No double notifications while you're in the chat.** The chat counted as "on screen"
  only when it was a classic side-panel tab, never when opened with SUPER+A (the sidebar, as
  on the laptop). So eDEX never told the server it was in use (phone pushes kept coming) and
  still showed its own toasts. Any visible chat now counts: no toast, sound or badge for the
  shown conversation, and a presence heartbeat every minute holds the phone's pushes while you
  are at the machine (any key, click, wheel or pointer movement in eDEX within 5 minutes).
* **Aetheris chat:** background system inputs (worker events, audits) and the turns answering
  them are hidden (Settings → Aetheris can show them); the mouse wheel scrolls smoothly by a
  small fixed distance instead of a whole message; the message box has a flat border without
  the glow.
* **Tor modes work out of the box from the AUR package.** The Privacy panel's Tor modes called
  `edex-tor-mode`, a helper that only shipped with eDEX-OS, so on a plain Arch install eDEX said
  the helper was missing; and with the distribution's tor, the control cookie
  (`/var/lib/tor/control_auth_cookie`) is only readable by the tor user, so eDEX showed Tor as
  unreachable ("permission denied"). The package now brings:
  - `edex-tor-mode` and `edex-tor-bridges` (run through pkexec; a polkit rule lets wheel users
    switch without a password),
  - eDEX's own Tor instance, `edex-tor.service` (`/usr/share/edex-de/tor/torrc`: SOCKS on
    127.0.0.1:9050, control port 9051, its own data directory), which stops the distribution's
    `tor.service` while an eDEX mode is on (both want port 9050) and leaves its config alone,
  - a control cookie in `/run/edex-tor/` made readable (ACL) for the desktop user who switched
    modes, re-granted whenever Tor restarts, so bootstrap progress and New identity work,
  - `edex-tor-mode.service` to restore the mode at boot (enabled the first time a mode is
    switched on), the transparent-mode firewall template, and `tor`, `nftables` and `acl` as
    dependencies.

* **One Tor switch.** The Privacy panel and the top-bar TOR menu now have a single on/off
  switch. Off means no Tor routing; on starts eDEX's Tor in the chosen mode (socks5 by default,
  which changes nothing system-wide; transparent, the VPN-like mode, asks first). Mode and
  bridges are secondary options below it, with NEW CIRCUIT (rebuild open connections) and NEW
  SESSION (new identity) buttons. The status line says off, starting, connecting N%, connected
  or what is wrong in plain words; a running tor whose control port eDEX can't use (the
  distribution's tor.service, cookie permission denied) is reported instead of failing silently.
* **Simpler top-bar VPN, Tor and Tailscale menus.** Each is an on/off switch with a picker:
  VPN lists the saved tunnels (pick a server, flip it on; picking another while connected moves
  there), Tailscale has its exit node (including none). Creating and importing tunnels stays in
  Privacy settings. The separate WG indicator is merged into VPN, which lights up for any
  WireGuard or NetworkManager tunnel (no longer for Tailscale, which has its own). CAM now sits
  next to MIC.
* **Safer VPN import.** Imported WireGuard and OpenVPN profiles start disconnected with
  autoconnect off (a full-tunnel profile used to connect at once and on every boot); turning
  autoconnect on asks first. A file name longer than Linux's 15-character interface limit
  ("ProtonVPN-Seattle.conf") is kept as the display name and the interface gets a shortened
  one. The tunnel list is sorted by name, so it no longer reorders when a tunnel connects.

## 4.7.3 — 2026-12-19

* **"Open" on Aetheris notifications works.** The buttons of a toast were identified by
  packing the notification id and button number into one number (`id × 8 + button`). Aetheris
  notifications use large ids, the multiplication overflowed, and the click looked up a
  notification that did not exist, so the toast just closed. Buttons are now identified by
  (id, button). Open also takes exactly the SUPER+A path (the left panel on its Aetheris tab)
  instead of a separate one.
* **Smooth, reliable panel resizing.** While dragging a panel edge, the grabbed handle no
  longer moves under the pointer (moving it mid-drag shifted the pointer coordinates and made
  the edge jitter and sometimes stop following); the pointer position is the source of truth,
  the new layout (and the apps' reflow) is applied once per frame, and the handles move to the
  new edge on release. Drags are logged (`panel resize: start/end`).

## 4.7.2 — 2026-12-19

* **Works with Hyprland 0.57.2.** Hyprland 0.57.2 no longer gives special workspaces (such as
  the one minimized windows live on) an id, and eDEX rejected its whole window and workspace
  list, so its view of the windows went stale. That broke several things on the rebuilt laptop:
  - clicking a terminal tab with an app open minimized the app but left an empty middle;
  - clicking back to an app tab focused it on the hidden "minimized" workspace, which Hyprland
    shows dimmed over everything else (the "everything except Prism dims" bug).
  The lists parse again, and app-tab clicks read Hyprland's live state before acting.
* **Dialogs stay dialogs.** Floating windows (settings dialogs, pickers, pop-ups) no longer
  become tabs; modal dialogs float centred over their parent and don't knock it out of
  fullscreen.
* **Exclusive fullscreen.** While an app is fullscreen, the bars that slide in from the top
  edge show "⛶ EXCLUSIVE": click it (or press SUPER+SHIFT+X) and the app owns the whole screen,
  with no top-edge reveal at all, so in-game menus and mouse capture are never disturbed.
  SUPER+SHIFT+X brings the bars back at any time, and leaving fullscreen ends it. Steam/Proton
  games and gamescope start in exclusive mode by themselves. The button only appears while
  something is fullscreen.
* **No Aetheris toasts for the chat you are reading.** When the Aetheris chat is on screen
  (classic side panel with eDEX focused, or the desktop sidebar) replies and questions for that
  conversation only appear in the chat: no toast, sound or unread badge.
* `edex-de ipc action aetheris-test-notify` / `toast-open` post a test Aetheris notification and
  press its Open button the way a click does (used to verify Open end to end).

## 4.7.1 — 2026-12-19

* **Aetheris chat recovers from a network that wasn't ready at login.** The thread list and
  history are fetched once at start; when that ran before the new install's DNS was up
  ("failed to look up address information") the error stayed on screen for good while the
  live stream reconnected by itself. They now retry with a backoff (3 s doubling to 60 s) and
  the status line says "offline: retrying in N s" until they succeed. eDEX uses the system
  resolver (glibc `getaddrinfo`), so nothing bypasses `/etc/resolv.conf` or nsswitch.
* **"Open" on Aetheris notifications works in the classic layout.** It selected the chat tab
  behind a maximised window, so nothing seemed to happen; it now brings the eDEX canvas to the
  front (minimising the windows covering it, like the terminal tabs) and puts the cursor in the
  message box.
* **The classic bars and the panel resize handles work while a window is maximized or
  fullscreen-maximized.** Hyprland stops sending pointer input to background layers then, and
  the classic status bar, top bar (workspace numbers, clock, status icons) and resize handles
  were drawn on the background canvas. They now sit on their own Top-layer surfaces: workspace
  buttons, popovers and dragging the file/system panel edges work with apps open. The handles
  moved fully inside the panels' edges (they straddled the boundary, half under the window).
* **Bars over fullscreen apps: edge reveal.** A truly fullscreen window (games, video, F11)
  covers everything and stays uncovered, like on other desktops; touching the top edge of the
  screen with the pointer slides the bars over it (classic status + top bar and tab strip, or the
  desktop bar), and they hide again 0.7 s after the pointer leaves them (not while a popover or
  menu opened from them is up). Maximized apps (side panels hidden) keep the bars visible and
  clickable all the time.
* **Every status icon opens its popover** in the classic and desktop bars (the laptop was
  still on 4.2.0, before the popovers). The Wi-Fi popover is trimmed to the Wi-Fi switch, the
  network list with connect/disconnect and the password field; saved connections stay on the
  full page. The desktop bar's system monitor opens the system popover, right-click on media the
  media popover.
* **The clock is no longer cut off** at the right edge: bar text widths are measured from the
  UI font instead of the terminal cell width, in the classic top bar, status bar and desktop bar.
* **Readable key bindings** in Settings → Window Manager: every eDEX bind now has a Hyprland
  description ("Close window", "Workspace 3", "Screenshot region to clipboard", …) shown instead
  of Lua's "HL.Dispatcher(exec_cmd) 12".

## 4.7.0 — 2026-12-19

* **Notifications drop down from the bar** (NOTIF item) instead of opening a full window:
  history, clear all and do not disturb in one place. Right-click still toggles DND.
* **Timed do not disturb**: "quiet for 1 hour" and "quiet until 08:00". The button shows
  "DND UNTIL 14:54", the status bar shows DND, and when the time is up notifications come back
  with a short note. Turning DND off (or on) by hand cancels the timer.

## 4.6.0 — 2026-12-19

More drop-downs from the classic status bar:

* **SHOT** → capture: region to the clipboard, region / active window / whole screen to
  `~/Pictures/Screenshots` (also copied to the clipboard, with a notification), start/stop a
  screen recording, open the screenshots folder.
* **CLIP** → the last 12 clipboard entries (text and images); click one to put it back on the
  clipboard, or "Search all" to open the launcher in clipboard mode.
* **The CPU/RAM/GPU readout** → the full System panel (host, per-core CPU, memory, GPUs,
  temperatures, network, storage, processes) as a drop-down.
* **Now playing** in the status bar (▶ title — artist, next to the readout) → album art,
  progress and previous / play-pause / next; middle-click toggles play/pause.
* The desktop bar shows at most 8 tray icons; the rest and idle items go behind a "+N" chip.

## 4.5.0 — 2026-12-19

* **Smooth scrolling** in Settings, Privacy and bar popovers: the wheel glides to the new
  position instead of jumping three lines, and scrolling stops at the end of the page (before,
  it could run past the last row into empty space and needed as many turns back).
* Rows that are half scrolled out are no longer drawn over the window frame and title.
* **Launcher app icons**: applications show their icon from the icon theme (a lettered tile
  while it loads or when there is none), so results are faster to scan.

## 4.4.0 — 2026-12-18

* **Hover feedback everywhere.** Buttons, chips, list rows, tabs, bar items and tray icons get a
  soft accent tint under the pointer that fades in and out (motion system), so it is always
  clear what a click will hit.
* **Album art.** The media widget (desktop sidebar and the classic Media panel tab) shows the
  player's cover art (local files from browsers, http(s) covers from Spotify and others, cached
  under `~/.cache/edex-de/art`) and the elapsed / total time.
* **Live readout in the classic status bar**: CPU load and temperature, RAM, and the busiest GPU
  with its temperature, in the free middle of the bar (turns amber when the CPU runs hot).
* **Quick notes.** A new "Quick notes" panel (classic side panels, "+" menu): a wrapping
  plain-text scratchpad with caret, selection, Up/Down between lines, copy/paste and a
  line/word count, saved by itself a second after you stop typing (and at exit) to
  `~/.local/share/edex-de/notes.md`. Escape gives the keyboard back to the terminal.
* Fix: the BT item in the classic status bar opened the network page instead of Bluetooth.
* Fix: Shift+Enter in the Aetheris message box now really starts a new line (4.1.4 dropped the
  newline).

## 4.3.0 — 2026-12-18

**Bar popovers.** Clicking a bar item now drops down a compact panel under it instead of opening
the full Settings window:

* **Sound**: volume, mute, output and input devices (switch with one click), mic mute.
* **Network**: Wi-Fi on/off, airplane mode, networks with signal bars (▂▄▆█), security and
  CONNECT/DISCONNECT, saved connections with their own CONNECT/DISCONNECT (Docker bridges,
  loopback and tunnel devices are no longer listed).
* **Bluetooth**: power, discovery, devices with battery level and CONNECT/DISCONNECT.
* **Power & battery** (battery and brightness items): battery state and time left, brightness,
  power profile.
* **Tailscale, VPN, Tor, devices** (privacy indicators): the matching Privacy page.
* **Clock**: the calendar (scroll or ‹ › for other months); right-click the clock for the power
  menu.

Each popover has an "All settings ›" link to the full page. Clicking another bar item switches
popovers directly; clicking the same item again or anywhere else closes it. Popovers use the
same controls as Settings, so everything works the same in both places, and they animate with the
rest of the shell.

**System tray in the classic top bar.** StatusNotifierItem/AppIndicator icons (Discord, Steam,
KDE Connect, Nextcloud, …) now show in the classic layout's top bar too, themed from the icon
theme or the app's own pixmap:

* Left click activates the app, middle click is its secondary action, right click opens its
  menu, dropped down under the icon (also in the desktop bar); scrolling over an icon is passed
  to the app (volume for media players, for example), and scrolling now works on the desktop bar
  too (volume, brightness, workspaces).
* Icons that need attention get a warning-coloured underline.
* When icons don't fit (they get at most a third of the free space), the rest go behind a "+N"
  chip that lists every tray item; idle ("passive") items live only in that list, as in Plasma.

## 4.2.0 — 2026-12-18

**Motion.** eDEX now has one motion system (`ui::motion`: three durations, ease-out for things
arriving, ease-in for things leaving) and uses it wherever things used to pop:

* Overlays (Settings, Privacy, launcher, power menu, notifications, cheatsheet, overview,
  tray menus) fade and rise in; sidebars slide in from their edge. Closing fades out quickly
  while the keyboard already goes back to what you were doing.
* Switching a Settings or Privacy page, or a classic side-panel tab, fades the new content in.
* Toasts slide in from the right; when one goes away it slides out and the ones below it move
  up smoothly instead of jumping.
* Frames are driven by the compositor while something moves (with a 25 fps safety net), and
  nothing animates on software rendering.

Also:

* Text that has to fit (chips, buttons, the chat panel) is measured per character class from
  the real UI font, so labels are no longer cut short ("top-ri…") when the configured font is
  missing and a proportional fallback is used.

## 4.1.5 — 2026-12-18

* **Steam starts from eDEX again.** The eDEX session exported `SDL_VIDEODRIVER=wayland`, which
  makes Steam's X11-only client (and many SDL games) exit straight away without a window. The
  variable is no longer set; the session clears a stale value from the systemd user manager at
  login, and the launcher hands apps `wayland,x11` if a session still forces Wayland.
* **Launch failures are visible.** Apps started from the launcher, dock, tray or bar now run
  with the environment of the running Hyprland, their output goes to the journal
  (`journalctl --user -t edex-app-<program>`), and if an app exits with an error within 20
  seconds a toast shows the exit status, its last lines of output and where the full log is
  (with a hint for missing 32-bit drivers). Before, failures were silent.

## 4.1.4 — 2026-12-18

Aetheris chat panel:

* **Messages render Markdown**: bold, italic, `code`, links, headings, bulleted and numbered
  lists (with hanging indents), quotes and code blocks, instead of raw `**` markers.
* **Bubbles fit their text.** Messages are laid out line by line before drawing, so a bubble is
  exactly as tall as its text: no more cut-off last lines, and no bubble drawn over the one
  above it.
* **Spacing**: an 8 px gap between messages and "Thought for …" lines, and comfortable padding
  inside each bubble.
* **Live progress while a turn runs**: the working block shows the latest tool steps
  (`$ cargo test`, `read · file`) and the reply as it streams in, instead of an empty box.
* **The message box wraps** and grows up to four lines, then scrolls with the caret. Enter
  still sends; Shift+Enter starts a new line. Clicking places the caret on the line you click.
* **No phone pushes while you chat at the desk.** While the chat is on screen and you have typed
  or clicked in it within the last 5 minutes, eDEX tells the server every minute
  (`POST /api/device/presence`), and the server holds phone pushes until 3 minutes after the
  last heartbeat. Hiding the chat or going idle sends `active: false` and pushes resume at once.
  Servers without the endpoint are left alone.

## 4.1.3 — 2026-12-18

* **Aetheris chat: the project chips fit the panel.** Chips are sized from the real font width,
  wrap onto up to three rows, and never run past the panel edges; labels that are still too
  long end in "…". The open thread is always visible, and threads that don't fit collapse into
  a "+N" chip that opens the next one.
* The status line under the chips stays inside the panel margins; when the connection status
  and the usage figures don't fit on one line, usage moves to a second line.
* The composer buttons (SCREEN / REGION / WINDOW / CLIPBOARD / MIC / SEND) use short labels or
  two rows of three on narrow panels instead of overlapping, and every chip or button label is
  cut to fit rather than spilling out of both sides.

## 4.1.2 — 2026-12-18

Settings and Privacy sweep (every page clicked through):

* **Audio**: cameras' audio-less video sources are no longer listed as microphones; the device in
  use shows IN USE instead of a USE button that did nothing, and raw PipeWire ids are gone.
* **Bluetooth**: each device has its own CONNECT or DISCONNECT button; PAIR and REMOVE only appear
  when there are devices, and the empty list says what to do.
* **Security**: without a fingerprint reader the page says so instead of showing enrolment
  controls that cannot work; finger names read "left index" rather than "left-index-finger".
* **Users**: you can no longer lock your own account from here (it would shut you out); the lock
  button says LOCK or UNLOCK; the save button no longer repeats the "Full name" label.
* **Services**: the unit list no longer spills out of the window (long lists scroll inside the
  form); each unit has START or STOP to match its state; ENABLE, DISABLE and RESTART sit above
  the list and name the highlighted unit.
* **Privacy → Tor**: when tor is not installed the page says how to get it instead of showing
  dead bootstrap, identity and bridge controls; when installed but stopped it says how to start
  it.
* **Privacy → Tailscale**: only the buttons that make sense right now (DOWN when connected, UP or
  LOGIN otherwise); peers show online or offline.
* **Privacy → VPN**: per-connection CONNECT or DISCONNECT; the public-key and DELETE rows only
  appear when there is a tunnel to act on.
* **Privacy → DNS & Firewall**: an inactive firewall no longer claims to drop inbound traffic.
* Scrolling the Settings and Privacy forms moves further per wheel step.

## 4.1.1 — 2026-12-18

* Packaging: the RPM spec listed the Brave units in its install script, which stopped the 4.1.0
  release before publishing; 4.1.1 is 4.1.0 with that fixed.

## 4.1.0 — 2026-12-18

* **Brave follows the eDEX theme.** `edex-de brave-setup` (once, as your user; idempotent,
  `--remove` undoes it) installs two extensions into every Brave profile under
  `~/.config/BraveSoftware/` (Brave, Brave Origin, Beta, Nightly):
  * **eDEX Theme**, a Chromium theme generated from the active eDEX theme: near-black frame,
    panel-coloured toolbar, the accent on toolbar icons and links. eDEX repacks it whenever the
    theme or accent changes; Chromium has no runtime theme API, so Brave picks it up at its next
    start.
  * **eDEX for Brave**, an eDEX-style new tab page (clock and date, search box using the default
    search engine, most-visited shortcuts, eDEX fonts) whose colours change live through the
    native messaging host `edex-de brave-host`.

  Both are signed CRX3 files packed by eDEX with per-user keys and installed through Brave's
  `External Extensions` directory, so no Web Store, developer mode or command-line flags are
  needed. The shell keeps the host manifests and the theme current.
* Optional: `edex-brave-policy.path` (root, off by default) copies the accent into Brave's
  `BrowserThemeColor` policy, which changes the toolbar colour live. Users can only write a
  validated `#rrggbb` (or `off`) to `/var/lib/edex-de/brave-accent`; nothing else reaches
  `/etc/brave/policies`. It overrides the eDEX Theme and makes Brave say it is managed.

## 4.0.3 — 2026-12-18

* **Upgrades can no longer leave the session without keys.** Hyprland reloaded its config by
  itself while pacman was replacing `/usr/share/edex-de/hypr`, found `edex` missing and went into
  its emergency mode with no binds. Now:
  - the eDEX config turns Hyprland's automatic reload off (eDEX reloads after saving settings;
    `SUPER+CTRL+R` reloads by hand), so half-installed files are never read;
  - the entry point `~/.config/edex-de/hypr/hyprland.lua` loads the system config inside `pcall`
    and, if that fails, registers emergency keys (SUPER+Return terminal, SUPER+CTRL+R reload,
    SUPER+Q close, SUPER+1..9 workspaces, SUPER+SHIFT+E log out) and shows a notification;
  - eDEX keeps that entry point up to date: older stock copies are replaced on the next shell
    start (the old one is kept as `hyprland.lua.bak`); a copy without the "-- eDEX-DE" header is
    yours and left alone. Personal settings belong in `user.lua`.

* **Notifications look right:** opaque background (the panel behind showed through), the body is
  wrapped and sized to its text so it no longer runs into the action buttons, and in desktop mode
  toasts open below the bar instead of over it.

Fixes from a pass through the settings in a KWin test session:

* The "← → adjust" hint on a focused slider or choice no longer covers the value.
* Notes in settings are sized to their text (no more blank gaps under them).
* The GPU note pointed at a list "below" that is above it.
* The look gallery shows desktop presets with their right sidebar open, so the thumbnails show
  more than wallpaper.

## 4.0.2 — 2026-12-18

* **Tabbed side panels in the classic layout.** The left panel keeps its permanent FILESYSTEM
  tab and the right one its SYSTEM tab; the small "+" at the end of each tab row adds the Aetheris
  chat, an agents list (Aetheris threads and workers with their state and waiting questions;
  click one to open it in the chat tab, which is added if needed), notifications, the calendar,
  the media player or the quick toggles. Added tabs close with their "×" (or a middle click), the
  menu closes with Escape or a click elsewhere. Adding or removing tabs is part of the preset
  (`layout.left_panels`, `layout.right_panels`), so it becomes "<preset> (custom)" like every Look
  edit; just switching tabs does not change the preset. The defaults look exactly like before.
* **The Aetheris chat types in a panel tab**: clicking its message box gives the shell the
  keyboard and sends typing there (Enter sends, Escape goes back to the terminal). The mouse wheel
  scrolls the chat, agents and notification tabs.
* **Configurable System panel.** Its sections (host, CPU, memory, GPU, temperatures, network,
  storage, processes) are an ordered list in the preset (`layout.system_widgets`): reorder,
  remove and add them back in Settings → Look → System panel, or right click a section header in
  the panel for ▲ ▼ ✕.
* The Aetheris chat and agents panels show a PAIR THIS DESKTOP button while not paired.
* `edex-de render-preview` takes `--left-panels`, `--right-panels`, `--system-widgets` and
  `--panel-menu` to render classic panel layouts; previews show demo Aetheris threads.

## 4.0.1 — 2026-12-18

* Settings: long labels wrap instead of being cut off at the value column (found while testing
  every page in a KWin test session).
* Quick toggles and the bar follow backend state changes right away (Wi-Fi showed OFF while
  connected until something else refreshed the view).
* **Aetheris can drive the eDEX interface** (opt-in: Settings → Aetheris → "may drive the eDEX
  interface"). A new device-channel action `ui` takes an `edex-de ipc` command — open or close
  panels and settings, focus the terminal, switch looks, read `state` and the on-screen text with
  `screenshot-scene` — so Aetheris can, for example, read an error the shell shows and open the
  right settings page. Programs, power, quitting and installer actions are refused; every command
  shows an OSD and is logged. It takes two switches: this one and
  "Drive the interface" (the `ui` scope) for the desktop in the web app's Settings → Devices.

## 4.0.0 — 2026-12-18

The first stable 4.0: everything in 4.0.0-beta.1 below, plus fixes from the first real-hardware run.

* **One house style.** Every preset uses a near-black base, neutral text and a single accent colour
  (eDEX blue `#00d4ff` by default, changeable per preset in Settings → Look), like Ari's other apps;
  errors stay red. The old colour themes stay selectable.
* **Text boxes edit properly** (settings fields, launcher, Aetheris composer): arrow keys move the
  caret (Ctrl: by word, Shift: select), Home/End, Delete, clicks place the caret, Ctrl+A/C/X/V and
  Shift+Insert copy, cut and paste.
* **Terminal tabs come to the front.** Clicking a terminal or Files tab (or `SUPER+Return`)
  minimizes the windows covering the terminal (e.g. Brave) and focuses the shell; it read a stale
  window list before. ranger opens as a "Files" tab with a one-line hint; the file panel button
  reads FILES.
* **Apps' own minimize buttons** park the window like eDEX's minimize does; before, the app stopped
  drawing while still covering its tile.
* **Aetheris pairing works:** the server sends the device id as a number; the client expected text,
  so pairing failed with "invalid type: integer". Remove the half-paired desktop in the web app's
  Settings → Devices and pair again.
* **Tailscale:** UP after DOWN failed with "requires mentioning all non-default flags"; UP now reruns
  the command Tailscale suggests, keeping the current settings. DOWN asks for confirmation (it drops
  the machine off the tailnet).
* **The Aetheris indicator is a real mark.** The bar showed a bare dot that was grey while not paired,
  which read as a broken logo. It is now a hex "A" in the accent colour with a word for its state
  ("pair" in grey when not paired, "offline", "working", "? waiting" when a question waits);
  clicking it while unpaired opens Settings → Aetheris.
* The desktop bar is its own Top-layer surface, so it stays clickable over maximized windows.
* Look gallery: every preset as a live thumbnail (Settings → Look → GALLERY, `edex-de ipc toggle gallery`).
* Message-only OSDs (preset switched, recording) no longer show a meaningless "100%".
* Installing without greetd no longer errors: the greeter's tmpfiles entry ships in
  `/usr/share/edex-de/greetd/` and is installed only when setting up the eDEX login screen.


## 4.0.0-beta.1 — 2026-12-18

eDEX-DE becomes a daily desktop: look presets, a practical desktop mode and Aetheris built in.

* **Look presets.** Classic eDEX, Hybrid (the new default), Modern and Minimal describe the whole
  look and layout: palette, fonts, surfaces (opacity, blur, radius, glow, scanlines), layout, dock,
  sidebars, animations and the Hyprland window look. They apply live (Settings → Look,
  `SUPER+CTRL+P`, `edex-de ipc preset <id>`); edits become "<preset> (custom)", stored as differences;
  reset, import and export. Battery saver drops blur, scanlines and animations while unplugged.
* **Desktop mode.** A slim bar in eDEX, pill or flat style with ordered segments (launcher, hex
  workspaces, window title, clock, media, tray, system meters, network, bluetooth, volume,
  brightness, battery, Aetheris status, mic/camera privacy); full-width apps; a left sidebar
  (Aetheris, system, files) on `SUPER+A`, a right sidebar (quick toggles, volume and brightness,
  notifications, calendar, media) on `SUPER+N`; the eDEX terminal drops down on ``SUPER+` ``; an
  overview of workspaces and windows on `SUPER+Tab`; a keybind cheatsheet on `SUPER+/`; an optional
  dock with pinned apps and running windows.
* **Media and tray.** MPRIS players (play/pause, next, previous, progress) and StatusNotifierItem
  tray icons with their menus.
* **Launcher.** Calculator, `>` commands, `:` emoji, `;` clipboard history, `/` file search, `!` web
  search, `?` ask Aetheris; `SUPER+SHIFT+V` and `SUPER+.` open clipboard history and emoji directly.
* **Wallpaper and accent.** A wallpaper for desktop mode, and an accent colour taken from it
  (contrast-checked) for presets that ask for one.
* **Screen recording** (`SUPER+SHIFT+R`, gpu-screen-recorder or wf-recorder).
* **Window rules** for daily apps: Steam dialogs float and games may tear, picture-in-picture floats
  and pins, portal file pickers float, OnlyOffice stays crisp.
* **Multi-monitor:** the eDEX panels stay on the primary output; the others get the bar.
* **Aetheris.** Pair with an Aetheris instance (URL + code or `aetheris://pair` link; token in the
  Secret Service). Chat in the left sidebar with live streaming and "Thought for…" summaries,
  questions answered from notifications or the chat, worker status in the bar, explicit context
  sharing, push-to-talk dictation, and approval-gated desktop actions (run a command, open a link
  or app, screenshot, clipboard), each logged locally.
* **Previews.** `edex-de render-preview --preset <id>` renders the shell offscreen to PNG (CI uploads
  every preset).
* Keys: reloading Hyprland and the shell moved to `SUPER+CTRL+R` (`SUPER+SHIFT+R` records the screen);
  window cycling moved to `SUPER+ALT+Tab`.

## 3.4.0 — 2026-12-17

Safe to install next to another desktop (Plasma, GNOME, a plain Hyprland setup).

* **Own Hyprland config.** `edex-session` starts Hyprland with
  `--config ~/.config/edex-de/hypr/hyprland.lua` (seeded from `/usr/share/edex-de/skel`); eDEX no
  longer creates or reads `~/.config/hypr`, and the package no longer installs
  `/etc/skel/.config/hypr`. Your overrides go in `~/.config/edex-de/hypr/user.lua` (an old
  `~/.config/hypr/user.lua` is copied once; an old eDEX `~/.config/hypr/hyprland.lua` is left
  alone with a notice in the session log). `edex-de.service` only starts in the eDEX session.
* **Settings now reach Hyprland.** The settings panel wrote `generated.lua` to
  `~/.config/hypr/hypr/`, which nothing loaded; it now goes to `~/.config/edex-de/hypr/`, and
  `edex-de export-hypr` writes it before Hyprland starts.
* **Theming stays in the session.** GTK apps get an `eDEX` GTK theme selected with `GTK_THEME`
  in the eDEX session only; when another desktop is installed, `~/.config/gtk-*`, `kdeglobals`
  and the GNOME interface keys are left alone (Settings → Appearance → Global GNOME settings).
  When eDEX does write the GNOME keys, `edex-session` restores them at logout.
* **Idle and lock work.** hypridle runs with the eDEX idle config (it read
  `~/.config/hypr/hypridle.conf`, which eDEX never wrote) and is restarted when idle settings
  change; every lock path uses the themed hyprlock config. `SUPER+SHIFT+L` locks directly.
* **Lid action without eDEX-OS helpers.** Non-default lid actions (lock, power off, hibernate,
  ignore) hold a logind lid inhibitor for the session instead of calling `edex-logind-conf`.
  Tor mode switching is hidden unless the eDEX-OS `edex-tor-mode` helper is installed.
* **Hybrid GPUs.** The compositor and the shell run on the integrated GPU by default (the shell
  asked wgpu for the high-performance adapter, i.e. the NVIDIA card on hybrid laptops).
  Settings → Display → GPU picks auto / integrated / discrete for the next login
  (`AQ_DRM_DEVICES` order and the wgpu preference) and lists apps launched on the discrete GPU
  with PRIME offload (Steam by default). The system panel marks the card the shell renders on.
* **Touchpad:** click method (clickfinger or button areas), tap-and-drag, drag lock,
  disable-while-typing, scroll speed, acceleration profile, middle-button emulation and 3-/4-finger
  swipe gestures, applied live.
* **Keys:** `SUPER+E` opens Dolphin (ranger when Dolphin is missing; `SUPER+ALT+E` always opens
  ranger); moving a window to the scratchpad is `SUPER+ALT+S` (`SUPER+SHIFT+S` was bound twice
  and stays the region screenshot). The README lists the real lock key.
* **Portals:** KDE's file picker when installed (else GTK's); Hyprland's for screen sharing,
  screenshots and global shortcuts.
* The default monitor rule keeps Hyprland's automatic scale (the settings export forced 1×).
* greetd, cage and tuigreet are optional dependencies (only the eDEX login screen needs them).
* CI verifies the eDEX Lua config with Hyprland's own parser (`Hyprland --verify-config`).

## 3.3.1 — 2026-10-02

* **Login never dead-ends on a console.** greetd now runs `edex-greeter-session`: cage on all
  GPUs, then (if that fails at start-up) cage on only the GPUs with a monitor attached, then a
  text login (tuigreet, or agreety) that still starts the eDEX session. Seen on a Ryzen iGPU +
  GeForce (nouveau) desktop where wlroots could not create a renderer for the NVIDIA card.
* `edex-session` retries Hyprland on the GPUs with a monitor attached (`AQ_DRM_DEVICES`) when it
  exits during start-up on a multi-GPU machine.
* The notification-server test waits for its private D-Bus socket instead of a fixed 300 ms (it
  failed package builds on busy machines).
* The greeter's Mesa shader cache goes to `/var/cache/edex-greeter/cache` (it tried `//.cache`).

## 3.3.0 — 2026-10-02

* **System panel:** a block for every GPU (AMD, Intel and nouveau through sysfs, NVIDIA through
  `nvidia-smi`): load, VRAM, temperature, clock and power where the driver reports them; a
  temperatures list from all sensors; memory drawn as the eDEX-UI point grid (used memory lit,
  cache dim) with a swap bar. The storage bars, which were always near empty, show real usage.
* **Files with ranger, as a terminal tab:** SUPER+E, the RANGER button on the file panel and
  opening a folder from any app (the Files desktop entry handles `inode/directory`) start ranger
  in a new eDEX terminal tab in that directory; the tab closes when ranger quits. Outside an eDEX
  session the entry opens ranger in kitty.
* **Login screen:** the shell's look (status bar, large clock, scanlines, pulsing frames, scan
  line), a live SYSTEM panel and an ACCESS LOG of the greeter's own events, and each user's own
  theme: eDEX-DE publishes the theme name to `/var/lib/edex-greeter/themes`, which the greeter
  reads (ownership-checked) as users are selected.
* Hyprland no longer warns at login that `XDG_CURRENT_DESKTOP` is managed externally.

## 3.2.0 — 2026-10-01

* **Privacy panel shows the real state.** Tor and Tailscale were reported as not installed until
  the first status poll finished, and a logged-out Tailscale (whose JSON uses `null` for empty
  lists) failed to parse. Tunnel indicators light only when the interface has an address.
* **WireGuard tunnels** can be created (keys generated, peer, endpoint, allowed IPs, keepalive),
  listed with their public key, connected, disconnected and deleted from Privacy → VPN, through
  NetworkManager. New tunnels start disconnected.
* **eDEX Settings and eDEX Privacy desktop entries**, so both appear in app search and launchers.
* **Qt, GTK and KDE apps follow the eDEX theme** (Settings → Appearance, on by default): qt6ct
  palette with Fusion and Papirus-Dark, a KDE colour scheme for Kirigami apps such as Discover,
  adw-gtk3-dark with libadwaita colour overrides, and the GNOME interface keys. Files you edited
  yourself (without the "Generated by eDEX-DE" first line) are left alone.
* **Window controls and app tabs.** The centre panel's tab strip stays above application windows
  and lists them next to the terminal tabs. The focused window gets minimize (↓, into a tab),
  maximize (□, full width with the side panels out of the way and the controls still visible) and
  close (×). Clicking a terminal tab shows the terminal, minimizing the apps covering it.
* Keys: SUPER+M minimize, SUPER+F maximize, SUPER+SHIFT+F true fullscreen, SUPER+CTRL+F hide or
  show the side panels for all apps.
* Text typed into a settings field is kept when you click elsewhere or press Tab; system actions
  (connect, toggle) no longer wait behind queued status polls.

## 3.1.0 — 2026-09-30

* **Input works.** Seats that already existed when the shell connected were ignored, so no keyboard
  or pointer was ever created: clicks and typing did nothing (the greeter shares the code). The
  terminal also has keyboard focus from login.
* **Windows key.** Tapping SUPER on its own opens the launcher; SUPER+Return switches to an empty
  workspace to show and focus the terminal when apps cover it.
* **Hyprland 0.56 dispatch.** Workspace buttons, Log out, launching apps and hypridle's screen
  off/on used the pre-0.55 string syntax and failed; they now use Lua dispatchers.
* **On-screen keyboard** is off by default: an opt-in setting for touchscreens (Settings →
  Appearance, or Ctrl+Shift+K).
* **Terminal** answers device-attribute, cursor-position, colour and size queries (fish no longer
  waits 10 s at startup).
* **Idle CPU.** Redraws only when something visibly changes; the border pulse is off on software
  renderers (llvmpipe idle CPU 108% → 14%).
* Apps launched outside Hyprland get their own systemd scope and survive a shell restart; the
  settings theme list no longer overlaps the next field.
* Release workflow: `ci.yml` is callable (`workflow_call`), so tag pushes run the release job
  (v3.0.0 was never published for this reason).

## 3.0.0 — 2026-09-30

First stable release of the Hyprland shell: everything in 3.0.0-rc.1, plus

* Hyprland config modules are namespaced and loaded with `require` from `/usr/share/edex-de/hypr`;
  unknown config keys removed (checked with `Hyprland --verify-config`).
* `build-pkg.sh` honours `PKGDEST`.
* Release workflow: the Debian build skips the apt Build-Depends check (Rust comes from rustup), package
  tests are not re-run after CI, and AUR publishing sees its deploy key.

Shipped in eDEX-OS 1.0.0; tested there in QEMU (live session, greeter, installed system). Not yet tested
on real GPUs.

## 3.0.0-rc.1 — 2026-09-28

Complete rewrite as a shell on Hyprland.

* The in-tree smithay compositor is gone; Hyprland (0.55+, Lua config) manages windows and eDEX-DE draws
  panels on the layer shell with reserver surfaces so applications tile into the terminal slot.
* New crates: `platform` (sctk client), `renderer` (wgpu instanced rects + glyphon text), `ui`
  (scene/layout/widgets/panels/overlays), `terminal` (alacritty_terminal), `hypr`, `ipc`, `settings`,
  `launcher`, `notifications` (D-Bus server), `sysmon`, `system` (backends), `edex-greeter`.
* Settings: 14 categories wired to wpctl, nmcli, bluetoothctl, upower/logind/power-profiles-daemon,
  brightnessctl, systemd, fprintd, hyprctl and hyprsunset.
* Privacy panel: Tor modes with control-port status, bridges, Tailscale, VPNs, DNS/firewall status.
* Notification server with toasts, actions, history, DND and per-app mute; OSD for volume/brightness.
* Config file with live reload and Hyprland/hypridle export; twelve themes.
* greetd greeter (`cage -s -- edex-greeter`) with session picker and power buttons.
* Packaging: PKGBUILD, Debian, RPM, greetd/polkit/tmpfiles files; CI with headless sway smoke test,
  Arch container package build; tagged releases with checksums.

## 2.0.8 and earlier

See the git history; these releases shipped the smithay-based compositor.
