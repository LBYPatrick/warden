# Warden

Native Rust system descriptor and identity switcher. Use Ashley at `../ashley` as the reference for release packaging and terminal design.

## Architecture

- `src/main.rs` and `src/cli.rs`: entry point and command dispatch; launch TUI on an interactive bare invocation, help otherwise.
- `src/config.rs`, `src/identity.rs`, `src/packages.rs`, `src/archive.rs`, and `src/update.rs` contain the corresponding system operations.
- `src/tui.rs` and `src/tui/`: Ratatui dashboard, Ashley light/dark palettes, saved accent settings, horizontal section tabs and responsive detail panels.
- `scripts/migrate-python.sh`: migrate and back up legacy launchers without invoking their runtimes; tested by `tests/migrate.sh`.
- `scripts/install.sh`: checksum-verified, version-pinned release installer with automatic legacy launcher migration.
- `scripts/release/package.sh`: release packages for darwin/linux × arm64/amd64.
- `tests/install.sh`: isolated offline installer integration test.

## Checks

Run `make format`, `make test`, and `make build` in that order. `make test` runs Rust tests and Clippy. After installer/package changes run `bash tests/install.sh` and `make release`. Do not commit generated build/dist artifacts. Use Conventional Commits.

## Invariants

- Keep legacy flat/unified JSON5 configs and Python `.warden-marker` archives readable.
- Explicit `-c` overrides default search paths, including restore and initial save.
- No writes for dry runs, help, listing, or reads of missing config.
- Preserve malformed destination configs and propagate process/write failures.
- Merge identity names, union package/tool lists, and replace matching SSH blocks.
- Deduplicate key pairs by material, share references across Git and SSH, reuse local pairs, and never overwrite different local keys.
- Validate archives before writing; reject traversal, links, duplicate entries, and excessive sizes.
- Use atomic private file writes. Never print private key contents.
- Use temporary home directories and substitute commands in tests.
- Fixed tool recipes may use bash; package/identity values go through argument arrays, never string interpolation into shell code.
- CLI output is plain when piped; honor `NO_COLOR` and `WARDEN_NO_COLOR`.
- Runtime distribution is a native binary, never a checkout or language environment.

## Versioning

`VERSION` sets the version shown by the binary. Keep the package version in `Cargo.toml` and `Cargo.lock` synchronized. Update the README version badge when bumping it. The release tag must equal `v$(cat VERSION)`. Update `[Unreleased]` in `CHANGELOG.md` for user-visible changes. Publishing is separate from local build verification.
