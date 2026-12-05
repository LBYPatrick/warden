use crate::{App, VERSION, archive, identity, packages, truthy, tui, update};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    io::{self, IsTerminal},
};

#[derive(Default, Debug)]
struct Options {
    args: Vec<String>,
    config: Option<String>,
    output: Option<String>,
    modules: Option<String>,
    force: bool,
    save: bool,
    any: bool,
    skip_scan: bool,
    include_missing: bool,
    names: bool,
    json: bool,
    help: bool,
    dry: bool,
    no_color: bool,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut o = Self::default();
        while let Some(arg) = args.next() {
            if arg == "--" {
                o.args.extend(args);
                break;
            }
            let (key, attached) = if arg.starts_with("--") {
                arg.split_once('=')
                    .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)))
            } else if arg.len() > 2 && ["-c", "-o", "-m"].iter().any(|k| arg.starts_with(k)) {
                (&arg[..2], Some(&arg[2..]))
            } else {
                (arg.as_str(), None)
            };
            if matches!(
                key,
                "-c" | "--config" | "-o" | "--output" | "-m" | "--modules"
            ) {
                let value = attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .filter(|v| !v.is_empty())
                    .with_context(|| format!("{key} requires a value"))?;
                match key {
                    "-c" | "--config" => o.config = Some(value),
                    "-m" | "--modules" => o.modules = Some(value),
                    _ => o.output = Some(value),
                }
                continue;
            }
            ensure!(attached.is_none(), "{key} does not accept a value");
            match key {
                "--dry-run" => o.dry = true,
                "--no-color" => o.no_color = true,
                "-f" | "--force" => o.force = true,
                "--any" => o.any = true,
                "--save" => o.save = true,
                "--skip-scan" => o.skip_scan = true,
                "--include-missing" => o.include_missing = true,
                "--names" => o.names = true,
                "--json" => o.json = true,
                "-h" | "--help" => o.help = true,
                "-v" | "--version" => {
                    o.args = vec!["version".into()];
                    return Ok(o);
                }
                _ if key.starts_with('-') => bail!("unknown option {key}"),
                _ => o.args.push(arg),
            }
        }
        Ok(o)
    }
}

// The same command descriptions appear in the overview and in command help.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("tui", "", "Open the interactive dashboard."),
    ("id", "COMMAND", "List, inspect, and switch Git identities."),
    (
        "id list",
        "[--names | --json]",
        "List the identities in your configuration.",
    ),
    (
        "id show",
        "[NAME] [--json]",
        "Inspect the current Git settings or a saved identity.",
    ),
    (
        "id switch",
        "NAME",
        "Apply a saved identity to your global Git configuration.",
    ),
    (
        "pkg",
        "COMMAND",
        "Manage installed packages and developer tools.",
    ),
    (
        "pkg scan",
        "",
        "Save an inventory of installed packages and tools.",
    ),
    (
        "pkg apply",
        "[--force]",
        "Install the packages and tools in your configuration.",
    ),
    (
        "pkg install",
        "MANAGER:PACKAGE ...",
        "Install selected packages or developer tools.",
    ),
    (
        "pkg deps",
        "[-o FILE]",
        "Export Homebrew dependencies as JSON.",
    ),
    ("backup", "[OPTIONS]", "Create a portable archive."),
    (
        "restore",
        "ARCHIVE [-m MODULES]",
        "Merge an archive into your local configuration.",
    ),
    (
        "update",
        "[VERSION]",
        "Install the latest release or a specific version.",
    ),
    ("mole", "COMMAND", "Run macOS maintenance with Mole."),
    ("mole analyze", "[PATH]", "Inspect disk usage."),
    ("mole clean", "[--dry-run]", "Clean the system."),
    ("mole optimize", "[--dry-run]", "Optimize the system."),
    ("mole status", "[--json]", "Show system status."),
];

fn command_options(cmd: &str) -> &'static [(&'static str, &'static str)] {
    const MODULES: (&str, &str) = (
        "-m MODULES",
        "Choose git, ssh, pkg, or all. Separate modules with commas.",
    );
    const JSON: (&str, &str) = ("--json", "Print JSON.");
    match cmd {
        "id list" => &[("--names", "Print one identity name per line."), JSON],
        "id show" | "mole status" => &[JSON],
        "pkg apply" => &[(
            "-f, --force",
            "Reinstall packages that are already present.",
        )],
        "pkg deps" => &[(
            "-o FILE",
            "Write JSON to FILE. The default is standard output.",
        )],
        "backup" => &[
            MODULES,
            ("-o FILE", "Write the archive to FILE."),
            ("--skip-scan", "Use the saved package inventory."),
            ("--include-missing", "Keep SSH hosts with missing keys."),
        ],
        "restore" => &[MODULES],
        _ => &[],
    }
}

