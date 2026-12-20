# Tasks

## 1. TOML configuration parser

- [x] 1.1 Add the parser-only `toml` dependency to the workspace and `crates/asi/Cargo.toml`, update `Cargo.lock`, and verify `cargo check --workspace` succeeds and the crate remains compatible with Rust 1.88.
- [x] 1.2 Replace the INI reader in `crates/asi/src/config.rs` with TOML parsing of `nfs5_track_loader.toml`: read `[loader]` and `[renderer]`, validate each key's TOML type, apply clamping/defaults, ignore unknown keys and tables, and fall back to all defaults on a parse error. Verify with `cargo test -p nfs5-custom-tracks`.
- [x] 1.3 Rewrite `config.rs` unit tests for TOML covering all keys, defaults, partial tables, `log_level` clamping, `"auto"` and numeric `acceleration_page`, invalid values, wrong types, malformed syntax, unknown keys/tables, and an explicit check that only `nfs5_track_loader.toml` is loaded. Verify with `cargo test -p nfs5-custom-tracks`.
- [x] 1.4 Update `crates/asi/src/package_renderer.rs` tests to build TOML configuration text and verify `cargo test -p nfs5-custom-tracks` passes.

## 2. Default configuration and build

- [x] 2.1 Replace `examples/nfs5_track_loader.ini` with `examples/nfs5_track_loader.toml` listing every supported key with its default value and comments, and verify the example-parses-to-defaults test passes.
- [x] 2.2 Update `build.ps1` to copy the example to `dist/nfs5_track_loader.toml` and to write `[loader]`/`log_level = 0` in the sandbox smoke test; verify by running the build/smoke pipeline and confirming `dist/nfs5_track_loader.toml` exists and the traced smoke test passes.

## 3. Documentation

- [x] 3.1 Update `README.md` and `docs/rendering-acceptance.md` to use `nfs5_track_loader.toml`, document the `[loader]`/`[renderer]` keys and defaults, and note that the legacy INI is no longer read; verify every configuration example uses valid TOML and no stale INI instructions remain.

## 4. Integration verification

- [x] 4.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` (host and `i686-pc-windows-gnu`), and `cargo test --workspace --locked`; all must pass.
- [x] 4.2 Run `.\build.ps1` end to end, confirm the release ASI passes the smoke test with the TOML default file, and validate the change with `openspec validate migrate-loader-config-to-toml --strict`.
