#!/usr/bin/env bash
# Usage: make-bare-remote.sh WORKDIR BAREDIR
# Clones the git repo WORKDIR into a bare repo at BAREDIR; prints file:// URL.
set -euo pipefail
git clone -q --bare "$1" "$2"
echo "file://$(cd "$2" && pwd)"
