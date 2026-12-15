#!/bin/sh
# Make your Hatchling Desktop mascot play a move (macOS).
#   ./hatchling-move.sh celebrate
# Reads the port and token from the app's config.json. Exits quietly if the app is not running.
MOVE="${1:-celebrate}"
CFG="$HOME/Library/Application Support/com.get-hatchling.desktop/config.json"
[ -f "$CFG" ] || exit 0
PORT=$(plutil -extract hookPort raw -o - "$CFG" 2>/dev/null) || exit 0
TOKEN=$(plutil -extract hookToken raw -o - "$CFG" 2>/dev/null) || exit 0
curl -s -m 2 -o /dev/null -X POST "http://127.0.0.1:$PORT/move/$MOVE" -H "x-token: $TOKEN" || true
