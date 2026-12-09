#!/bin/sh
# Check (and optionally fix) the Mac's own security settings (docs/PLAN.md, "Infra and
# hardening of the Mac").
#
#   infra/macos/harden.sh               report only; changes nothing (sudo shows more)
#   sudo infra/macos/harden.sh apply    turn on what can be turned on from a script
#
# `apply` turns on the firewall and stealth mode, stops sleep on mains power, and turns
# on automatic security updates. FileVault is reported but never changed here: turn it
# on in System Settings, where you see and save the recovery key yourself.
set -u

PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH

FW=/usr/libexec/ApplicationFirewall/socketfilterfw
SU_PREFS=/Library/Preferences/com.apple.SoftwareUpdate
failures=0

ok() { printf '  ok    %s\n' "$*"; }
bad() {
    printf '  FIX   %s\n' "$*"
    failures=$((failures + 1))
}
note() { printf '  note  %s\n' "$*"; }

check() {
    echo "Disk"
    if fdesetup status | grep -q 'FileVault is On'; then
        ok "FileVault is on"
    else
        bad "FileVault is off: System Settings > Privacy & Security > FileVault"
    fi
    note "with FileVault, the Mac waits for a password after a power cut, so the site shows its FAQ until you log in"

    echo "Firewall"
    if "$FW" --getglobalstate | grep -q enabled; then ok "firewall on"; else bad "firewall off"; fi
    if "$FW" --getstealthmode | grep -qE 'enabled|is on'; then ok "stealth mode on"; else bad "stealth mode off"; fi

    echo "Power"
    sleep_ac=$(pmset -g custom | awk '/^AC Power/ {ac = 1} /^Battery Power/ {ac = 0} ac && $1 == "sleep" {print $2}')
    if [ "${sleep_ac:-}" = 0 ]; then
        ok "never sleeps on mains power"
    else
        bad "sleeps after ${sleep_ac:-?} min on mains power"
    fi
    note "a closed laptop lid still sleeps the Mac (unless an external display is attached)"

    echo "Updates"
    # A missing key means macOS's default, which is on for all four.
    for key in AutomaticCheckEnabled AutomaticDownload CriticalUpdateInstall ConfigDataInstall; do
        case $(defaults read "$SU_PREFS" "$key" 2>/dev/null) in
            0) bad "$key is off" ;;
            1) ok "$key" ;;
            *) ok "$key (macOS default: on)" ;;
        esac
    done
    if [ "$(defaults read "$SU_PREFS" AutomaticallyInstallMacOSUpdates 2>/dev/null)" = 1 ]; then
        note "macOS updates install themselves (the Mac restarts on its own)"
    else
        note "macOS updates wait for you: install them from System Settings"
    fi
    note "keep Ollama and cloudflared current: brew upgrade ollama cloudflared, then sudo infra/macos/install.sh services"

    echo "Listening sockets"
    if [ "$(id -u)" -ne 0 ]; then
        note "run with sudo to list every process's sockets"
    fi
    exposed=$(lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null |
        awk 'NR > 1 && $9 !~ /^(127\.0\.0\.1|\[::1\]|localhost):/ {print $1 " " $9}' | sort -u)
    if [ -z "$exposed" ]; then
        ok "nothing listens beyond loopback"
    else
        note "listening beyond loopback (the firewall and your router must keep these closed):"
        printf '%s\n' "$exposed" | sed 's/^/          /'
    fi
    if lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null | awk 'NR > 1 {print $9}' |
        grep -Eq '^(\*|0\.0\.0\.0|\[::\]):(8080|11434|11435)$'; then
        bad "the API or Ollama listens on every interface: it must be 127.0.0.1 only"
    fi
}

apply() {
    [ "$(id -u)" -eq 0 ] || {
        echo "harden.sh: apply needs sudo" >&2
        exit 1
    }
    "$FW" --setglobalstate on >/dev/null
    "$FW" --setstealthmode on >/dev/null
    pmset -c sleep 0
    for key in AutomaticCheckEnabled AutomaticDownload CriticalUpdateInstall ConfigDataInstall; do
        defaults write "$SU_PREFS" "$key" -bool true
    done
    echo "Applied. Checking again:"
}

case ${1:-check} in
    check) ;;
    apply) apply ;;
    *)
        echo "usage: $0 [check|apply]" >&2
        exit 2
        ;;
esac
check
echo
if [ "$failures" -eq 0 ]; then
    echo "All checks pass."
else
    echo "$failures to fix."
    exit 1
fi
