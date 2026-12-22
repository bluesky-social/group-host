#!/bin/sh
# Whether a pull that changes what the host, its console, its MCP tools,
# the command or the lexicons do says so in a change file, as
# AGENTS.md (Versioning) asks: it adds a file under .changeset/, as `knope
# document-change` writes one, or its body says on a line of its own
#
#   Changeset: none
#
# for a change no one running or using them sees. The body is read from
# GitHub as it stands when this runs: a body changed later is read once
# the job runs again. Run by check.yaml on a pull, at its head merged with
# its base:
#
#   harness/changes.sh <base revision> <pull number>

set -eu

base=$1 pull=$2

changed=$(git diff --name-only "$base" HEAD -- \
  crates/group-host/src crates/group-host-mcp/src crates/atgrp/src \
  web/src web/messages lexicons/org)
if [ -z "$changed" ]; then
  echo "nothing anyone uses is changed: no change file needed"
  exit 0
fi
added=$(git diff --name-only --diff-filter=A "$base" HEAD -- '.changeset/*.md')
if [ -n "$added" ]; then
  echo "what people use is changed, and said so in: $added"
  exit 0
fi

# A body written on GitHub's page ends its lines with CRLF.
body=$(gh pr view "$pull" --json body -q .body)
if printf '%s\n' "$body" | tr -d '\r' | grep -qx 'Changeset: none'; then
  echo "what people use is changed, and the pull's body says no change file is needed"
  exit 0
fi

echo "what people use is changed, in:"
printf "%s\n" "$changed" | sed 's/^/  /'
echo "but no change file was added under .changeset/. Add one, as \`knope document-change\` writes one (AGENTS.md, Versioning), or, if no one running or using the host sees the change, say \`Changeset: none\` on a line of the pull's body, then run this job again: gh run rerun ${GITHUB_RUN_ID:-<run>} --failed"
exit 1
