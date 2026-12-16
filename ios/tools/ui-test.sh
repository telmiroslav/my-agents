#!/bin/bash
# Все тесты iOS на Mac в видимом симуляторе: поднимает здесь тестовый сервер с выдуманными чатами,
# пробрасывает его на Mac обратным туннелем, собирает и запускает юнит- и UI-тесты.
# Аргументы — что запустить, например: ui-test.sh MyAgentsUITests/MyAgentsUITests/test02SidebarAndTranscript
set -euo pipefail
source "$(dirname "$0")/mac-env.sh"
mac_find

# Симулятор: SIM_UDID=… или первый доступный iPhone на Mac (`xcrun simctl list devices`).
SIM_UDID="${SIM_UDID:-}"
PORT=18787
LOCK=/tmp/myagents-ios-ui.lock
SHOTS=/tmp/myagents-uitest-local
FIXTURE_LOG=$(mktemp /tmp/myagents-fixture.XXXXXX)
server_pid=""
tunnel_pid=""
locked=""

cleanup() {
    local result=$?
    trap - EXIT
    set +e
    # Останавливаем только то, что запустили сами.
    [ -n "$tunnel_pid" ] && kill "$tunnel_pid" 2>/dev/null
    [ -n "$server_pid" ] && kill "$server_pid" 2>/dev/null
    [ -n "$locked" ] && rmdir "$LOCK"
    exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

until mkdir "$LOCK" 2>/dev/null; do
    echo "Симулятор занят другим прогоном ($LOCK), жду…" >&2
    sleep 20
done
locked=1

if curl -s -m 1 "http://127.0.0.1:$PORT/api/health" >/dev/null; then
    echo "Порт $PORT уже занят — останавливать чужой процесс не буду." >&2
    exit 1
fi
cd "$MYAGENTS_ROOT"
server_bin=$(cargo test --offline --no-run --message-format=json 2>/dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "my-agents":
        print(m["executable"])
' | tail -1)
MYAGENTS_FIXTURE_PORT=$PORT "$server_bin" ui_fixture_server --ignored --nocapture > "$FIXTURE_LOG" 2>&1 &
server_pid=$!
for _ in $(seq 1 30); do
    grep -q "fixture server ready" "$FIXTURE_LOG" && break
    sleep 1
done
grep -q "fixture server ready" "$FIXTURE_LOG" || { cat "$FIXTURE_LOG" >&2; exit 1; }

"${MAC_SSH[@]}" -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -R "127.0.0.1:$PORT:127.0.0.1:$PORT" "$MAC_HOST" &
tunnel_pid=$!

"$MYAGENTS_ROOT/ios/tools/keep-awake.sh"
"$MYAGENTS_ROOT/ios/tools/mac-build.sh"

set +e
# ssh склеивает аргументы в одну строку, и пустой аргумент пропал бы: вместо пустого — `auto`.
"${MAC_SSH[@]}" "$MAC_HOST" bash -s -- "${SIM_UDID:-auto}" "$MAC_DIR" "$PORT" "$@" <<'REMOTE'
set -uo pipefail
udid="$1"
[ "$udid" = auto ] && udid=""
cd ~/Developer/"$2"
port="$3"
shift 3
if ! mkdir /tmp/myagents-uitest.lock 2>/dev/null; then
    echo 'На Mac уже идёт UI-прогон: /tmp/myagents-uitest.lock' >&2
    exit 1
fi
trap 'rmdir /tmp/myagents-uitest.lock' EXIT
if [ -z "$udid" ]; then
    udid=$(xcrun simctl list devices available -j | python3 -I -c '
import json, sys
devs = [d for rt, ds in json.load(sys.stdin)["devices"].items() if "iOS" in rt for d in ds]
phones = [d for d in devs if d["name"].startswith("iPhone")] or devs
print(phones[-1]["udid"] if phones else "")
')
    [ -n "$udid" ] || { echo 'На Mac нет доступного симулятора iOS' >&2; exit 1; }
fi
curl -s -m 5 "http://127.0.0.1:$port/api/health" >/dev/null || { echo 'Туннель к тестовому серверу не работает' >&2; exit 1; }
xcrun simctl boot "$udid" 2>/dev/null || true
xcrun simctl bootstatus "$udid" -b >/dev/null
# Окно симулятора на экране, чтобы за прогоном можно было смотреть.
# С Xcode 27 симуляторы показывает Device Hub, раньше — приложение Simulator.
open "$(xcode-select -p)/../Applications/DeviceHub.app" 2>/dev/null \
    || open -a Simulator --args -CurrentDeviceUDID "$udid" \
    || echo 'Окно симулятора открыть не удалось (нет графического сеанса у этого пользователя?)'
rm -rf /tmp/myagents-uitest .build-ios/result.xcresult
selectors=()
for name in "$@"; do selectors+=("-only-testing:$name"); done
xcodebuild test-without-building -project MyAgents.xcodeproj -scheme MyAgents \
    -destination "platform=iOS Simulator,id=$udid" -derivedDataPath .build-ios \
    -resultBundlePath .build-ios/result.xcresult -parallel-testing-enabled NO \
    ${selectors[@]+"${selectors[@]}"} > /tmp/myagents-test.log 2>&1
result=$?
grep -E "error:|Test Case.*(passed|failed)|TEST .*(SUCCEEDED|FAILED)|Executed [0-9]+ tests|не появилось|не нашлось" /tmp/myagents-test.log | head -80
[ "$result" -ne 0 ] && tail -40 /tmp/myagents-test.log
exit "$result"
REMOTE
result=$?
set -e
rm -rf "$SHOTS"
mkdir -p "$SHOTS"
scp -q -r -o ConnectTimeout=5 -o BatchMode=yes "$MAC_HOST:/tmp/myagents-uitest/." "$SHOTS/" 2>/dev/null || true
echo "Снимки экранов: $SHOTS"
exit "$result"
