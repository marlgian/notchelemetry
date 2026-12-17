## Summary
- Briefly describe what this PR changes and why.

## Verification
- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --all-targets -- -D warnings` passes
- [ ] `cargo test` passes
- [ ] `cargo build --release` builds with zero warnings
- [ ] Tested across dock edges (`Top`, `Bottom`, `Left`, `Right`) and themes (`Dark`, `Light`, `Custom`)
- [ ] Verified resting CPU stays near 0%
- [ ] Updated `CHANGELOG.md` under `[Unreleased]` (if user-visible)
