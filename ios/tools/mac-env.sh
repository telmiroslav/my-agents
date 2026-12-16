#!/bin/bash
# Общее для скриптов сборки iOS на удалённом Mac, подключается через `source`.
#
# Mac задаётся SSH-хостом (по умолчанию `mac`). Проще всего завести алиас в ~/.ssh/config:
#   Host mac
#       HostName 192.168.1.50
#       User you
# Другой хост можно указать явно: MAC_HOST=user@my-mac.local ./ios/tools/ui-test.sh
# На Mac нужны Xcode и XcodeGen (`brew install xcodegen`), вход по SSH-ключу без пароля.
MYAGENTS_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MAC_HOST="${MAC_HOST:-mac}"
MAC_DIR="${MAC_DIR:-my-agents-ios}"
MAC_SSH=(ssh -o ConnectTimeout=5 -o BatchMode=yes)

mac_find() {
    if "${MAC_SSH[@]}" "$MAC_HOST" true 2>/dev/null; then
        return 0
    fi
    echo "Mac не отвечает по SSH ($MAC_HOST). Задайте MAC_HOST=… или алиас в ~/.ssh/config." >&2
    return 1
}
