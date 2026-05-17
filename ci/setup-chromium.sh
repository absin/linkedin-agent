#!/usr/bin/env bash
# Download a pinned Chrome for Testing build into ./artifacts/chromium/.
# See docs/architecture-spec.md §4.2 and docs/tech-spec.md §2 (CHROMIUM_PATH).

set -euo pipefail

# Pinned version. Bump alongside the manifest pipeline (architecture-spec §9).
CHROMIUM_VERSION="${CHROMIUM_VERSION:-131.0.6778.85}"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  PLATFORM="linux64";   BIN_REL="chrome-linux64/chrome" ;;
  Darwin-arm64)  PLATFORM="mac-arm64"; BIN_REL="chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing" ;;
  Darwin-x86_64) PLATFORM="mac-x64";   BIN_REL="chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing" ;;
  *) echo "unsupported platform: $(uname -s)-$(uname -m)"; exit 1 ;;
esac

DEST="artifacts/chromium"
URL="https://storage.googleapis.com/chrome-for-testing-public/${CHROMIUM_VERSION}/${PLATFORM}/chrome-${PLATFORM}.zip"

mkdir -p "${DEST}"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

echo "downloading Chrome for Testing ${CHROMIUM_VERSION} (${PLATFORM})"
curl -fsSL "${URL}" -o "${TMP}/chrome.zip"
unzip -q "${TMP}/chrome.zip" -d "${DEST}"

BIN_PATH="${DEST}/${BIN_REL}"
if [[ ! -x "${BIN_PATH}" ]]; then
  echo "expected binary not found or not executable: ${BIN_PATH}" >&2
  exit 1
fi

echo
echo "Chrome for Testing installed at:"
echo "  ${PWD}/${BIN_PATH}"
echo
echo "Set this in your .env:"
echo "  CHROMIUM_PATH=${PWD}/${BIN_PATH}"
