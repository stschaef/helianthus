#!/usr/bin/env bash
# Usage: make-git-repo.sh DIR
# Creates a git repo at DIR with a known two-commit history:
#   commit 1: src/Main.agda = lines "line 1".."line 5" ; tag v1
#   commit 2: appends "line 6", adds README ; branch main, tag v2
# Prints "<commit1> <commit2>".
set -euo pipefail
dir="$1"
mkdir -p "$dir/src"
cd "$dir"
export GIT_AUTHOR_NAME=helia GIT_AUTHOR_EMAIL=helia@example.net GIT_COMMITTER_NAME=helia GIT_COMMITTER_EMAIL=helia@example.net
export GIT_AUTHOR_DATE="2026-01-01T00:00:00Z" GIT_COMMITTER_DATE="2026-01-01T00:00:00Z"
git init -q -b main
printf 'line %s\n' 1 2 3 4 5 > src/Main.agda
git add . && git commit -q -m one && git tag v1
c1=$(git rev-parse HEAD)
printf 'line 6\n' >> src/Main.agda
echo "# readme" > README
git add . && git commit -q -m two && git tag v2
c2=$(git rev-parse HEAD)
echo "$c1 $c2"
