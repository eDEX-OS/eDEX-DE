# Fallbacks for rpm without systemd-rpm-macros (e.g. building on Debian/Ubuntu).
%{!?_userunitdir:%global _userunitdir %{_prefix}/lib/systemd/user}
%{!?_tmpfilesdir:%global _tmpfilesdir %{_prefix}/lib/tmpfiles.d}
%{!?_unitdir:%global _unitdir %{_prefix}/lib/systemd/system}

Name:           edex-de
Version:        3.4.0
Release:        1%{?dist}
Summary:        eDEX-DE - sci-fi desktop shell for Hyprland
License:        GPL-3.0-only
URL:            https://github.com/eDEX-OS/eDEX-DE
Source0:        https://github.com/eDEX-OS/eDEX-DE/archive/refs/tags/v%{version}.tar.gz

BuildRequires:  rust >= 1.95 cargo pkgconfig librsvg2-tools golang >= 1.26
BuildRequires:  libxkbcommon-devel wayland-devel vulkan-headers dbus-devel
Requires:       hyprland >= 0.55 libxkbcommon wayland-libs vulkan-loader dbus polkit
Requires:       xdg-desktop-portal-gtk pipewire wireplumber NetworkManager bluez upower brightnessctl
Requires:       jetbrains-mono-fonts kitty ranger wl-clipboard wtype grim slurp playerctl libnotify xdg-utils
Recommends:     hyprlock hypridle cliphist tor nftables acl
# eDEX Link Google sign-in window (texts pairing): /usr/lib/edex-de/edex-link-signin
Suggests:       python3 python3-gobject webkit2gtk4.1

%description
A Rust + wgpu shell drawn on Hyprland's layer shell in the style of eDEX-UI:
terminal, file browser, system dashboard, on-screen keyboard, launcher,
settings, privacy panel, notification server and a greetd greeter.
The RPM is built by CI; eDEX-DE is developed and tested on Arch/CachyOS.

%prep
%autosetup -n eDEX-DE-%{version}

%build
cargo build --release --locked --workspace --bins
assets/make-assets.sh assets/generated
# eDEX Link's Google Messages helper (libgm, AGPL-3.0, a separate program).
GOPATH=$PWD/.go GOMODCACHE=$PWD/.go/mod GOFLAGS=-modcacherw CGO_ENABLED=0 link-gm/build.sh $PWD/edex-link-gm-bin

%check
cargo test --release --locked --workspace

