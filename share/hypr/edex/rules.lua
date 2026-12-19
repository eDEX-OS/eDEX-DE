-- eDEX shell layers: never animate or blur them; the shell draws its own effects.
for _, ns in ipairs({ "canvas", "reserve-top", "reserve-bottom", "reserve-left", "reserve-right", "overlay", "toast" }) do
    hl.layer_rule({
        name = "edex-" .. ns,
        match = { namespace = "^edex-de:" .. ns .. "$" },
        no_anim = true,
    })
end
hl.layer_rule({ name = "edex-overlay-above-lock", match = { namespace = "^edex-de:toast$" }, above_lock = 1 })

-- Installer and dialogs float centred over the terminal slot.
hl.window_rule({ name = "calamares-float", match = { class = "^(calamares|edex-install)$" }, float = true, center = true, size = { "monitor_w*0.62", "monitor_h*0.75" } })
hl.window_rule({ name = "polkit-float", match = { class = "^(hyprpolkitagent|org.kde.polkit-kde-authentication-agent-1)$" }, float = true, center = true })
-- Modal dialogs float centred over their parent (and never take over a fullscreen app).
hl.window_rule({ name = "modal-dialogs", match = { modal = true }, float = true, center = true })
hl.window_rule({ name = "file-dialogs", match = { title = "^(Open File|Save File|Open Folder|Select Folder|Choose Files?)$" }, float = true, center = true, size = { "monitor_w*0.5", "monitor_h*0.6" } })
hl.window_rule({ name = "pavucontrol", match = { class = "^(org.pulseaudio.pavucontrol|pavucontrol)$" }, float = true, center = true })
hl.window_rule({ name = "xwayland-drag-fix", match = { class = "^$", title = "^$", xwayland = true, float = true, fullscreen = false, pin = false }, no_focus = true })
hl.window_rule({ name = "suppress-maximize", match = { class = ".*" }, suppress_event = "maximize" })

-- Daily apps.
-- Steam: the main window tiles; friends list, settings and small dialogs float; games get
-- tearing (immediate presentation) when they go fullscreen.
hl.window_rule({ name = "steam-dialogs", match = { class = "^steam$", title = "^(Friends List|Steam Settings|Steam - News.*|Special Offers|.* - Chat|Screenshot Manager|Steam Guard.*|Sign in to Steam)$" }, float = true, center = true })
hl.window_rule({ name = "steam-games", match = { class = "^steam_app_[0-9]+$" }, immediate = true, idle_inhibit = "fullscreen" })
hl.window_rule({ name = "gamescope", match = { class = "^gamescope$" }, immediate = true, idle_inhibit = "fullscreen" })
-- Browsers: picture-in-picture floats, stays on top and keeps its aspect.
hl.window_rule({ name = "pip", match = { title = "^(Picture[- ]in[- ][Pp]icture)$" }, float = true, pin = true, keep_aspect_ratio = true, size = { "monitor_w*0.3", "monitor_h*0.3" }, move = { "monitor_w*0.68", "monitor_h*0.66" } })
hl.window_rule({ name = "media-idle", match = { class = "^(brave-browser|firefox|mpv|vlc|org.kde.haruna)$" }, idle_inhibit = "fullscreen" })
-- Portal file pickers (KDE and GTK) and KDE dialogs float centred.
hl.window_rule({ name = "portal-pickers", match = { class = "^(org.freedesktop.impl.portal.desktop.kde|xdg-desktop-portal-gtk|org.kde.kdialog)$" }, float = true, center = true, size = { "monitor_w*0.55", "monitor_h*0.65" } })
hl.window_rule({ name = "kde-polkit", match = { class = "^(org.kde.polkit-kde-authentication-agent-1|polkit-gnome-authentication-agent-1)$" }, float = true, center = true, pin = true })
-- OnlyOffice runs under XWayland: no blur behind it and no forced opacity (crisp text).
hl.window_rule({ name = "onlyoffice", match = { class = "^(ONLYOFFICE|DesktopEditors|onlyoffice-desktopeditors)$" }, no_blur = true, opaque = true })
