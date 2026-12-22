#!/usr/bin/env bash
# Cuts the workspace's next release from main's change files, as whoever
# `gh` is signed in as, or as release-pull.yaml's token on each push to
# main:
#
#   deploy/release.sh [--dry-run]
#
# When main has change files, it makes the release at main's tip, in a
# worktree of its own: `knope release --override-version <version>`,
# committed as `Release <version>`, force-pushed to release/next, and the
# pull of that title opened, or the open one brought up to date. Landing
# that pull is the release, which release.yaml publishes and tags.
#
# The version is worked out here, not by knope: a change file's `minor` or
# `major` bumps 0.x's minor, where knope would bump the patch, and a
# `patch` the patch; from 1.0 on, each bumps its own part. A pull already
# holding main's change files, and still merging with main, is left as it
# is, so its checks run again only when what it releases changes.
#
# With --dry-run it makes the release commit and prints the pull's body,
# pushing nothing.

set -euo pipefail
cd "$(dirname "$0")/.."

export GH_REPO=bluesky-social/group-host
REMOTE=https://github.com/$GH_REPO.git
BRANCH=release/next
dry=
case "${1:-}" in
  --dry-run) dry=1 ;;
  "") ;;
  *) sed -n '6p' "$0" >&2; exit 2 ;;
esac
command -v knope >/dev/null || { echo "needs knope (https://knope.tech): cargo install knope" >&2; exit 1; }

root=$PWD
git fetch -q "$REMOTE" main
main=$(git rev-parse FETCH_HEAD)
current=$(git show "$main:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)

tree=$(mktemp -d)
trap 'git -C "$root" worktree remove --force "$tree"' EXIT
git worktree add -q --detach "$tree" "$main"
cd "$tree"

set -- .changeset/*.md
if [ ! -e "$1" ]; then
  echo "no change files on main: nothing to release"
  exit 0
fi
count=$#
bumps=$(sed -n 's/^default: *//p' "$@")
IFS=. read -r major minor patch <<< "$current"
if echo "$bumps" | grep -qx major && [ "$major" != 0 ]; then
  version=$((major + 1)).0.0
elif echo "$bumps" | grep -qxE 'major|minor'; then
  version=$major.$((minor + 1)).0
else
  version=$major.$minor.$((patch + 1))
fi

knope release --override-version "$version"
git commit -aqm "Release $version"
at=$(echo "$main" | cut -c1-12)
notes=$(awk -v v="$version" '/^## / { on = ($2 == v); next } on' CHANGELOG.md)
body=$(mktemp)
cat > "$body" <<EOF
Releases group-host $version, from the $count change files on main: its changelog is below. Merging this pull releases it: the \`release\` workflow then publishes its image and tags it \`v$version\`. Until then, the \`release-pull\` workflow brings this pull up to date as more change files land.

<details>
<summary>deploy/release.sh</summary>

## What changes

group-host $version, as \`knope release --override-version $version\` makes it from main at $at: the workspace version from $current to $version in Cargo.toml and the crates' Cargo.lock entries, which \`/xrpc/_health\` and the MCP server's \`serverInfo\` name once it is deployed, the version's CHANGELOG.md section, and the change files removed.

$notes

## Why

A version names what the host, the console and the command do for those who run and use them. A 0.x minor change bumps the minor here, where knope alone would bump the patch.

## How it was checked

The build and tests are left to CI.

</details>
EOF

if [ -n "$dry" ]; then
  cat "$body"
  exit 0
fi

pull=$(gh pr list --head "$BRANCH" --base main --state open --json number -q '.[].number')
if [ -n "$pull" ] && git fetch -q "$REMOTE" "refs/heads/$BRANCH" &&
  [ "$(git rev-parse "FETCH_HEAD^:.changeset")" = "$(git rev-parse "$main:.changeset")" ] &&
  git merge-tree --write-tree "$main" FETCH_HEAD > /dev/null; then
  echo "#$pull releases main's change files already and merges with main: nothing to push"
  exit 0
fi
git push -q --force "$REMOTE" "HEAD:refs/heads/$BRANCH"
if [ -z "$pull" ]; then
  gh pr create --base main --head "$BRANCH" --title "Release $version" --body-file "$body"
else
  gh pr edit "$pull" --title "Release $version" --body-file "$body"
fi
# A workflow's token starts no checks by opening or pushing to a pull, but
# may ask for them: those that read what a release changes.
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  for check in check test e2e; do gh workflow run "$check.yaml" --ref "$BRANCH"; done
fi
