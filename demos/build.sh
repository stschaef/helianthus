#!/usr/bin/env bash
# Build the interactive demos.
#
#   demos/build.sh            widgets only (esbuild; no network, no npm)
#   demos/build.sh wasm       also rebuild base/assets/helia.wasm (needs the wasm toolchain:
#                             nix develop .#wasm -c demos/build.sh wasm)
#
# Outputs (committed build artifacts):
#   base/assets/helia.wasm          crates/helia-wasm, size-optimized (profile `wasm`, wasm-opt -Oz if present)
#   base/assets/playground.js    @base/playground widget
#   fixtures/demos/assets/stlc.js, ll1.js   the STLC and LL(1) widgets
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
ESBUILD="${HELIA_ESBUILD:-$(command -v esbuild || echo /nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild)}"

bundle() { # entry out
  "$ESBUILD" "$1" --bundle --format=esm --platform=browser --target=es2020,safari15 --minify \
    --legal-comments=none --charset=utf8 --log-level=warning --outfile="$2"
  echo "  $(realpath --relative-to="$root" "$2")  $(wc -c < "$2") bytes"
}

if [ "${1:-}" = "wasm" ]; then
  echo "helia.wasm:"
  target="${CARGO_TARGET_DIR:-$root/target}"
  # Panic locations embed source paths; keep the builder's home and checkout out of the module.
  remap="--remap-path-prefix=$root=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=~/.cargo --remap-path-prefix=$HOME=~"
  (cd "$root" && RUSTFLAGS="${RUSTFLAGS:-} $remap" cargo build -p helia-wasm --target wasm32-unknown-unknown --profile wasm)
  wasm="$target/wasm32-unknown-unknown/wasm/helia_wasm.wasm"
  if command -v wasm-opt >/dev/null; then
    wasm-opt -Oz --strip-debug --strip-producers --enable-bulk-memory --enable-nontrapping-float-to-int \
      --enable-sign-ext --enable-mutable-globals "$wasm" -o "$root/base/assets/helia.wasm"
  else
    echo "  (wasm-opt not found: copying the unoptimized module)"
    cp "$wasm" "$root/base/assets/helia.wasm"
  fi
  echo "  base/assets/helia.wasm  $(wc -c < "$root/base/assets/helia.wasm") bytes"
fi

echo "widgets:"
mkdir -p "$root/base/assets" "$root/fixtures/demos/assets"
bundle "$here/src/playground/index.ts" "$root/base/assets/playground.js"
bundle "$here/src/stlc/index.ts" "$root/fixtures/demos/assets/stlc.js"
bundle "$here/src/ll1/index.ts" "$root/fixtures/demos/assets/ll1.js"
