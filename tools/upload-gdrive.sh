#!/usr/bin/env bash
set -euo pipefail

# Upload local dist/ artifacts to Google Drive via rclone.
# Usage:
#   ./tools/upload-gdrive.sh [source_dir] [remote_path]
# Example:
#   ./tools/upload-gdrive.sh dist gdrive:Ephemeris/releases/v1.0.0-rc.2

SRC_DIR="${1:-dist}"
REMOTE_DEST="${2:-gdrive:Ephemeris/releases/v1.0.0-rc.2}"

if ! command -v rclone >/dev/null 2>&1; then
  echo "Error: rclone is not installed." >&2
  exit 1
fi

if [ ! -d "${SRC_DIR}" ]; then
  echo "Error: source directory '${SRC_DIR}' does not exist." >&2
  exit 1
fi

echo "Uploading artifacts from '${SRC_DIR}' to '${REMOTE_DEST}'..."
rclone copy "${SRC_DIR}" "${REMOTE_DEST}" \
  --include "*.zip" \
  --include "*.tar.gz" \
  --include "*.ephpack" \
  --include "*.sha256" \
  --transfers 2 \
  --retries 3 \
  --low-level-retries 10 \
  --progress

echo ""
echo "Remote files in ${REMOTE_DEST}:"
rclone lsl "${REMOTE_DEST}"
