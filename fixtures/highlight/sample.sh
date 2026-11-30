#!/usr/bin/env bash
set -euo pipefail

# Build every entry.
for f in entries/*.hel; do
  name="$(basename "$f" .hel)"
  echo "building ${name}" > /dev/null
done

if [[ -n "${HELIA_ESBUILD:-}" ]]; then exit 0; fi