%install
install -Dm755 target/release/edex-de %{buildroot}%{_bindir}/edex-de
install -Dm755 target/release/edex-greeter %{buildroot}%{_bindir}/edex-greeter
install -Dm755 packaging/session/edex-session %{buildroot}%{_bindir}/edex-session
install -Dm755 packaging/greetd/edex-greeter-session %{buildroot}%{_bindir}/edex-greeter-session
install -Dm644 packaging/session/edex-de.desktop %{buildroot}%{_datadir}/wayland-sessions/edex-de.desktop
install -Dm644 -t %{buildroot}%{_datadir}/applications packaging/applications/*.desktop
install -Dm644 packaging/session/edex-de-portals.conf %{buildroot}%{_datadir}/xdg-desktop-portal/edex-de-portals.conf
install -Dm644 packaging/systemd/edex-de.service %{buildroot}%{_userunitdir}/edex-de.service
install -Dm755 target/release/edex-linkd %{buildroot}%{_bindir}/edex-linkd
install -Dm755 target/release/edex-link %{buildroot}%{_bindir}/edex-link
install -Dm644 packaging/systemd/edex-linkd.service %{buildroot}%{_userunitdir}/edex-linkd.service
install -Dm644 -t %{buildroot}%{_datadir}/edex-de/brave/extension share/brave/extension/*
install -Dm644 packaging/tmpfiles/edex-de-brave.conf %{buildroot}%{_tmpfilesdir}/edex-de-brave.conf
install -Dm644 -t %{buildroot}%{_unitdir} packaging/systemd/edex-brave-policy.path packaging/systemd/edex-brave-policy.service
install -Dm644 packaging/tmpfiles/edex-greeter.conf %{buildroot}%{_datadir}/edex-de/greetd/edex-greeter.tmpfiles
install -Dm644 packaging/polkit/50-edex-greeter-power.rules %{buildroot}%{_datadir}/polkit-1/rules.d/50-edex-greeter-power.rules
install -Dm644 packaging/greeter/greeter.toml %{buildroot}%{_sysconfdir}/edex-greeter/greeter.toml
install -Dm644 packaging/greetd/config.toml %{buildroot}%{_datadir}/edex-de/greetd/config.toml
# Fedora's greetd runs the greeter as greetd (Arch: greeter).
sed -i 's/^user = "greeter"$/user = "greetd"/' %{buildroot}%{_datadir}/edex-de/greetd/config.toml
sed -i 's/ greeter greeter / greetd greetd /' %{buildroot}%{_datadir}/edex-de/greetd/edex-greeter.tmpfiles
install -dm755 %{buildroot}%{_datadir}/edex-de/themes %{buildroot}%{_datadir}/edex-de/hypr %{buildroot}%{_datadir}/edex-de/backgrounds
install -m644 themes/*.toml %{buildroot}%{_datadir}/edex-de/themes/
cp -r share/hypr/. %{buildroot}%{_datadir}/edex-de/hypr/
install -Dm644 -t %{buildroot}%{_datadir}/edex-de/presets share/presets/*.toml
install -m644 assets/generated/backgrounds/*.png %{buildroot}%{_datadir}/edex-de/backgrounds/
for s in 32 48 64 128 256 512; do
  install -Dm644 assets/generated/icons/edex-de-$s.png %{buildroot}%{_datadir}/icons/hicolor/${s}x${s}/apps/edex-de.png
done
install -Dm644 assets/logo.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/edex-de.svg
install -Dm644 share/skel/hyprland.lua %{buildroot}%{_datadir}/edex-de/skel/hyprland.lua
install -Dm755 edex-link-gm-bin %{buildroot}%{_prefix}/lib/edex-de/edex-link-gm
install -Dm755 link-gm/edex-link-signin %{buildroot}%{_prefix}/lib/edex-de/edex-link-signin
install -Dm644 link-gm/botguard.js %{buildroot}%{_prefix}/lib/edex-de/botguard.js
cp link-gm/LICENSE edex-link-gm-AGPL-3.0
cp docs/link/PROTOCOL.md link-protocol.md
install -Dm755 -t %{buildroot}%{_bindir} packaging/tor/edex-tor-mode packaging/tor/edex-tor-bridges
install -Dm644 -t %{buildroot}%{_datadir}/edex-de/tor packaging/tor/torrc packaging/tor/transparent.nft packaging/tor/snowflake-bridges.conf
install -Dm644 -t %{buildroot}%{_unitdir} packaging/tor/edex-tor.service packaging/tor/edex-tor-mode.service
install -Dm644 packaging/tor/edex-de-tor.tmpfiles %{buildroot}%{_tmpfilesdir}/edex-de-tor.conf
# Fedora's tor package runs tor as toranon (Arch: tor); edex-tor-mode reads the torrc's User line.
sed -i 's/^User tor$/User toranon/' %{buildroot}%{_datadir}/edex-de/tor/torrc
sed -i 's/ tor tor / toranon toranon /; s/ root tor / root toranon /' %{buildroot}%{_tmpfilesdir}/edex-de-tor.conf
install -Dm644 packaging/tor/50-edex-de-tor.rules %{buildroot}%{_datadir}/polkit-1/rules.d/50-edex-de-tor.rules

%files
%license LICENSE edex-link-gm-AGPL-3.0
%doc README.md docs/architecture.md docs/ipc.md link-protocol.md
%{_bindir}/edex-de
%{_bindir}/edex-greeter
%{_bindir}/edex-session
%{_bindir}/edex-greeter-session
%{_datadir}/wayland-sessions/edex-de.desktop
%{_datadir}/applications/edex-settings.desktop
%{_datadir}/applications/edex-privacy.desktop
%{_datadir}/applications/edex-files.desktop
%{_datadir}/applications/edex-aetheris-pair.desktop
%{_datadir}/applications/edex-aetheris.desktop
%{_datadir}/applications/edex-link.desktop
%{_bindir}/edex-linkd
%{_bindir}/edex-link
%{_userunitdir}/edex-linkd.service
%{_datadir}/xdg-desktop-portal/edex-de-portals.conf
%{_userunitdir}/edex-de.service
%{_unitdir}/edex-brave-policy.path
%{_unitdir}/edex-brave-policy.service
%{_tmpfilesdir}/edex-de-brave.conf
%{_datadir}/polkit-1/rules.d/50-edex-greeter-power.rules
%{_bindir}/edex-tor-mode
%{_bindir}/edex-tor-bridges
%{_unitdir}/edex-tor.service
%{_unitdir}/edex-tor-mode.service
%{_tmpfilesdir}/edex-de-tor.conf
%{_datadir}/polkit-1/rules.d/50-edex-de-tor.rules
%{_prefix}/lib/edex-de/
%config(noreplace) %{_sysconfdir}/edex-greeter/greeter.toml
%{_datadir}/edex-de/
%{_datadir}/icons/hicolor/*/apps/edex-de.*

