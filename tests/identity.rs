use std::{
    fs,
    process::{Command, Output},
};
use tempfile::TempDir;

fn run(home: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_warden"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("GIT_CONFIG_GLOBAL", home.path().join("gitconfig"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn report_git_errors_and_allow_unset_fields() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("gitconfig"), "[user]\nname = Test\n").unwrap();
    let out = run(&dir, &["id", "show", "--json"]);
    assert!(out.status.success());
    let actual: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(actual["user.name"], "Test");
    assert_eq!(actual["user.email"], "");
    fs::write(dir.path().join("gitconfig"), "invalid [section\n").unwrap();
    let out = run(&dir, &["id", "show", "--json"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

#[test]
fn identity_lookup_prefers_exact_match_and_rejects_ambiguity() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("warden.jsonc"),
        "{Work:{name:'A'},work:{name:'B'}}",
    )
    .unwrap();
    let out = run(&dir, &["id", "show", "work", "--json"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["name"],
        "B"
    );
    assert!(!run(&dir, &["id", "switch", "WORK"]).status.success());
    assert!(!dir.path().join("gitconfig").exists());
}

#[test]
fn legacy_default_key_unsets_ssh_command() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("warden.jsonc"),
        "{home:{signing_key:'~/.ssh/id_ed25519.pub'}}",
    )
    .unwrap();
    fs::write(
        dir.path().join("gitconfig"),
        "[core]\nsshCommand = custom\n",
    )
    .unwrap();
    for _ in 0..2 {
        let out = run(&dir, &["id", "switch", "HOME"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(
        !fs::read_to_string(dir.path().join("gitconfig"))
            .unwrap()
            .contains("custom")
    );
}

#[test]
fn contextual_help_accepts_command_operands() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        ["id", "show", "work", "--help"].as_slice(),
        &["restore", "backup.tar.gz", "--help"],
    ] {
        let output = run(&dir, args);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: warden"));
    }
}

#[test]
fn redirected_output_preserves_long_values_and_names() {
    let dir = tempfile::tempdir().unwrap();
    let key = format!("/keys/{}.pub", "a".repeat(150));
    fs::write(
        dir.path().join("warden.jsonc"),
        format!("{{work:{{signing_key:'{key}'}}}}"),
    )
    .unwrap();
    let out = run(&dir, &["id", "show", "work"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success());
    assert!(text.contains(&key));
    assert!(!text.contains('\x1b'));
    assert_eq!(run(&dir, &["id", "list", "--names"]).stdout, b"work\n");
}
