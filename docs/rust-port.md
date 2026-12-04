# Go audit and Rust port

The audit used Go commit `3dcace9`. Its existing tests passed on ARM64 macOS and ARM64 Linux.
The Rust port retains the command groups, the JSON5 configuration formats, and the Python and Go archive formats.

## Findings

| Area | Go behavior | Rust behavior and test |
|---|---|---|
| Git read errors | A damaged global Git config produced six empty values and exit code 0. | The command reports the Git error. An unset field still produces an empty value. See `tests/identity.rs`. |
| Identity names | Two names that differed only in case could select the wrong identity, even with an exact name. | Exact names take priority. An ambiguous lookup fails before changing Git settings. See `tests/identity.rs`. |
| Option values | An empty attached value such as `--config=` consumed the next argument. | The parser reports the missing value. See the parser tests in `src/cli.rs`. |
| Portable snapshots | A scan could discard the saved inventory for a manager that was unavailable on the current computer. | A scan replaces each available inventory. It retains sections for unavailable managers. A failed scan preserves the original file. See `tests/packages.rs`. |
| Linux inventories | APK parsing could truncate hyphenated names. Snap filtering could remove applications such as `corebird`. APT availability checks could reject architecture suffixes. | The inventory tests cover complete names. The APT integration test checks the exact install arguments and saved name. |
| Linux package installation | Root installations in containers could fail when `sudo` was absent. An empty pacman database could stop a scan. | Root can run the manager directly. A silent pacman exit code 1 with empty output represents an empty inventory. Diagnostics still cause an error. |
| macOS package installation | Warden could install Homebrew before using an existing pipx or mas executable. | Warden checks the requested executable before starting Homebrew setup. |
| SSH configuration | Restore discarded incoming global directives when a local SSH config existed. Repeated matching host blocks could lose entries. | Restore merges the global settings and keeps repeated blocks. See the merge tests in `src/archive/ssh.rs`. |
| SSH keys | Backup could omit hosts with a public-only identity or an SSH token in the key path. | Backup retains public-only identities, dynamic paths, and `IdentityFile none`. See `src/archive.rs`. |
| Restore | Package-only restore could fail while reading unrelated SSH files. A missing gzip trailer could pass validation. | Package-only restore skips SSH files. Archive validation reads the gzip trailer before it writes any files. |
| Dashboard | A filter could persist after opening another section. A name beginning with a dash could become a command option. Small terminals could accept hidden actions. | Section changes clear the filter. Action commands use the option terminator. Small terminals accept only quit controls. |

## Verification

The Rust tests use temporary directories and substitute package commands. The archive tests restore a fixture from Python version 1.1.0 twice.
The update tests check the archive checksum and executable version before replacement.

The shell tests exercise the compiled command line, Git, archives, installation, and migration.
The terminal checks use a pseudo-terminal to exercise the interactive interface.
The release script produces macOS and Linux archives for ARM64 and x86-64.

The package tests do not install third-party software. The installer tests use local release files. No test requires a change to the user's Git settings.

| Validation host | Result |
|---|---|
| ARM64 macOS | 31 Rust tests passed. Clippy, the release build, all three shell tests, and the terminal check passed. |
| ARM64 Linux container | 32 Rust tests passed. Clippy, the release build, all three shell tests, and the terminal check passed. |
| Release packages | All four archives passed SHA-256 checks. Both Linux executables and the ARM64 macOS executable ran. The Intel macOS executable passed binary inspection only. |
