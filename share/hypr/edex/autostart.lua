-- Session start: publish the environment to D-Bus/systemd, start the user services the
-- shell relies on, then the shell itself (as a user service so crashes restart it).
-- Everything here runs only in the eDEX session (Hyprland is started with the eDEX config).
local home = os.getenv("HOME") or ""
local xdg = os.getenv("XDG_CONFIG_HOME") or (home .. "/.config")
local idle_conf = xdg .. "/edex-de/hypr/hypridle.conf"
local vars = "WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE XDG_SESSION_DESKTOP HYPRLAND_INSTANCE_SIGNATURE"
    .. " QT_QPA_PLATFORM QT_QPA_PLATFORMTHEME QT_WAYLAND_DISABLE_WINDOWDECORATION GTK_THEME XCURSOR_SIZE XCURSOR_THEME HYPRCURSOR_SIZE"
    .. " EDEX_GPU AQ_DRM_DEVICES GDK_BACKEND CLUTTER_BACKEND MOZ_ENABLE_WAYLAND ELECTRON_OZONE_PLATFORM_HINT TERMINAL"

hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd " .. vars)
    hl.exec_cmd("systemctl --user import-environment " .. vars)
    -- Older eDEX sessions exported SDL_VIDEODRIVER=wayland, which breaks Steam; drop it.
    hl.exec_cmd("systemctl --user unset-environment SDL_VIDEODRIVER")
    hl.exec_cmd("systemctl --user restart xdg-desktop-portal-hyprland.service xdg-desktop-portal.service")
    hl.exec_cmd("systemctl --user start hyprpolkitagent.service")
    -- hypridle reads the eDEX idle config (written by the shell; the shell starts hypridle itself
    -- the first time it writes the file and restarts it when the settings change).
    hl.exec_cmd("[ -e '" .. idle_conf .. "' ] && exec hypridle -c '" .. idle_conf .. "'")
    hl.exec_cmd("wl-paste --type text --watch cliphist store")
    hl.exec_cmd("wl-paste --type image --watch cliphist store")
    hl.exec_cmd("systemctl --user start edex-de.service")
end)

hl.on("hyprland.shutdown", function()
    hl.exec_cmd("systemctl --user stop edex-de.service; pkill -x hypridle")
end)