fn help(app: &App, path: &[&str], any: bool) -> Result<()> {
    let depth = if matches!(path.first(), Some(&("id" | "pkg" | "mole"))) {
        2
    } else {
        1
    };
    let key = path[..path.len().min(depth)].join(" ");
    if path.first() == Some(&"mole") && !cfg!(target_os = "macos") {
        bail!("Mole requires macOS");
    }
    if key == "pkg install" {
        return packages::help(app, any);
    }

    if key.is_empty() {
        app.heading("Command guide");
        app.note("Usage: warden [command] [options]");
        app.section("Workspace");
        for &(cmd, _, about) in COMMANDS
            .iter()
            .filter(|(cmd, _, _)| matches!(*cmd, "tui" | "id" | "pkg"))
        {
            app.field(cmd, about);
        }
        app.section("Archives and maintenance");
        for &(cmd, _, about) in COMMANDS.iter().filter(|(cmd, _, _)| {
            matches!(*cmd, "backup" | "restore" | "update")
                || (*cmd == "mole" && cfg!(target_os = "macos"))
        }) {
            app.field(cmd, about);
        }
    } else {
        let &(cmd, args, about) = COMMANDS
            .iter()
            .find(|(cmd, _, _)| *cmd == key)
            .with_context(|| format!("unknown command {key:?}"))?;
        app.heading(cmd);
        app.note(about);
        app.note(format!("Usage: warden {cmd} {args}").trim_end());
        if args == "COMMAND" {
            app.section("Commands");
            for &(child, _, about) in COMMANDS {
                if child
                    .split_once(' ')
                    .is_some_and(|(parent, _)| parent == cmd)
                {
                    app.field(child, about);
                }
            }
        }
        let options = command_options(cmd);
        if !options.is_empty() {
            app.section("Command options");
            for (flag, about) in options {
                app.field(flag, about);
            }
        }
    }

    app.section("Global options");
    for (flag, about) in [
        ("-c, --config PATH", "Use the configuration at PATH."),
        ("--dry-run", "Preview changes."),
        ("--no-color", "Disable terminal colors."),
        ("-h, --help", "Show help for a command."),
        ("-v, --version", "Print the installed version."),
    ] {
        app.field(flag, about);
    }
    if key.is_empty() {
        app.section("Command help");
        app.note("Run warden COMMAND --help, for example warden pkg --help.");
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|v| {
            v.into_string()
                .map_err(|_| anyhow::anyhow!("arguments must use UTF-8"))
        })
        .collect::<Result<Vec<_>>>()?;
    let o = Options::parse(args.into_iter())?;
    let app = App {
        home: env::home_dir().context("cannot locate home directory")?,
        config_file: o.config.clone(),
        dry: o.dry,
        no_color: o.no_color
            || !io::stdout().is_terminal()
            || env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
            || truthy("WARDEN_NO_COLOR"),
    };
    let args = o.args.iter().map(String::as_str).collect::<Vec<_>>();
    let tty = io::stdin().is_terminal() && io::stdout().is_terminal();
    let args = args.as_slice();
    if o.help {
        return help(&app, args, o.any);
    }
    match args {
        [] if tty => tui::run(&app),
        ["tui"] => {
            ensure!(tty, "TUI requires an interactive terminal");
            tui::run(&app)
        }
        [] | ["id" | "pkg" | "mole"] => help(&app, args, o.any),
        ["version"] => {
            println!("warden {}", VERSION.trim());
            Ok(())
        }
        ["id", "list"] => identity::list(&app, o.names, o.json),
        ["id", "show", tail @ ..] if tail.len() <= 1 => {
            identity::show(&app, tail.first().copied(), o.json)
        }
        ["id", "switch", target] => identity::switch(&app, target),
        ["pkg", "scan"] => {
            app.heading("Package inventory");
            let config = packages::scan(&app)?;
            app.save(&config)?;
            if app.dry {
                app.success("Preview complete. No inventory was saved.");
            } else {
                app.success("Package inventory saved.");
                app.field("Configuration", &app.config_path().display().to_string());
            }
            Ok(())
        }
        ["pkg", "apply"] => packages::apply(&app, o.force),
        ["pkg", "install"] => packages::help(&app, o.any),
        ["pkg", "install", ..] => packages::install(&app, &o.args[2..], o.force, o.save, o.any),
        ["pkg", "deps"] => packages::deps(&app, o.output.as_deref()),
        ["backup"] => archive::backup(
            &app,
            o.modules.as_deref().unwrap_or("all"),
            o.output.as_deref(),
            o.skip_scan,
            o.include_missing,
        ),
        ["restore", file] => archive::restore(&app, file, o.modules.as_deref()),
        ["update", tail @ ..] if tail.len() <= 1 => update::run(&app, tail.first().copied()),
        ["mole", ..] => packages::mole(&app, &o.args[1..], o.json),
        _ => bail!(
            "invalid command or arguments: {}. Run warden --help.",
            args.join(" ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options_accept_attached_values_and_terminator() {
        let o = Options::parse(
            [
                "-cwork",
                "--modules=git,ssh",
                "-oout",
                "restore",
                "--",
                "-archive",
            ]
            .map(String::from)
            .into_iter(),
        )
        .unwrap();
        assert_eq!(o.config.as_deref(), Some("work"));
        assert_eq!(o.modules.as_deref(), Some("git,ssh"));
        assert_eq!(o.output.as_deref(), Some("out"));
        assert_eq!(o.args, ["restore", "-archive"]);
    }
    #[test]
    fn empty_attached_values_are_errors() {
        assert!(Options::parse(["--config=", "id", "list"].map(String::from).into_iter()).is_err());
    }
}
