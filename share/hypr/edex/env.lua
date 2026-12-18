-- Environment for the eDEX-DE session.
hl.env("XDG_CURRENT_DESKTOP", "eDEX-DE:Hyprland")
hl.env("XDG_SESSION_DESKTOP", "edex-de")
hl.env("XDG_SESSION_TYPE", "wayland")
hl.env("QT_QPA_PLATFORM", "wayland;xcb")
hl.env("QT_QPA_PLATFORMTHEME", "qt6ct")
-- The eDEX GTK theme (written by the shell to ~/.local/share/themes/eDEX); session only.
hl.env("GTK_THEME", "eDEX")
hl.env("QT_WAYLAND_DISABLE_WINDOWDECORATION", "1")
hl.env("GDK_BACKEND", "wayland,x11,*")
-- No SDL_VIDEODRIVER: forcing "wayland" breaks Steam (its 32-bit client and many games only
-- have X11 SDL builds) and older SDL games; SDL picks Wayland by itself where it can.
hl.env("CLUTTER_BACKEND", "wayland")
hl.env("MOZ_ENABLE_WAYLAND", "1")
hl.env("ELECTRON_OZONE_PLATFORM_HINT", "auto")
hl.env("XCURSOR_SIZE", "24")
hl.env("HYPRCURSOR_SIZE", "24")
hl.env("TERMINAL", "kitty")