%post
systemd-tmpfiles --create edex-de-brave.conf >/dev/null 2>&1 || :
systemd-tmpfiles --create edex-de-tor.conf >/dev/null 2>&1 || :

%changelog
* Mon Dec 28 2026 eDEX-OS <edex-de@github.com> - 4.17.1-1
- Aetheris app: sidebar folders, shared with, Workers list tags, archived Done / Saved for later

* Mon Dec 28 2026 eDEX-OS <edex-de@github.com> - 4.17.0-1
- Aetheris app: server status tags in fixed colours, website status bar counts, live updates

* Mon Dec 28 2026 eDEX-OS <edex-de@github.com> - 4.16.7-1
- eDEX Link relay: re-register a half-registered pair once a minute, not every 2 s

* Sun Dec 27 2026 eDEX-OS <edex-de@github.com> - 4.16.6-1
- eDEX Link relay: ping every 60 s so the proxy no longer drops the laptop every 90 s

* Sun Dec 27 2026 eDEX-OS <edex-de@github.com> - 4.16.5-1
- eDEX Link: each ended link logs its duration, frames each way and the cause

* Sun Dec 27 2026 eDEX-OS <edex-de@github.com> - 4.16.4-1
- eDEX Link: stale pairs dropped, pairing again always offered, copyable pairing link, Forget this phone

* Sun Dec 27 2026 eDEX-OS <edex-de@github.com> - 4.16.3-1
- Wispr Flow: an accidental Caps Lock tap that Wispr drops clears quietly

* Sat Dec 26 2026 eDEX-OS <edex-de@github.com> - 4.16.2-1
- Settings: long read-only values end in an ellipsis; "this computer" in pairing texts

* Sat Dec 26 2026 eDEX-OS <edex-de@github.com> - 4.16.1-1
- Settings, Services: the filter narrows the unit list as you type

* Sat Dec 26 2026 eDEX-OS <edex-de@github.com> - 4.16.0-1
- eDEX Link 1.2: Bluetooth LE, Wi-Fi Direct/hotspot, texts inbox, Link app panes, Send to phone

* Sat Dec 26 2026 eDEX-OS <edex-de@github.com> - 4.15.3-1
- Notification images, hidden Wi-Fi join, safer self-update, texts/Link and login screen fixes

* Sat Dec 26 2026 eDEX-OS <edex-de@github.com> - 4.15.2-1
- Link relay keepalive, Wi-Fi password off the command line, terminal and notification fixes, clean logout

* Fri Dec 25 2026 eDEX-OS <edex-de@github.com> - 4.15.1-1
- Terminal scrolling and selection fixes, stuck modifiers, settings and battery fixes, Link resume; Tor modes and Link texts in the RPM

* Fri Dec 25 2026 eDEX-OS <edex-de@github.com> - 4.15.0-1
- Wispr dictation in the Aetheris window and sidebar; Aetheris stop controls, Read now, resizable panels; many fixes

* Fri Dec 25 2026 eDEX-OS <edex-de@github.com> - 4.14.1-1
- The Aetheris window opens with the thread list and the inspector shown

* Fri Dec 25 2026 eDEX-OS <edex-de@github.com> - 4.14.0-1
- The Aetheris app rebuilt like the Aetheris web app: tree sidebar, turns, inspector, Settings

* Mon Dec 21 2026 eDEX-OS <edex-de@github.com> - 4.13.1-1
- Bluetooth pairing agent and Make discoverable; eDEX Link texts shown once

* Mon Dec 21 2026 eDEX-OS <edex-de@github.com> - 4.13.0-1
- eDEX Link: phone link (PHONE panel, Link app, Settings switch)

* Mon Dec 21 2026 eDEX-OS <edex-de@github.com> - 4.12.4-1
- Aetheris message surfaces; eDEX Link groundwork

