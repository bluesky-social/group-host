#!/bin/sh
# Whether a pull that changes the console's source shows what it looks
# like, as AGENTS.md (The console) asks: its body has a picture, as `just
# pictures` prints them or as GitHub's page attaches one, or says on a line
# of its own
#
#   Pictures: none
#
# for a change that draws nothing differently. The body is read from GitHub
# as it stands when this runs: a body changed later is read once the job
# runs again. Run by check.yaml on a pull, at its head merged with its base:
#
#   harness/pictured.sh <base revision> <pull number>

set -eu

base=$1 pull=$2

changed=$(git diff --name-only "$base" HEAD -- web/src)
if [ -z "$changed" ]; then
  echo "the console's source is as it was: no pictures needed"
  exit 0
fi

# A body written on GitHub's page ends its lines with CRLF.
body=$(gh pr view "$pull" --json body -q .body | tr -d '\r')
if printf '%s\n' "$body" | grep -qE '!\[[^]]*\]\(|<img |github\.com/user-attachments/assets/'; then
  echo "the console's source is changed, and the pull's body shows it"
  exit 0
fi
if printf '%s\n' "$body" | grep -qx 'Pictures: none'; then
  echo "the console's source is changed, and the pull's body says it looks the same"
  exit 0
fi

echo "the console's source is changed, in:"
printf "%s\n" "$changed" | sed 's/^/  /'
echo "but the pull's body has no picture. Draw each state it changes, before and after, with \`just pictures\` (docs/development.md, A pull's pictures) and paste what it prints, or, if nothing looks different, say \`Pictures: none\` on a line of the body, then run this job again: gh run rerun ${GITHUB_RUN_ID:-<run>} --failed"
exit 1
