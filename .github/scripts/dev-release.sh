#!/usr/bin/env bash
# Republishes a build from `dev` on a pre-release with a fixed tag, so each asset keeps one link,
# https://github.com/<repo>/releases/download/<tag>/<name>, that always serves the latest dev
# build (docs/install.md, The latest dev builds). The tag moves to the built commit. A
# pre-release never becomes the latest release, which is all `twr update`, install.sh and the
# desktop app's updater read.
#
#   dev-release.sh <tag> <title> <description> <file>=<asset name>...
#
# <description> starts the release notes ("The Android app's debug APK"). The environment gives
# GH_TOKEN (contents: write), GH_REPO, SHA (the built commit) and RUN_URL (the run that built it).
# A build of a commit older than the one the tag is on (a slower run of an earlier push) is not
# published, so the links never go back.
set -euo pipefail

if [ $# -lt 4 ]; then
    echo "usage: dev-release.sh <tag> <title> <description> <file>=<asset name>..." >&2
    exit 2
fi
tag=$1 title=$2 description=$3
shift 3
: "${GH_TOKEN:?}" "${GH_REPO:?}" "${SHA:?}" "${RUN_URL:?}"

stage=$(mktemp -d)
for pair in "$@"; do
    src=${pair%%=*} name=${pair#*=}
    if [ "$src" = "$pair" ] || [ -z "$name" ] || [[ $name == */* ]]; then
        echo "dev-release.sh: '$pair' is not <file>=<asset name>" >&2
        exit 2
    fi
    if [ ! -f "$src" ]; then
        echo "dev-release.sh: $src is missing" >&2
        exit 1
    fi
    cp "$src" "$stage/$name"
done

notes="$description, built from \`dev\` at $SHA ([run]($RUN_URL)) and replaced by each newer build. Not a release: [docs/install.md](https://github.com/$GH_REPO/blob/dev/docs/install.md#the-latest-dev-builds) installs it."

if current=$(gh api "repos/$GH_REPO/git/ref/tags/$tag" --jq .object.sha 2> /dev/null); then
    if [ "$current" != "$SHA" ]; then
        status=$(gh api "repos/$GH_REPO/compare/$current...$SHA" --jq .status)
        if [ "$status" = behind ]; then
            echo "$tag is on $current, newer than $SHA: leaving it"
            exit 0
        fi
        gh api -X PATCH "repos/$GH_REPO/git/refs/tags/$tag" -f sha="$SHA" -F force=true > /dev/null
    fi
fi
if gh release view "$tag" > /dev/null 2>&1; then
    gh release edit "$tag" --prerelease --latest=false --title "$title" --notes "$notes"
else
    gh release create "$tag" --prerelease --latest=false --target "$SHA" --title "$title" --notes "$notes"
fi
gh release upload "$tag" "$stage"/* --clobber
for asset in "$stage"/*; do
    echo "https://github.com/$GH_REPO/releases/download/$tag/${asset##*/}"
done
