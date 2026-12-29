#!/usr/bin/env bash
# Daily health check of the released eDEX-DE on the test laptop (run by a systemd user timer on
# the maintainer's workstation, see HANDOFF.md). Writes a report and exits non-zero when something
# needs attention, so `systemctl --user status edex-watch` and the journal show it.
#
#   EDEX_WATCH_HOST   ssh target of the laptop (required)
#   EDEX_WATCH_OUT    report directory (default ~/.cache/edex-watch)
set -u
host=${EDEX_WATCH_HOST:?set EDEX_WATCH_HOST to the ssh target of the laptop}
out=${EDEX_WATCH_OUT:-$HOME/.cache/edex-watch}
mkdir -p "$out"
report="$out/report-$(date +%F).txt"
problems=()

aur=$(curl -fsS 'https://aur.archlinux.org/rpc/v5/info?arg[]=edex-de' |
    grep -o '"Version":"[^"]*"' | cut -d'"' -f4)

# One ssh round trip; the laptop's journal has escape codes, stripped before counting.
# shellcheck disable=SC2016  # expanded on the laptop
remote=$(timeout 60 ssh -o BatchMode=yes -o ConnectTimeout=15 "$host" '
    pacman -Q edex-de | cut -d" " -f2
    XDG_RUNTIME_DIR=/run/user/1000 edex-de ipc ping 2>/dev/null | grep -o "\"version\":\"[^\"]*\"" | cut -d\" -f4
    j=$(journalctl --user -u edex-linkd --since -24h -o cat | sed -E "s/\x1b\[[0-9;]*m//g")
    echo "$j" | grep -c "link up id=[0-9]* kind=\"bt\""
    echo "$j" | grep -c "link ended id=[0-9]* kind=\"bt\" secs=[0-9]\{1,2\} "
    echo "$j" | grep -c "relay: pair active"
' 2>/dev/null)

if [ -z "$remote" ]; then
    problems+=("laptop unreachable over ssh ($host)")
else
    mapfile -t r <<<"$remote"
    installed=${r[0]:-?} running=${r[1]:-?} bt=${r[2]:-0} bt_short=${r[3]:-0} relay=${r[4]:-0}
    [ "$installed" = "$aur" ] || problems+=("laptop has $installed, the AUR has $aur")
    [ "${installed%-*}" = "$running" ] || problems+=("installed $installed but the running shell is $running (restart edex-de.service)")
    # Healthy: a handful of Bluetooth sessions a day. The 4.16.0-era bug gave ~800 short ones.
    [ "$bt" -le 50 ] || problems+=("$bt Bluetooth sessions in 24 h ($bt_short under 100 s): see 'link ended' in journalctl --user -u edex-linkd")
fi

ci=$(gh run list -R eDEX-OS/eDEX-DE --branch master --workflow CI --limit 1 \
    --json conclusion --jq '.[0].conclusion' 2>/dev/null)
[ "$ci" = "success" ] || problems+=("CI on master: ${ci:-unknown}")

{
    echo "eDEX watch $(date -Is)"
    echo "AUR: $aur"
    echo "laptop: installed ${installed:-?}, running ${running:-?}"
    echo "edex-linkd 24 h: ${bt:-?} Bluetooth sessions (${bt_short:-?} under 100 s), relay pair active ${relay:-?} times"
    echo "CI master: ${ci:-?}"
    if [ ${#problems[@]} -eq 0 ]; then
        echo "OK"
    else
        printf 'ATTENTION: %s\n' "${problems[@]}"
    fi
} | tee "$report"
ln -sf "$(basename "$report")" "$out/latest.txt"
[ ${#problems[@]} -eq 0 ]
