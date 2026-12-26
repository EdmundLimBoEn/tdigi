#!/usr/bin/env bash
# The pinned qt5-websockets recipe needs Git history for pkgver(). Transfer
# only objects. Never restore a Git config, hooks, refs or binary packages.
set -euo pipefail

repo=kde-qtwebsockets
commit=10eb706b24aa05f4ee69c2f2fec99b21994dfe2b
tag=refs/tags/v5.15.19-lts-lgpl
tag_object=cbf8c8a61ce3ea4b6de57885241927a65e8c2cc7

case "$1" in
    save)
        [[ $(git -C "$repo" rev-parse --verify "$tag") == "$tag_object" ]]
        printf '%s\n' "$commit" "$tag_object" | git -C "$repo" pack-objects --stdout --revs
        ;;
    restore)
        [[ ! -e $repo && ! -L $repo ]]
        temp=$(mktemp -d .qt-objects.XXXXXXXX)
        trap 'rm -rf -- "$temp"' EXIT
        git init -q --template= --bare --initial-branch=qt-pin "$temp"
        git -C "$temp" index-pack --stdin --strict >/dev/null
        git -C "$temp" update-ref refs/heads/qt-pin "$commit"
        git -C "$temp" update-ref "$tag" "$tag_object"
        git -C "$temp" merge-base --is-ancestor "$tag" "$commit"
        extra=$(git -C "$temp" fsck --full --strict --unreachable --no-progress)
        [[ -z $extra ]]
        git -C "$temp" remote add origin https://invent.kde.org/qt/qt/qtwebsockets
        mv -T -- "$temp" "$repo"
        trap - EXIT
        ;;
    *) exit 2 ;;
esac
