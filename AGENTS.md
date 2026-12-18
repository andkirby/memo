# Memo agent notes

## Toolchain and platforms

- memo builds for macOS and Linux. Platform code lives in `src/platform/`
  (see [ADR 0002](docs/adr/0002-platform-ports-and-linux-memory.md)); keep
  `cfg(target_os)` out of core modules.
- On a Linux host where `~/.cargo/bin` is not on PATH, run
  `export PATH=$HOME/.cargo/bin:$PATH`.
- Type-check the macOS side from Linux (no linking):
  `rustup target add aarch64-apple-darwin`, then
  `cargo clippy --all-targets --locked --target aarch64-apple-darwin -- -D warnings`.
  CI checks the other OS natively.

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

## Git hooks

- Hooks are managed by [lefthook](https://lefthook.dev) via `lefthook.yml`.
  Run `lefthook install` once per clone.
- `pre-commit` runs `cargo fmt --check` when `.rs` files are staged.
- `pre-push` runs `cargo clippy --all-targets --locked -- -D warnings` and
  `cargo test --locked`. Set `CARGO_TARGET_DIR` to a disposable directory to
  keep these builds out of `target/`.
