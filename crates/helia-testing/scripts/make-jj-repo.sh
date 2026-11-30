#!/usr/bin/env bash
# Usage: make-jj-repo.sh DIR
# Creates a colocated jj repo at DIR with one described change containing
# src/Main.agda ("line 1".."line 3"), then a new empty working-copy change.
# Prints "<change-id> <commit-id>" of the described change.
set -euo pipefail
dir="$1"
mkdir -p "$dir/src"
cd "$dir"
export JJ_USER=helia JJ_EMAIL=helia@example.net JJ_TIMESTAMP="2026-01-01T00:00:00Z"
export JJ_CONFIG=/dev/null
jj git init --colocate -q 2>/dev/null || jj git init --colocate
printf 'line %s\n' 1 2 3 > src/Main.agda
jj describe -m one -q 2>/dev/null || jj describe -m one
change=$(jj log -r @ --no-graph -T 'change_id' --ignore-working-copy 2>/dev/null || jj log -r @ --no-graph -T 'change_id')
commit=$(jj log -r @ --no-graph -T 'commit_id')
jj new -q 2>/dev/null || jj new
echo "$change $commit"
