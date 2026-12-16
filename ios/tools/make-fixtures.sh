#!/bin/bash
# Снимает с чистого тестового сервера ответы для юнит-тестов (ios/MyAgentsTests/Fixtures).
# Запросы идут тем же зашифрованным каналом, что у телефона (тест `dump_ios_fixtures`).
# Запускать после изменения протокола в src/remote.
set -euo pipefail
cd "$(dirname "$0")/../.."
PORT="${MYAGENTS_FIXTURE_PORT:-18788}"

if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then
    echo "Порт $PORT занят: снимать с чужого или старого сервера нельзя." >&2
    exit 1
fi
raw=$(mktemp -d /tmp/myagents-fixtures.XXXXXX)
trap 'rm -rf "$raw"' EXIT
if ! MYAGENTS_FIXTURE_PORT=$PORT MYAGENTS_FIXTURE_OUT="$raw" \
    cargo test --offline --quiet dump_ios_fixtures -- --ignored --exact remote::fixture_server::dump_ios_fixtures \
    > "$raw/log.txt" 2>&1; then
    cat "$raw/log.txt" >&2
    exit 1
fi

for file in "$raw"/*.json; do
    python3 -I -m json.tool --no-ensure-ascii "$file" > "ios/MyAgentsTests/Fixtures/$(basename "$file")"
done
echo "Фикстуры обновлены."