* Mon Dec 21 2026 eDEX-OS <edex-de@github.com> - 4.12.3-1
- Wispr dictation into the Aetheris app

* Mon Dec 21 2026 eDEX-OS <edex-de@github.com> - 4.12.2-1
- Layout indicator ignores virtual keyboards

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.12.1-1
- Super+Alt no longer opens the launcher; Wispr processing state

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.12.0-1
- Wispr Flow runs stock; bubble follows its real state

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.11.2-1
- Wispr Flow dictation typed into eDEX

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.11.1-1
- Hermetic Hyprland config tests

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.11.0-1
- Aetheris presence: hold toasts while another client is in use

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.10.0-1
- Wispr Flow integration

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.9.2-1
- Calmer blending; darker Navy Deep

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.9.1-1
- New themes apply without a restart

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.9.0-1
- The Aetheris app built into eDEX

* Sun Dec 20 2026 eDEX-OS <edex-de@github.com> - 4.8.4-1
- Navy Deep theme; quieter Aetheris chat

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.8.3-1
- Presence uses session idle; network actions use UUIDs

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.8.2-1
- No grip bars; choice chips fit labels; calmer Tor-off status

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.8.1-1
- System panel: stable layout, every drive, add/remove/reorder sections

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.8.0-1
- Hotkeys tab; updates from Settings; file panel drag and drop

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.5-1
- No Aetheris toasts while a chat is visible

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.4-1
- Tor helper shipped in the AUR package

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.3-1
- Notification Open fix; smooth panel resizing

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.2-1
- Hyprland 0.57.2 support; dialogs float; exclusive fullscreen

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.1-1
- Aetheris retry after network errors; notification Open fix

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.7.0-1
- Notifications popover; timed do not disturb

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.6.0-1
- Capture, clipboard, system and media drop-downs

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.5.0-1
- Smooth, bounded form scrolling

* Sat Dec 19 2026 eDEX-OS <edex-de@github.com> - 4.4.0-1
- Hover feedback, album art, status bar readout

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.3.0-1
- Bar popovers

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.2.0-1
- Motion system for overlays, pages and toasts

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.5-1
- Steam launch fix; visible launch failures

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.4-1
- Aetheris chat: Markdown, fitted bubbles, live progress, wrapping input

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.3-1
- Aetheris chat chips and status line fit the panel

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.2-1
- Settings and Privacy sweep

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.1-1
- Packaging fix for the Brave units

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.1.0-1
- Brave follows the eDEX theme

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.3-1
- Safe upgrades (no Hyprland autoreload, emergency keys), settings fixes

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.2-1
- Classic tabbed side panels, configurable System panel

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.1-1
- Aetheris interface control (opt-in), wrapped settings labels, live toggle state

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.0-1
- First stable 4.0: presets, desktop mode, Aetheris, real-hardware fixes

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.0~beta.2-1
- Aetheris bar mark, bar on a Top-layer surface, look gallery, greeter tmpfiles fix

* Fri Dec 18 2026 eDEX-OS <edex-de@github.com> - 4.0.0~beta.1-1
- Look presets, desktop mode, media and tray, Aetheris integration

* Thu Dec 17 2026 eDEX-OS <edex-de@github.com> - 3.4.0-1
- Session isolation (own Hyprland config, session-only theming), idle/lock fixes, GPU choice, touchpad settings

* Fri Oct 02 2026 eDEX-OS <edex-de@github.com> - 3.3.1-1
- Greeter launcher with GPU retry and text-login fallback; edex-session GPU retry

* Fri Oct 02 2026 eDEX-OS <edex-de@github.com> - 3.3.0-1
- GPU and temperature monitors, eDEX-UI memory grid, ranger file manager, login screen redesign

* Thu Oct 01 2026 eDEX-OS <edex-de@github.com> - 3.2.0-1
- Real privacy state, WireGuard tunnels, settings desktop entries, Qt/GTK/KDE theming, side-panel toggle

* Wed Sep 30 2026 eDEX-OS <edex-de@github.com> - 3.1.0-1
- Working keyboard and pointer input; on-screen keyboard opt-in; Hyprland 0.56 Lua dispatch

* Mon Sep 28 2026 eDEX-OS <edex-de@github.com> - 3.0.0-1
- Rewrite as a Rust shell on Hyprland; greetd greeter; settings and privacy panels
