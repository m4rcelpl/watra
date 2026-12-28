# For the other tools, not to be run. Finds the board and listens to it. `port` may be set already.
port=${port:-$(ls /dev/cu.usbmodem* /dev/ttyACM* 2>/dev/null | head -n 1)}
[ -n "$port" ] || { echo "No board found. A sleeping one is found when it wakes up, or in boot mode: hold BOOT, press RESET" >&2; exit 1; }
if command -v lsof >/dev/null && lsof "$port" >/dev/null 2>&1; then
    echo "$port is in use. Stop the hub first." >&2
    exit 1
fi
tmp=$(mktemp -d)
trap 'stop_listening; rm -rf "$tmp"' EXIT

# Writes what the board says to $tmp/log. The port goes away for a moment with every restart.
# Not with espflash: it would restart the board itself.
listen() {
    (
        while [ ! -e "$tmp/stop" ]; do
            { stty raw -echo; cat; } <"$port" >>"$tmp/log" || true
            sleep 0.1
        done
    ) 2>/dev/null &
    listener=$!
}
listener=
stop_listening() {
    [ -n "$listener" ] || return 0
    touch "$tmp/stop"
    pkill -P "$listener" 2>/dev/null || true
    wait "$listener" 2>/dev/null || true
    listener=
}
