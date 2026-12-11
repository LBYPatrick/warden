<h1 align="center">Warden</h1>
<p align="center"><strong>Describe the system you live in</strong></p>
<p align="center">
  <img src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/version-2.1.0-blue" alt="Version" />
  <img src="https://img.shields.io/badge/license-LGPL--3.0-green" alt="License" />
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey" alt="Platform" />
</p>

Warden manages Git identities, SSH settings, packages, and developer tools on macOS and Linux.
This experimental branch uses Rust for the command line and the terminal dashboard.
The dashboard follows the navigation and appearance of [Ashley](https://github.com/LBYPatrick/ashley).

Build this branch with `make build`. Run `./build/warden tui` to open its dashboard.
The remote installer and `warden update` select published releases.

## Install

Install a published binary release:

```bash
curl -fsSL https://raw.githubusercontent.com/LBYPatrick/warden/main/scripts/remote-install.sh | bash
```

Pin a specific published version:

```bash
curl -fsSL https://raw.githubusercontent.com/LBYPatrick/warden/main/scripts/remote-install.sh \
  | bash -s -- --version 2.1.0
```

Version 2.0.0 is the first native Go release. The installer supports macOS and Linux on ARM64 and x86-64, verifies SHA-256 and the executable's version, and atomically installs to `~/.local/bin/warden`. It also installs the man page and Bash/Zsh completions. Target computers need Bash, curl, tar, and a SHA-256 utility; they do not need Go, Python, uv, a checkout, or a virtual environment.

Use `--install-dir DIR`, `WARDEN_INSTALL_DIR`, or `WARDEN_VERSION` to customize installation. Ensure `~/.local/bin` is on `PATH`.

**Migration from Python:** the normal remote installer automatically detects and migrates old installations:

```bash
curl -fsSL https://raw.githubusercontent.com/LBYPatrick/warden/main/scripts/remote-install.sh \
  | bash -s -- --version 2.1.0
```

The binary installer detects legacy checkout symlinks, backs up replaced launchers under `~/.warden/migrations/python-to-go-*`, and atomically installs the native binary. It also redirects recognized Python or Go wrappers earlier on PATH, whether copied or symlinked. Protected launchers cause an error before replacement with instructions to put the install directory first on PATH. It never executes the old launcher or needs Python, uv, Go, or git.

The standalone helper remains available for offline or explicit-source migrations. Run `bash scripts/migrate-python.sh --binary /path/to/warden`. Optional `--source CHECKOUT` records an explicit legacy source directory; `--install-dir DIR` changes the destination. `--binary` and `--version` are mutually exclusive. The release-download route installs current completions and the man page; `--binary` replaces only the launcher.

Configs, keys, archives, the checkout, and shared runtimes are retained. No config conversion is required. A checkout-local `warden.jsonc` remains in place: use `-c /path/to/checkout/warden.jsonc` if that was your active config. The backup's `origin.txt` records original launcher paths; `warden` and optional `path-warden` preserve replaced files or symlinks. Start a new shell or run `hash -r` after migration. The script reports unrelated PATH launchers and stops before replacement if a recognized shadowing launcher's directory is not writable.

To build and install from a source checkout, use `make install`.

## Quick start

```bash
warden                              # interactive dashboard when attached to a terminal
warden tui                          # explicitly open the dashboard
warden id list
warden id switch personal
warden pkg scan
warden pkg apply --dry-run
warden backup -o ~/warden.tar.gz
warden restore ~/warden.tar.gz
```

With redirected input/output, bare `warden` prints help. `warden tui` requires an interactive terminal.

## Dashboard

The top row shows the current section. Use the numbered tabs to switch sections.
Overview groups identity and package actions under Workspace and backup actions under Archives.
Wide terminals also show a configuration summary. The shortcut bar shows the keys for the current screen.

| Key | Action |
|---|---|
| Ctrl-1 through Ctrl-6 | Change section |
| Ctrl-P | Find a command or section |
| `?` | Show keyboard shortcuts |
| F6 | Show the next page of shortcuts |
| `1`–`6` | Jump to a section |
| `↑` / `↓`, `j` / `k` | Move through entries |
| Enter | Open or review selected action |
| `/` | Filter entries |
| `t` | Open Settings |
| `n` / `e` in Identities | Add an identity or edit the selected identity |
| Tab / Shift-Tab in the editor | Select the next or previous field |
| Ctrl-S / Esc in the editor | Save or cancel the edit |
| Ctrl-U in the search bar | Clear the search text |
| `r` | Reload configuration |
| `s` in Packages | Scan installed packages |
| `a` in Packages | Review and apply configuration |
| `b` | Review a full backup |
| Esc | Close the current screen or filter. Return to Overview from a section. Exit from Overview. |
| Home / End | Select the first or last entry |
| Tab / Shift-Tab in Settings | Move between categories |
| Right / Left in Settings | Open options or return to categories |
| `r` / `R` in Settings | Reset the current setting or review a reset of all settings |
| `q` / Ctrl-C | Quit |

Identity switches, package application, restores, backups, updates, and maintenance actions have a review screen. Restore accepts an archive path, including spaces. Operations show their result or error in a scrollable panel. Start with `warden --dry-run` to preview actions.

The identity editor shows the active configuration path. Save an entry to use it in the dashboard and the CLI. To edit a specific file, start with `warden -c PATH tui`. Saving writes formatted JSON and removes JSON5 comments.

In Packages, press `/` to search by package name, manager, type, or tool name. The list updates as you type. Press Enter to return to the list. Press Esc from the list to clear the search.

In Settings, select a category with the arrow keys. Press Enter to open its options. Move to an option, then press Enter to apply it. A check mark shows the current value. On narrow terminals, the options open on a separate page. Press Esc to return.

Click a category or an option to select it. Click Done to leave Settings.

Auto mode follows the terminal background. Clear mode uses the terminal’s own background. The default language follows the terminal locale. Commands show their original output. Warden saves these preferences in `~/.warden/theme.json`. Use `--dry-run` to preview changes.

## Configuration

Warden searches for `warden.jsonc` in this order:

1. `~/.warden/warden.jsonc`
2. `~/.ssh/warden.jsonc`
3. `~/warden.jsonc`
4. `./warden.jsonc`

`-c PATH` takes precedence, including when creating a new config. Paths are resolved from your current directory. Reading a missing config does not create files; scans and saves create it when needed. Malformed existing configs cause an error and are preserved.

```json5
{
  identities: {
    personal: {
      name: 'Your Name',
      email: 'you@example.com',
      signing_key: '~/.ssh/id_ed25519.pub',
    },
  },
  packages: {
    brew: {formulae: ['git', 'ripgrep'], casks: ['firefox']},
    cargo: {packages: ['bat']},
    npm: {packages: ['typescript']},
  },
  tools: ['rustup', 'node', 'pnpm'],
}
```

Comments, unquoted keys, single quotes, trailing commas, and legacy identity-only configs are supported. Writes use formatted JSON, which is valid JSON5; comments are not retained.

## Commands

### Identities

```bash
warden id list                     # aligned identity summary
warden id list --names             # one name per line, for completions/scripts
warden id list --json
warden id show                     # current global Git settings
warden id show personal --json
warden id switch personal          # case-insensitive lookup
```

Switching sets supplied name/email/signing-key fields, derives `core.sshCommand`, enables SSH signing, and sets `commit.gpgsign=true`. The default `~/.ssh/id_ed25519` unsets a custom SSH command. Key paths with spaces or shell metacharacters are quoted.

### Packages

```bash
warden pkg scan
warden pkg apply --force
warden pkg install brew:ripgrep cask:firefox cargo:bat
warden pkg install --save npm:typescript
warden pkg install --any apt:curl
warden pkg install                 # manager and developer-tool list
warden pkg deps -o dependencies.json
```

| Manager | Platform | Config section |
|---|---|---|
| brew / cask | macOS, Linux | `brew.formulae` / `brew.casks` |
| mas | macOS | `mas.apps` (`id:name`) |
| apt, dnf, pacman, apk, snap, flatpak | Linux | `<manager>.packages` |
| cargo, npm, pnpm, pipx | macOS, Linux | `<manager>.packages` |
| tool | macOS, Linux | top-level `tools` |

Developer tools: xcode (macOS), rustup, conda, node, pnpm, flutter, gcloud, aws, wrangler, android-tools. Tool installers may require additional system utilities or privileges.

A scan updates the inventory for each available manager. It keeps identities and saved sections for unavailable managers. A scan error stops the save. Install/apply skips already-present entries unless forced. `--save` records successful and already-present packages; failed installations return a nonzero exit status. Homebrew installs in bulk with live CLI output and retries individual packages on failure. APT scans manual packages, falls back to dpkg, refreshes its index, filters unavailable packages, and uses bulk installation with individual retries. macOS operations that need Homebrew bootstrap it when missing. `pkg deps` emits JSON without decorative output.

### Backup and restore

```bash
warden backup -m git,ssh -o ~/identities.tar.gz
warden backup --skip-scan
warden restore ~/identities.tar.gz
warden restore ~/full.tar.gz -m pkg
warden restore ~/full.tar.gz --dry-run
```

Modules are `git` (identities/signing keys), `ssh` (SSH config/keys), and `pkg` (packages/tools and Linux APT sources). Backup defaults to `all` and scans packages unless `--skip-scan` is supplied. Restore defaults to modules recorded in the archive. Only selected modules and their referenced keys are restored. Missing SSH config is backed up as an empty config. SSH hosts with missing key files are omitted by default; `--include-missing` retains those hosts and their original references with a notice.

Restore merges identities by name and combines package and tool lists. It matches SSH `Host` blocks by their alias patterns.
It keeps distinct aliases that share a key or server. It also keeps repeated blocks with different settings. Existing SSH config is copied to `~/.ssh/config.bak`. The `-c` override also controls restore's destination config. Linux APT sources use their original `/etc/apt` paths and can require sudo.

Warden stores one key pair in the archive when several names refer to the same key.
Restore searches `~/.ssh`, `~/.warden/keys`, configured Git signing keys, and SSH identity paths.
It checks the public fingerprint, including the fingerprint in supported encrypted OpenSSH keys.
It compares opaque files by content. Restore prefers a complete original pair over a complete Warden-managed copy.
It updates matching references in the selected modules and leaves existing key files in place.

Archives contain private keys and are **not encrypted**. Archives, configs, and restored keys are written with private permissions. Restore rejects traversal, links, duplicate members, invalid metadata, and oversized archives before applying changes. Writes are atomic per file, not a transaction across the whole restore.

### Maintenance and updates

```bash
warden mole clean                  # macOS, via tw93/mole
warden mole optimize
warden mole analyze /Volumes
warden mole status --json
warden update                      # latest published binary release
warden update X.Y.Z                # select an exact release
warden update X.Y.Z --dry-run
```

Mole is installed through Homebrew if needed. `mole clean --dry-run` and `mole optimize --dry-run` invoke the installed Mole’s native preview; dry runs never install missing Mole. Updates download the platform archive, verify its SHA-256 and version, and atomically replace the executable. Branch/source updates such as `warden update main` are no longer supported. An explicit version chooses that release; a later bare `update` chooses latest.

### Global options and mirrors

`-c PATH`, `--dry-run`, and `--no-color` work before or after subcommands. `--version` reports the embedded binary version. The command line uses your dashboard accent for headings. Fields wrap to fit the terminal. Redirected output keeps long paths on one line.

Piped CLI output uses plain text. With `NO_COLOR` or `WARDEN_NO_COLOR=1`, the dashboard uses gray shades and the CLI uses plain text.

`WARDEN_USE_CN=1` enables the existing Homebrew, Rust, Node/npm, PyPI, and GitHub mirror mappings for downloads and installations. Use `1`, `true`, or `yes` to enable a flag. Pass environment settings to the installer side of a pipe:

```bash
curl -fsSL https://raw.githubusercontent.com/LBYPatrick/warden/main/scripts/remote-install.sh \
  | WARDEN_USE_CN=1 bash
```

## Development and releases

Use the stable Rust toolchain with Cargo, Clippy, and rustfmt.

```bash
make format
make test
make build
bash tests/cli.sh
bash tests/install.sh
bash tests/migrate.sh
```

`make build` writes the executable to `build/warden`. Use `make install` to install it with the manual and shell completions.

Run `bash scripts/release/package.sh` to build a release archive for the current platform and processor.
Linux release builds use the musl Rust target and a musl C compiler.
On macOS, `make release` builds all four archives. Install the required Rust targets, Zig, and cargo-zigbuild first.

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl
make release
```

Use the same Rust toolchain for target installation and compilation.
The release workflow builds packages for both processor types on macOS and Linux runners.
Each archive contains the executable, license, manual, and shell completions.
The package script writes a SHA-256 checksum beside each archive.

For Zsh completions, add `fpath=(~/.zsh/completions $fpath)` before `autoload -Uz compinit && compinit`. Bash completions live in `~/.local/share/bash-completion/completions/warden`; the man page is in `~/.local/share/man/man1/warden.1`.

## License

[LGPL-3.0-or-later](LICENSE). The dashboard uses terminal input handling and translations from Ashley under the [MIT license](licenses/Ashley.txt).
