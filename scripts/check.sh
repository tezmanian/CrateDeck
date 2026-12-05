#!/usr/bin/env sh
# The checks of the CI, in the same order (see CONTRIBUTING.md).
# Usage: scripts/check.sh            (from the repository root)
#        scripts/check.sh --no-update   (skip `rustup update stable`)
set -eu

cd "$(dirname "$0")/.."

if [ "${1:-}" != "--no-update" ]; then
    echo "==> rustup update stable"
    rustup update stable
fi

echo "==> cargo fmt --all --check"
cargo fmt --all --check

echo "==> cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> cargo test --workspace"
cargo test --workspace

echo "All checks passed."
