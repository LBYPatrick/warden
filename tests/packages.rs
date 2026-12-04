use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

struct Sandbox {
    root: TempDir,
    config: PathBuf,
}
impl Sandbox {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("bin")).unwrap();
        let config = root.path().join("config.json");
        Self { root, config }
    }
    fn dir(&self) -> &Path {
        self.root.path()
    }
    fn executable(&self, name: &str, script: &str) {
        let file = self.dir().join("bin").join(name);
        fs::write(&file, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_warden"))
            .env("HOME", self.dir())
            .env("PATH", self.dir().join("bin"))
            .env("WARDEN_USE_CN", "0")
            .args(["--config", self.config.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    }
    fn config(&self) -> Value {
        serde_json::from_slice(&fs::read(&self.config).unwrap()).unwrap()
    }
}
#[test]
fn failed_install_saves_only_successes_and_preexisting_packages() {
    let sandbox = Sandbox::new();
    sandbox.executable(
        "npm",
        r#"
case "$1:$2" in
 list:-g) echo '{"dependencies":{"already":{}}}'; echo 'diagnostic' >&2 ;;
 install:-g) [ "$3" = 'two words' ] ;;
 *) exit 8 ;;
esac"#,
    );
    let o = sandbox.run(&[
        "pkg",
        "install",
        "npm:two words",
        "npm:already",
        "npm:bad",
        "--save",
    ]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("npm:bad"));
    assert_eq!(
        sandbox.config()["packages"]["npm"]["packages"],
        serde_json::json!(["already", "two words"])
    );
}
#[test]
fn invalid_input_changes_no_packages() {
    let sandbox = Sandbox::new();
    sandbox.executable("npm", r#"echo called > "$HOME/calls""#);
    for args in [
        ["pkg", "install", "npm:ok", "npm:--help"],
        ["pkg", "install", "npm:ok", "tool:unknown"],
    ] {
        assert!(!sandbox.run(&args).status.success());
    }
    assert!(!sandbox.dir().join("calls").exists());
}
#[test]
fn apt_preview_does_not_refresh_or_install() {
    let sandbox = Sandbox::new();
    for name in ["sudo", "apt-get", "apt-cache"] {
        sandbox.executable(name, r#"echo called > "$HOME/calls""#);
    }
    let o = sandbox.run(&[
        "pkg",
        "install",
        "apt:curl",
        "--any",
        "--force",
        "--dry-run",
        "--save",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!sandbox.dir().join("calls").exists());
    assert!(!sandbox.config.exists());
}
#[test]
fn bulk_retry_and_dependency_export() {
    let sandbox = Sandbox::new();
    sandbox.executable(
        "brew",
        r#"
case "$1" in
 list) exit 0 ;;
 reinstall) printf '%s\n' "$*" >> "$HOME/calls"; [ "$*" = "reinstall good" ];;
 deps) echo 'good: dep'; echo 'dep:' ;;
 leaves) echo good ;;
 *) exit 9 ;;
