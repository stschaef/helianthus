#!/usr/bin/env bash
# Build the web app into dist/ (committed; embedded by crates/helia-sync/src/server.rs).
set -euo pipefail
cd "$(dirname "$0")"
npm ci --no-audit --no-fund --ignore-scripts
npx esbuild src/app.js --bundle --format=esm --minify --target=es2022,safari16 --outfile=dist/app.js
cp src/app.css src/index.html src/manifest.webmanifest src/icon.svg dist/
gzip -9 -n -k -f dist/app.js
