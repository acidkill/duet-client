#!/usr/bin/env bash
set -euo pipefail

engine="$(realpath "${1:-engine/target/debug/duet-engine}")"
fixture="$(mktemp -d)"
trap 'rm -rf -- "$fixture"' EXIT
export XDG_DATA_HOME="$fixture/data" XDG_DATA_DIRS="$fixture/system" XDG_RUNTIME_DIR="$fixture/runtime"
mkdir -p "$XDG_DATA_HOME/dbus-1/services" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

timeout 40s dbus-run-session -- bash -s "$engine" <<'ISOLATED_BUS'
set -euo pipefail
engine="$1"
# An isolated smoke test must never use the real screen portal or USB device.
unset WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE
svc=io.github.acidkill.DuetLinux1
path=/io/github/acidkill/DuetLinux1
server_pid=
activatable_pid=

exec {watch_fd}< <(exec "$engine" watch)
watch_pid=$!
exec {details_fd}< <(exec "$engine" watch --details)
details_pid=$!

cleanup() {
    for pid in "$server_pid" "$watch_pid" "$details_pid" "$activatable_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || :
            wait "$pid" 2>/dev/null || :
        fi
    done
}
trap cleanup EXIT

watch_line() {
    local fd="$1" expected="$2" line
    if ! IFS= read -r -t 5 line <&"$fd"; then
        echo "watch did not emit $expected" >&2
        return 1
    fi
    if [[ "$line" != "$expected" ]]; then
        echo "watch emitted $line, expected $expected" >&2
        return 1
    fi
}

state() {
    watch_line "$watch_fd" "$1"
    watch_line "$details_fd" "$1 $2"
}

serve() {
    "$engine" serve &
    server_pid=$!
    for _ in {1..50}; do
        if [[ "$("$engine" status)" == "idle none" ]]; then return 0; fi
        sleep 0.05
    done
    echo "engine did not acquire its session bus name" >&2
    return 1
}

start_fails() {
    "$engine" "$1"
    state connecting none
    state error session-failed
    [[ "$("$engine" status)" == "error session-failed" ]]
}

state idle engine-unavailable
[[ "$("$engine" status)" == "idle engine-unavailable" ]]
"$engine" disconnect
serve
watch_line "$details_fd" "idle none"

duplicate_rc=0
duplicate="$(timeout 3s "$engine" serve 2>&1)" || duplicate_rc=$?
[[ "$duplicate_rc" == 1 ]]
[[ "$duplicate" == *"owning the Duet Linux session bus name"* ]]

if invalid="$(busctl --user call "$svc" "$path" "$svc" Start s invalid 2>&1)"; then
    echo "the engine accepted an invalid mode" >&2
    exit 1
fi
[[ "$invalid" == *"expected clone or extend"* ]]
[[ "$("$engine" status)" == "idle none" ]]

start_fails clone
start_fails extend
"$engine" disconnect
state idle none
"$engine" disconnect
[[ "$("$engine" status)" == "idle none" ]]
start_fails extend

kill "$server_pid"
wait "$server_pid"
server_pid=
state idle engine-unavailable
[[ "$("$engine" status)" == "idle engine-unavailable" ]]
serve
watch_line "$details_fd" "idle none"
start_fails clone
kill -0 "$watch_pid" "$details_pid"

kill "$server_pid"
wait "$server_pid"
server_pid=
state idle engine-unavailable

printf '[D-BUS Service]\nName=%s\nExec=/usr/bin/touch %s\n' "$svc" "$XDG_DATA_HOME/activated" \
    > "$XDG_DATA_HOME/dbus-1/services/$svc.service"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig
exec {activatable_fd}< <(exec "$engine" watch --details)
activatable_pid=$!
watch_line "$activatable_fd" "idle engine-activatable"
[[ "$("$engine" status)" == "idle engine-unavailable" ]]
[[ ! -e "$XDG_DATA_HOME/activated" ]]
printf 'PASS: classic and detailed watch, owner loss and restart, error detail, and dormant D-Bus activation discovery\n'
ISOLATED_BUS