esac"#,
    );
    let o = sandbox.run(&[
        "pkg",
        "install",
        "brew:good",
        "brew:bad",
        "--force",
        "--save",
    ]);
    assert!(!o.status.success());
    assert_eq!(
        sandbox.config()["packages"]["brew"]["formulae"],
        serde_json::json!(["good"])
    );
    assert_eq!(
        fs::read_to_string(sandbox.dir().join("calls")).unwrap(),
        "reinstall bad good\nreinstall bad\nreinstall good\n"
    );
    let o = sandbox.run(&["pkg", "deps"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let deps: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(deps["summary"]["total_formulae"], 2);
    assert_eq!(deps["leaves"], serde_json::json!(["good"]));
    assert_eq!(
        deps["formulae"]["good"]["dependencies"],
        serde_json::json!(["dep"])
    );
}
#[test]
fn apt_architecture_survives_cache_filter_and_failed_package() {
    let sandbox = Sandbox::new();
    sandbox.executable("apt-get", "exit 0");
    sandbox.executable("apt-cache", "echo libfoo");
    sandbox.executable("sudo", r#"printf '%s\n' "$*" >> "$HOME/calls""#);
    let o = sandbox.run(&[
        "pkg",
        "install",
        "apt:libfoo:arm64",
        "apt:missing",
        "--any",
        "--force",
        "--save",
    ]);
    assert!(!o.status.success());
    assert_eq!(
        sandbox.config()["packages"]["apt"]["packages"],
        serde_json::json!(["libfoo:arm64"])
    );
    assert_eq!(
        fs::read_to_string(sandbox.dir().join("calls")).unwrap(),
        "apt-get update -qq\napt-get install -y --reinstall libfoo:arm64\n"
    );
}

#[test]
fn scan_error_preserves_existing_snapshot() {
    let sandbox = Sandbox::new();
    let existing = br#"{"identities":{"work":{"email":"test@example.invalid"}},"packages":{"unknown":{"packages":["retained"]},"cargo":{"packages":["old"]}}}"#;
    fs::write(&sandbox.config, existing).unwrap();
    for name in [
        "brew",
        "mas",
        "apt-get",
        "apt-mark",
        "dpkg",
        "dnf",
        "pacman",
        "apk",
        "snap",
        "flatpak",
        "cargo",
        "pipx",
        "xcode-select",
    ] {
        sandbox.executable(name, "exit 0");
    }
    sandbox.executable("npm", "echo '{}'");
    sandbox.executable("pnpm", "echo invalid");
    let o = sandbox.run(&["pkg", "scan"]);
    assert!(!o.status.success());
    assert_eq!(fs::read(&sandbox.config).unwrap(), existing);
    sandbox.executable("pnpm", "echo '[]'");
    sandbox.executable(
        "dpkg",
        "echo 'libbar:arm64 install'; echo 'removed deinstall'",
    );
    let o = sandbox.run(&["pkg", "scan"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let config = sandbox.config();
    assert_eq!(
        config["identities"]["work"]["email"],
        "test@example.invalid"
    );
    assert_eq!(config["packages"]["unknown"]["packages"][0], "retained");
    assert!(config["packages"]["cargo"].is_null());
    if cfg!(target_os = "linux") {
        assert_eq!(
            config["packages"]["apt"]["packages"],
            serde_json::json!(["libbar:arm64"])
        );
    }
}

#[test]
fn tool_recipes_use_fixed_arguments_and_mirrors() {
    let sandbox = Sandbox::new();
    sandbox.executable(
        "bash",
        r#"
[ "$1" = "-euo" ] && [ "$2" = "pipefail" ] && [ "$3" = "-c" ]
printf '%s\n' "$4" >> "$HOME/recipe"
printf '%s\n' "$RUSTUP_DIST_SERVER" >> "$HOME/mirror"
"#,
    );
    sandbox.executable("brew", "exit 0");
    let mut args = vec![
        "pkg",
        "install",
        "--save",
        "--force",
        "tool:android-tools",
        "tool:aws",
        "tool:conda",
        "tool:flutter",
        "tool:gcloud",
        "tool:node",
        "tool:pnpm",
        "tool:rustup",
        "tool:wrangler",
    ];
    if cfg!(target_os = "macos") {
        args.push("tool:xcode");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_warden"))
        .env("HOME", sandbox.dir())
        .env("PATH", sandbox.dir().join("bin"))
        .env("WARDEN_USE_CN", "YES")
        .args(["--config", sandbox.config.to_str().unwrap()])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recipes = fs::read_to_string(sandbox.dir().join("recipe")).unwrap();
    assert!(recipes.contains("https://rsproxy.cn/rustup-init.sh"));
    assert!(recipes.contains("https://ghp.ci/https://github.com/conda-forge"));
    assert!(recipes.contains("https://ghp.ci/https://fnm.vercel.app/install"));
    assert!(
        fs::read_to_string(sandbox.dir().join("mirror"))
            .unwrap()
            .lines()
            .all(|v| v == "https://rsproxy.cn")
    );
    assert_eq!(
        sandbox.config()["tools"].as_array().unwrap().len(),
        if cfg!(target_os = "macos") { 10 } else { 9 }
    );
}

#[test]
fn pacman_empty_inventory_allows_install_but_diagnostics_stop_it() {
    let sandbox = Sandbox::new();
    sandbox.executable("sudo", r#"printf '%s\n' "$*" >> "$HOME/calls""#);
    sandbox.executable("pacman", "exit 1");
    let args = ["pkg", "install", "pacman:hello", "--any"];
    let output = sandbox.run(&args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sandbox.executable("pacman", "echo 'cannot open database' >&2; exit 1");
    let output = sandbox.run(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot open database"));
    assert_eq!(
        fs::read_to_string(sandbox.dir().join("calls")).unwrap(),
        "pacman -S --noconfirm hello\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn root_can_install_without_sudo() {
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    let sandbox = Sandbox::new();
    sandbox.executable("apk", r#"printf '%s\n' "$*" >> "$HOME/calls""#);
    let output = sandbox.run(&["pkg", "install", "--force", "apk:hello"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(sandbox.dir().join("calls")).unwrap(),
        "add hello\n"
    );
}
