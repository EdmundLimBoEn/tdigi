#!/usr/bin/env bash
# Offline. Supply the bare kde-qtwebsockets mirror from the pinned AUR build.
set -euo pipefail
export GIT_ALLOW_PROTOCOL=file GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
helper=$(realpath "$(dirname "$0")/qt-source.sh")
source_repo=$(realpath "$1")
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT

cd "$temp"
repo=kde-qtwebsockets
mkdir cold
ln -s "$source_repo" "cold/$repo"
(cd cold && bash "$helper" save) > qt.pack
head -c -1 qt.pack > truncated.pack
git -C "$source_repo" rev-parse 10eb706b24aa05f4ee69c2f2fec99b21994dfe2b |
    git -C "$source_repo" pack-objects --stdout --revs > no-tag.pack
for pack in truncated.pack no-tag.pack; do
    if bash "$helper" restore < "$pack" 2>/dev/null; then
        exit 1
    fi
    [[ ! -e $repo ]]
done

bash "$helper" restore < qt.pack
[[ $(git -C "$repo" rev-parse HEAD) == 10eb706b24aa05f4ee69c2f2fec99b21994dfe2b ]]
[[ $(git -C "$repo" remote get-url origin) == https://invent.kde.org/qt/qt/qtwebsockets ]]
# Match makepkg's Git archive attributes and the digest in PKGBUILD.
mkdir -p "$repo/info"
printf '%s\n' '* -export-subst -export-ignore' > "$repo/info/attributes"
git -C "$repo" -c core.abbrev=no archive --format tar HEAD |
    sha256sum -c <(echo '1aca4c4be2699a8bfb474525ec407bfbc579e7042664345d5c45ec8eb9cdca2f  -')
git clone -q -s "$repo" src
[[ $(git -C src rev-list --count v5.15.19-lts-lgpl..HEAD) == 2 ]]
