#!/bin/bash
# For test machines without system integrity protection only: answers the
# questions macOS would ask the user about the app in "dist".
set -euo pipefail
cd "$(dirname "$0")/.."
csrutil status
sw_vers
id=io.github.phpcarry32.voice-translate
bin=$(mktemp)
codesign -d -r- "dist/Voice Translate.app" 2>/dev/null |
  sed -n 's/^#* *designated => //p' | tee /dev/stderr | csreq -r- -b "$bin"
req=$(xxd -p "$bin" | tr -d '\n')
user="$HOME/Library/Application Support/com.apple.TCC/TCC.db"
system="/Library/Application Support/com.apple.TCC/TCC.db"
allow() {
  sudo sqlite3 "$1" "INSERT OR REPLACE INTO access
    (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags)
    VALUES ('$2', '$id', 0, 2, 3, 1, X'$req', 0);"
}
allow "$user" kTCCServiceMicrophone
allow "$system" kTCCServiceAccessibility
sudo sqlite3 "$system" "SELECT service, client, auth_value FROM access;"
sudo killall tccd
sleep 1
