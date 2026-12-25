#!/bin/sh
# Usage: make-update-manifest.sh <setup.exe> <version> <notes> > update.json
# Then create a GitHub Release in 0xAstrophile/whatsapp-dual tagged
# v<version> and upload BOTH the setup .exe and update.json as assets.
# Installed apps fetch:
#   https://github.com/0xAstrophile/whatsapp-dual/releases/latest/download/update.json
set -eu
SETUP="$1"; VERSION="$2"; NOTES="${3:-}"
SHA=$(sha256sum "$SETUP" | cut -d' ' -f1)
FILE=$(basename "$SETUP")
cat <<JSON
{
  "version": "$VERSION",
  "url": "https://github.com/0xAstrophile/whatsapp-dual/releases/download/v$VERSION/$FILE",
  "sha256": "$SHA",
  "notes": "$NOTES"
}
JSON
