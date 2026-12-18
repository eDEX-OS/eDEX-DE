-- eDEX-DE Hyprland entry point (v2): ~/.config/edex-de/hypr/hyprland.lua
-- Copied from /usr/share/edex-de/skel and kept up to date by eDEX-DE while this header is intact;
-- put your own settings in ~/.config/edex-de/hypr/user.lua (this file may be replaced).
-- edex-session starts Hyprland with --config pointing here, so ~/.config/hypr is left to other
-- Hyprland sessions. EDEX_SHARE_DIR points at a development checkout when set.
local share = os.getenv("EDEX_SHARE_DIR")
local base = (share ~= nil and share ~= "") and (share .. "/hypr") or "/usr/share/edex-de/hypr"
package.path = base .. "/?.lua;" .. base .. "/?/init.lua;" .. package.path

-- 1. The system defaults (env, monitors, look, input, rules, binds, autostart).
-- Never leave the session without keys: if the system files are missing or broken (for example
-- while a package upgrade replaces them), register a minimal set of emergency binds instead.
local ok, err = pcall(require, "edex")
if not ok then
    package.loaded["edex"] = nil
    print("edex-de: cannot load the eDEX Hyprland config: " .. tostring(err))
    local mod = "SUPER"
    pcall(function()
        hl.bind(mod .. " + Return", hl.dsp.exec_cmd("kitty || foot || xterm"))
        hl.bind(mod .. " + space", hl.dsp.exec_cmd("edex-de ipc toggle launcher"))
        hl.bind(mod .. " + Q", hl.dsp.window.close())
        hl.bind(mod .. " + CTRL + R", hl.dsp.exec_cmd("hyprctl reload"))
        hl.bind(mod .. " + SHIFT + E", hl.dsp.exit())
        hl.bind(mod .. " + SHIFT + L", hl.dsp.exec_cmd("loginctl lock-session"))
        for i = 1, 9 do
            hl.bind(mod .. " + " .. i, hl.dsp.focus({ workspace = i }))
        end
        hl.exec_cmd(
            "sleep 2; notify-send -u critical 'eDEX-DE' 'The eDEX Hyprland config could not load (an upgrade in progress?). Emergency keys: SUPER+Return terminal, SUPER+CTRL+R reload, SUPER+SHIFT+E log out.'"
        )
    end)
end

-- 2. Values written by the eDEX-DE settings panel (missing until first saved).
local home = os.getenv("HOME") or ""
local xdg = os.getenv("XDG_CONFIG_HOME") or (home .. "/.config")
local function optional(path)
    local f = io.open(path, "r")
    if f == nil then
        return
    end
    f:close()
    local ok2, err2 = pcall(dofile, path)
    if not ok2 then
        print("edex-de: error in " .. path .. ": " .. tostring(err2))
    end
end
optional(xdg .. "/edex-de/hypr/generated.lua")

-- 3. Your own overrides: create ~/.config/edex-de/hypr/user.lua and put anything there.
optional(xdg .. "/edex-de/hypr/user.lua")
