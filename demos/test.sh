#!/usr/bin/env bash
# Run the demo widgets' node tests: each test/*.test.ts is bundled with
# esbuild (no node_modules needed) and run with `node --test`.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
ESBUILD="${HELIA_ESBUILD:-$(command -v esbuild || echo /nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild)}"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
files=()
for t in "$here"/test/*.test.ts; do
  name="$(basename "$t" .ts)"
  if [ "$#" -gt 0 ] && [[ ! " $* " == *" $name "* ]] && [[ ! " $* " == *" ${name%.test} "* ]]; then continue; fi
  "$ESBUILD" "$t" --bundle --platform=node --format=esm --target=node18 --log-level=warning \
    --outfile="$out/$name.mjs"
  files+=("$out/$name.mjs")
done
HELIA_DEMOS_ROOT="$here/.." node --test "${files[@]}"
