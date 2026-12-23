#!/usr/bin/env bash
# Fails if any commit reachable from the given revision (default: HEAD) credits an
# AI tool as author, committer or co-author. Mentioning a tool in prose is fine.
set -euo pipefail
rev="${1:-HEAD}"
if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  echo "error: full history needed (checkout with fetch-depth: 0)" >&2
  exit 2
fi
trailer='^[[:space:]]*(co-authored-by:.*(anthropic|claude|codebuff)|(🤖[[:space:]]*)?generated with .*(claude|codebuff))'
identity='@(anthropic|codebuff)\.com>'
found="$({
  git log "$rev" -i -E --grep="$trailer" --format='%h %an: %s'
  git log "$rev" -i -E --author="$identity" --format='%h %an: %s'
  git log "$rev" -i -E --committer="$identity" --format='%h %an: %s'
} | sort -u)"
if [ -n "$found" ]; then
  echo "These commits credit an AI tool. Remove the attribution lines from their messages:"
  echo "$found"
  exit 1
fi
echo "No AI attribution found."
