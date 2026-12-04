## What does this change?

<!-- Short description for users and reviewers. Link related issues: "Fixes #123". -->

## Checklist

- [ ] `cargo fmt --all --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes (new logic has tests where possible)
- [ ] No allocation, locks, I/O or logging added to the audio callback (`crates/core-audio`)
- [ ] New UI texts use `tr(...)` / `tf!(...)` and have an English entry in `src/i18n_en.rs`
- [ ] New dependencies: `cargo deny --workspace check licenses` passes; library crates in `crates/` stay free of GPL code
- [ ] `CHANGELOG.md` (*Unreleased*) updated for user-visible changes
- [ ] README.md / README.de.md updated if documented behaviour changed

## Tested on

- [ ] Windows
- [ ] macOS
- [ ] Linux
