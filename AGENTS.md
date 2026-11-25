# Memo agent notes

## Cargo build space

- Check usage with `du -sh target` and preview a full cleanup with
  `cargo clean --dry-run --target-dir target`.
- Use `cargo clean --profile dev --target-dir target` to reclaim debug build
  space while keeping the release binary.
- Before a full `cargo clean --target-dir target`, check where `memo` on PATH
  points. If it links to `target/release/memo`, rebuild with
  `cargo build --release --locked --target-dir target`, follow the
  [macOS signing steps](README.md#install), and verify `memo --version`.
- Set `CARGO_TARGET_DIR` to a disposable directory for one-off builds or tests
  that can be cleaned separately.
