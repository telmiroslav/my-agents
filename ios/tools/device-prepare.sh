#!/bin/bash
# Готовит копию проекта на Mac к установке на настоящий iPhone и открывает её в Xcode:
# остаётся выбрать телефон сверху и нажать Run (подпись по SSH не работает — нужна связка ключей).
# Бесплатная учётка (Personal Team) не подписывает приложения с Push Notifications, поэтому для неё
# в копии на Mac убирается aps-environment и берётся свой Bundle ID. Репозиторий не меняется.
# Не запускать одновременно с ui-test.sh: сборка общая.
set -euo pipefail
source "$(dirname "$0")/mac-env.sh"
mac_find
"$MYAGENTS_ROOT/ios/tools/mac-build.sh"

"${MAC_SSH[@]}" "$MAC_HOST" bash -s -- "$MAC_DIR" <<'REMOTE'
set -euo pipefail
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
command -v xcodegen >/dev/null || { echo "На Mac нет XcodeGen: brew install xcodegen" >&2; exit 1; }
cd ~/Developer/"$1"
team=$(defaults export com.apple.dt.Xcode - | python3 -I -c '
import plistlib, sys
d = plistlib.loads(sys.stdin.buffer.read())
teams = [t for ts in (d.get("IDEProvisioningTeamByIdentifier") or {}).values() for t in ts]
teams.sort(key=lambda t: bool(t.get("isFreeProvisioningTeam")))  # платная, если есть
if teams:
    print(teams[0]["teamID"], "free" if teams[0].get("isFreeProvisioningTeam") else "paid")
')
[ -n "$team" ] || { echo 'В Xcode не добавлен Apple ID: Xcode → Settings → Accounts.' >&2; exit 1; }
read -r team_id kind <<< "$team"

python3 -I - "$team_id" "$kind" <<'PY'
import sys
team, kind = sys.argv[1], sys.argv[2]
text = open("project.yml", encoding="utf-8").read()

def replace(old, new):
    global text
    assert old in text, "в project.yml нет строки: " + old.strip()
    text = text.replace(old, new, 1)

replace("    SWIFT_VERSION:", f'    DEVELOPMENT_TEAM: "{team}"\n    SWIFT_VERSION:')
if kind == "free":
    replace("      properties:\n        aps-environment: development\n", "      properties: {}\n")
    replace("PRODUCT_BUNDLE_IDENTIFIER: com.myagents.ios\n",
            f"PRODUCT_BUNDLE_IDENTIFIER: com.myagents.ios.{team.lower()}\n")
open("project.yml", "w", encoding="utf-8").write(text)
PY

xcodegen generate
# Следующий mac-build.sh пересоздаст обычный проект, и Team не попадёт в репозиторий.
rm -f .build-ios/files.old
open MyAgents.xcodeproj
if [ "$kind" = free ]; then
    echo 'Учётка бесплатная: ставится без push-уведомлений, работает 7 дней, потом Run ещё раз.'
fi
echo "Готово: в Xcode выбери свой iPhone сверху и нажми Run."
REMOTE
