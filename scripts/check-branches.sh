#!/usr/bin/env bash
# Compile the combined changes of independent, trusted local branches.
set -euo pipefail

if (( $# < 3 )); then
    echo "Usage: $0 BASE TIP TIP [TIP ...]" >&2
    exit 2
fi
export GIT_NO_LAZY_FETCH=1
base=$(git rev-parse --verify --end-of-options "$1^{commit}")
shift
tips=()
for ref in "$@"; do
    tip=$(git rev-parse --verify --end-of-options "$ref^{commit}")
    if [[ "$tip" == "$base" ]] || ! git merge-base --is-ancestor "$base" "$tip"; then
        echo "$ref must be ahead of $base" >&2
        exit 2
    fi
    if [[ " ${tips[*]} " == *" $tip "* ]]; then
        echo "$ref repeats an earlier revision" >&2
        exit 2
    fi
    tips+=("$tip")
done

# Three-way application needs the base blobs. Keep its index, new objects
# and checkout private, even when invoked from a linked worktree or hook.
objects=$(git rev-parse --path-format=absolute --git-path objects)
format=$(git rev-parse --show-object-format)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
(
    unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY
    cd "$tmp"
    git init --quiet --template= --object-format="$format"
    git config core.hooksPath /dev/null
    mkdir -p .git/objects/info
    printf '%s\n' "$objects" > .git/objects/info/alternates
    git read-tree "$base"
    for tip in "${tips[@]}"; do
        printf 'Applying %s to the snapshot\n' "$tip"
        git diff --binary --unified=3 --full-index --no-renames --no-ext-diff --no-textconv --no-color \
            --src-prefix=a/ --dst-prefix=b/ "$base" "$tip" -- > .git/patch
        git -c apply.ignoreWhitespace=no apply --cached --3way --whitespace=warn .git/patch
    done
    git write-tree >/dev/null
    git checkout-index --all
    # Mixing artifacts can make a later check of the caller’s older files
    # pass without compiling them. Keep intermediates separate as well.
    target="$PWD/target"
    if [[ ${CARGO_TARGET_DIR:-} == /* ]]; then
        target="$CARGO_TARGET_DIR/tdigi-branch-check"
    fi
    export CARGO_BUILD_BUILD_DIR="$target"
    cargo check --target-dir "$target" --locked --workspace --all-targets \
        --features custom-protocol,soapy --keep-going
)
