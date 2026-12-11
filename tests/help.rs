use std::process::Command;

fn help(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_warden"))
        .env("HOME", dir.path())
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains('\x1b'));
    text
}

#[test]
fn root_help_lists_commands_for_this_platform() {
    let text = help(&["--help"]);
    for command in ["tui", "id", "pkg", "backup", "restore", "update"] {
        assert!(
            text.lines()
                .any(|line| line.split_whitespace().next() == Some(command)),
            "{command} missing"
        );
    }
    assert_eq!(
        text.lines()
            .any(|line| line.split_whitespace().next() == Some("mole")),
        cfg!(target_os = "macos")
    );
}

#[test]
fn group_help_lists_subcommands_and_command_help_explains_options() {
    let group = help(&["pkg"]);
    for name in ["pkg scan", "pkg install", "pkg apply", "pkg deps"] {
        assert!(group.contains(name));
    }
    let detail = help(&["backup", "--help"]);
    for option in ["-m MODULES", "-o FILE", "--include-missing", "--skip-scan"] {
        assert!(detail.contains(option));
    }
}
