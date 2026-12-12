#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="${HOME}/.weslack/bin"
mkdir -p "${OUT_DIR}"
chmod 700 "${HOME}/.weslack" "${OUT_DIR}"

if ! command -v swiftc >/dev/null 2>&1; then
  echo "swiftc not found; skipping macOS native helper build" >&2
  exit 1
fi

echo "Building weslack-asr-macos (On-Device SFSpeechRecognizer)..."
swiftc -O "${SCRIPT_DIR}/macos-asr.swift" -o "${OUT_DIR}/weslack-asr-macos"
chmod 700 "${OUT_DIR}/weslack-asr-macos"

echo "Building weslack-ocr-macos (On-Device Apple Vision OCR)..."
swiftc -O "${SCRIPT_DIR}/macos-ocr.swift" -o "${OUT_DIR}/weslack-ocr-macos"
chmod 700 "${OUT_DIR}/weslack-ocr-macos"

echo "Done: ${OUT_DIR}/weslack-asr-macos and ${OUT_DIR}/weslack-ocr-macos"
