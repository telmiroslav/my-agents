#!/bin/bash
# Снимает с чистого тестового сервера ответы для юнит-тестов (ios/MyAgentsTests/Fixtures).
# Запускать после изменения протокола в src/remote.
set -euo pipefail
cd "$(dirname "$0")/../.."
PORT="${MYAGENTS_FIXTURE_PORT:-18788}"
TOKEN=0000000000000000000000000000000000000000000000000000000000000001
base="http://127.0.0.1:$PORT"

if curl -s -m 1 "$base/api/health" >/dev/null; then
    echo "Порт $PORT занят: снимать с чужого или старого сервера нельзя." >&2
    exit 1
fi
log=$(mktemp /tmp/myagents-fixtures.XXXXXX)
server_bin=$(cargo test --offline --no-run --message-format=json 2>/dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "my-agents":
        print(m["executable"])
' | tail -1)
MYAGENTS_FIXTURE_PORT=$PORT "$server_bin" ui_fixture_server --ignored --nocapture > "$log" 2>&1 &
server_pid=$!
trap 'kill "$server_pid" 2>/dev/null || true' EXIT
# Сервер отвечает раньше, чем получает данные: ждём его сообщения о готовности.
for _ in $(seq 1 30); do
    grep -q "fixture server ready" "$log" && break
    sleep 1
done
grep -q "fixture server ready" "$log" || { cat "$log" >&2; exit 1; }

for pair in "state|/api/state" "chat_demo|/api/chats/demo" "chat_approve|/api/chats/approve" \
    "chat_ask|/api/chats/ask" "chat_options|/api/chats/options" "about|/api/about" "commands|/api/commands?provider=claude"; do
    curl -sf -m 5 -H "Authorization: Bearer $TOKEN" "$base${pair#*|}" \
        | python3 -I -m json.tool --no-ensure-ascii > "ios/MyAgentsTests/Fixtures/${pair%%|*}.json"
done
echo "Фикстуры обновлены."
