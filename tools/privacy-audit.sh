#!/usr/bin/env bash
# Privacy audit: make sure no material from the user's private Forester
# trees ends up in tracked files.
#
# Private trees are all `*.tree` files under $FOREST/trees except those whose
# path contains `public`. The script derives from them, at run time:
#   1. tree IDs (file basenames), matched as whole words;
#   2. tags that occur only in private trees, matched as whole words;
#   3. titles (`\title{...}`), matched as fixed strings;
#   4. long text lines, matched as fixed strings.
# Generic words (see GENERIC_* below) are skipped for 1 and 2; for generic
# IDs the script instead looks for paths naming the tree (`trees/<id>.tree`).
# Nothing private is stored in this script.
#
# Usage: tools/privacy-audit.sh [FOREST_DIR]   (default: ~/forest)
# Exit status: 0 clean (or no forest found), 1 hits found.

set -euo pipefail

FOREST="${1:-${FOREST:-$HOME/forest}}"
TREES="$FOREST/trees"
ROOT="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
cd "$ROOT"

if [ ! -d "$TREES" ]; then
  echo "privacy-audit: $TREES not found; nothing to check."
  exit 0
fi

# Words that are tree IDs or tags in the forest but also ordinary vocabulary.
GENERIC_IDS="dashboard finished icebox journal todos index"
GENERIC_TAGS="category-theory daily feature forester handwriting item journal math \
nix nixos nix-darwin home-manager organization paper private todo \
status-done status-in-progress status-pending status-cancelled"
MIN_TITLE=14   # shorter titles are too generic to match meaningfully
MIN_LINE=40    # shorter text lines are too generic to match meaningfully

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

find "$TREES" -name '*.tree' -not -path '*public*' | sort > "$TMP/private-files"
find "$TREES" -name '*.tree' -path '*public*' | sort > "$TMP/public-files"
touch "$TMP/empty"

words() { tr ' ' '\n' <<<"$1" | grep -v '^$' | sort -u; }
words "$GENERIC_IDS" > "$TMP/generic-ids"
words "$GENERIC_TAGS" > "$TMP/generic-tags"

# Files to scan: tracked text files, minus this script.
SELF="tools/privacy-audit.sh"
scan() { # scan <label> <grep flags...> -- patterns file
  local label="$1"; shift
  local out
  out="$(git grep -n -I "$@" -- . ":!$SELF" | cut -c1-200 || true)"
  if [ -n "$out" ]; then
    echo "== $label"
    echo "$out"
    HITS=1
  fi
}
HITS=0

# 1. Tree IDs.
xargs -r -n1 basename < "$TMP/private-files" | sed 's/\.tree$//' | sort -u > "$TMP/ids"
comm -23 "$TMP/ids" "$TMP/generic-ids" > "$TMP/ids-specific"
comm -12 "$TMP/ids" "$TMP/generic-ids" | sed 's|^|trees/|; s|$|.tree|' > "$TMP/ids-generic-paths"
echo "privacy-audit: $(wc -l < "$TMP/private-files") private trees in $TREES"
[ -s "$TMP/ids-specific" ] && scan "private tree IDs" -w -F -f "$TMP/ids-specific"
[ -s "$TMP/ids-generic-paths" ] && scan "paths to private trees" -F -f "$TMP/ids-generic-paths"

# 2. Tags only used in private trees.
tags() { xargs -r grep -ho '\\tag{[^}]*}' < "$1" 2>/dev/null | sed 's/^\\tag{//; s/}$//' | sort -u || true; }
tags "$TMP/private-files" > "$TMP/tags-private"
tags "$TMP/public-files" > "$TMP/tags-public"
comm -23 "$TMP/tags-private" "$TMP/tags-public" | comm -23 - "$TMP/generic-tags" > "$TMP/tags"
[ -s "$TMP/tags" ] && scan "tags used only in private trees" -w -i -F -f "$TMP/tags"

# 3. Titles.
xargs -r grep -ho '\\title{.*}' < "$TMP/private-files" \
  | sed 's/^\\title{//; s/}$//' | awk -v m="$MIN_TITLE" 'length($0) >= m' | sort -u > "$TMP/titles" || true
[ -s "$TMP/titles" ] && scan "private titles" -i -F -f "$TMP/titles"

# 4. Long text lines (not also present in public trees).
lines() { xargs -r cat < "$1" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' | awk -v m="$MIN_LINE" 'length($0) >= m' | sort -u; }
lines "$TMP/private-files" > "$TMP/lines-private"
lines "$TMP/public-files" > "$TMP/lines-public"
comm -23 "$TMP/lines-private" "$TMP/lines-public" > "$TMP/lines"
[ -s "$TMP/lines" ] && scan "long lines from private trees" -F -f "$TMP/lines"

if [ "$HITS" -ne 0 ]; then
  echo "privacy-audit: FAILED"
  exit 1
fi
echo "privacy-audit: clean ($(wc -l < "$TMP/ids-specific") IDs, $(wc -l < "$TMP/tags") tags, $(wc -l < "$TMP/titles") titles, $(wc -l < "$TMP/lines") lines checked)"
