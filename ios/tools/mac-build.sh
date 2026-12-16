#!/bin/bash
# Копирует ios/ на Mac, пересоздаёт проект XcodeGen (когда изменился состав файлов или project.yml),
# собирает приложение вместе с тестами для симулятора и забирает обновлённый project.pbxproj.
set -euo pipefail
source "$(dirname "$0")/mac-env.sh"
mac_find

"${MAC_SSH[@]}" "$MAC_HOST" "mkdir -p ~/Developer/$MAC_DIR"
rsync -az --delete -e "${MAC_SSH[*]}" \
    --exclude '*.xcodeproj' --exclude '.build*' --exclude DerivedData \
    --exclude design-prototype --exclude '*.log' \
    "$MYAGENTS_ROOT/ios/" "$MAC_HOST:Developer/$MAC_DIR/"

"${MAC_SSH[@]}" "$MAC_HOST" bash -s -- "$MAC_DIR" <<'REMOTE'
set -eo pipefail
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
command -v xcodegen >/dev/null || { echo "На Mac нет XcodeGen: brew install xcodegen" >&2; exit 1; }
cd ~/Developer/"$1"
mkdir -p .build-ios
{ find MyAgents MyAgentsTests MyAgentsUITests -type f | sort; cksum project.yml; } > .build-ios/files.new
if ! cmp -s .build-ios/files.new .build-ios/files.old || [ ! -d MyAgents.xcodeproj ]; then
    xcodegen generate
    cp .build-ios/files.new .build-ios/files.old
fi
set +e
xcodebuild build-for-testing -project MyAgents.xcodeproj -scheme MyAgents \
    -destination "generic/platform=iOS Simulator" -derivedDataPath .build-ios > /tmp/myagents-build.log 2>&1
result=$?
grep -E "error:|BUILD (SUCCEEDED|FAILED)" /tmp/myagents-build.log | sort -u | head -60
exit "$result"
REMOTE

scp -q -o ConnectTimeout=5 -o BatchMode=yes \
    "$MAC_HOST:Developer/$MAC_DIR/MyAgents.xcodeproj/project.pbxproj" "$MYAGENTS_ROOT/ios/MyAgents.xcodeproj/project.pbxproj"
