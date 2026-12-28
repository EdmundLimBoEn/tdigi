# Local builds on edserve

Before running Cargo in a tdigi checkout or worktree on edserve, set:

```sh
export CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared"
```

Reuse that directory across worktrees. If disk space is low, check `df -h "$CARGO_TARGET_DIR"` and `git worktree list`. Remove only finished worktrees you own with `git worktree remove <path>`. Avoid `cargo clean` against the shared target directory: it clears artifacts for other worktrees too.
