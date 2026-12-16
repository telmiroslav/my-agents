#!/bin/bash
# Не даёт Mac уснуть 8 часов.
set -euo pipefail
source "$(dirname "$0")/mac-env.sh"
mac_find
"${MAC_SSH[@]}" "$MAC_HOST" 'pgrep -x caffeinate >/dev/null || (nohup caffeinate -dimsu -t 28800 >/dev/null 2>&1 &)'
