use crate::{App, config::Identity};
use anyhow::{Context, Result, bail};
use std::{collections::BTreeMap, process::Command};

const FIELDS: [&str; 6] = [
    "user.name",
    "user.email",
    "user.signingkey",
    "core.sshCommand",
    "gpg.format",
    "commit.gpgsign",
];

fn git(args: &[&str], missing_status: Option<i32>) -> Result<String> {
    let output = Command::new("git")
        .args(["config", "--global"])
        .args(args)
        .output()
        .context("start git config")?;
    if output.status.success() {
        return Ok(String::from_utf8(output.stdout)?
            .trim_end_matches('\n')
            .to_owned());
    }
    if missing_status.is_some()
        && output.status.code() == missing_status
        && output.stderr.is_empty()
    {
        return Ok(String::new());
    }
    bail!(
        "git config failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

fn ssh_command(app: &App, key: &str) -> String {
    let private = app.expand(key.strip_suffix(".pub").unwrap_or(key));
    if private == app.expand("~/.ssh/id_ed25519") {
        return String::new();
    }
    format!(
        "ssh -o IdentitiesOnly=yes -i '{}'",
        private.display().to_string().replace('\'', "'\"'\"'")
    )
}

fn find(app: &App, target: &str) -> Result<(String, Identity)> {
    let mut ids = app.load()?.identities;
    if let Some(pair) = ids.remove_entry(target) {
        return Ok(pair);
    }
    let folded = target.to_lowercase();
    let mut matches = ids
        .into_iter()
        .filter(|(key, _)| key.to_lowercase() == folded);
    let pair = matches
        .next()
        .with_context(|| format!("identity {target:?} not found"))?;
    if matches.next().is_some() {
        bail!("ambiguous identity {target:?}. Use its exact name.")
    }
    Ok(pair)
}

pub fn list(app: &App, names: bool, json: bool) -> Result<()> {
    let ids = app.load()?.identities;
    if json {
        println!("{}", serde_json::to_string_pretty(&ids)?);
        return Ok(());
    }
    if names {
        for key in ids.keys() {
            println!("{key}");
        }
        return Ok(());
    }
    app.heading("Git identities");
    if ids.is_empty() {
        app.note("No identities configured.");
        app.field("Configuration", &app.config_path().display().to_string());
        return Ok(());
    }
    app.section("Configured identities");
    for (key, id) in ids {
        let name = id.get("name").map(String::as_str).unwrap_or("");
        let email = id.get("email").map(String::as_str).unwrap_or("");
        let author = match (name.is_empty(), email.is_empty()) {
            (false, false) => format!("{name} <{email}>"),
            (false, true) => name.into(),
            _ => email.into(),
        };
        app.field(&key, &author);
    }
    Ok(())
}

pub fn show(app: &App, target: Option<&str>, json: bool) -> Result<()> {
    let (title, fields) = if let Some(target) = target {
        let (name, mut fields) = find(app, target)?;
        if !json && let Some(key) = fields.get_mut("signing_key") {
            let ssh = ssh_command(app, key);
            *key = app.expand(key).display().to_string();
            fields.insert(
                "ssh_command (derived)".into(),
                if ssh.is_empty() {
                    "(default key, unset)".into()
                } else {
                    ssh
                },
            );
        }
        (name, fields)
    } else {
        let mut fields = BTreeMap::new();
        for key in FIELDS {
            fields.insert(key.into(), git(&["--get", key], Some(1))?);
        }
        ("Current identity".into(), fields)
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&fields)?);
    } else {
        app.heading(if target.is_some() {
            "Configured identity"
        } else {
            "Current Git identity"
        });
        if target.is_some() {
            app.field("Target", &title);
        }
        app.section("Author");
        let mut fields = fields;
        for (label, current, configured) in [
            ("Name", "user.name", "name"),
            ("Email", "user.email", "email"),
        ] {
            let key = if target.is_some() {
                configured
            } else {
                current
            };
            app.field(label, &fields.remove(key).unwrap_or_default());
        }
        if !fields.is_empty() {
            let keys = if target.is_some() {
                &[
                    ("signing_key", "Signing key"),
                    ("ssh_command (derived)", "SSH command (derived)"),
                ][..]
            } else {
                &[
                    ("user.signingkey", "Signing key"),
                    ("gpg.format", "Signing format"),
                    ("commit.gpgsign", "Sign commits"),
                    ("core.sshCommand", "SSH command"),
                ][..]
            };
            if keys.iter().any(|(k, _)| fields.contains_key(*k)) {
                app.section("SSH and signing");
                for (key, label) in keys {
                    if let Some(v) = fields.remove(*key) {
                        app.field(label, &v);
                    }
                }
            }
            if !fields.is_empty() {
                app.section("Additional settings");
                for (key, value) in fields {
                    app.field(&key, &value);
                }
            }
        }
    }
    Ok(())
}

pub fn switch(app: &App, target: &str) -> Result<()> {
    let (name, id) = find(app, target)?;
    app.heading(if app.dry {
        "Preview identity switch"
    } else {
        "Switch Git identity"
    });
    app.field("Target", &name);
    app.section("Global Git settings");
    let mut settings = Vec::new();
    for (field, key) in [("name", "user.name"), ("email", "user.email")] {
        if let Some(v) = id.get(field) {
            settings.push((key, v.clone()));
        }
    }
    if let Some(key) = id.get("signing_key") {
        settings.push(("user.signingkey", app.expand(key).display().to_string()));
        settings.push(("core.sshCommand", ssh_command(app, key)));
    }
    settings.extend([
        ("gpg.format", "ssh".into()),
        ("commit.gpgsign", "true".into()),
    ]);
    for (key, value) in settings {
        app.field(
            key,
            if key == "core.sshCommand" && value.is_empty() {
                "Use the default SSH command"
            } else {
                &value
            },
        );
        if !app.dry {
            if key == "core.sshCommand" && value.is_empty() {
                git(&["--unset-all", key], Some(5))?;
            } else {
                git(&["--replace-all", key, &value], None)?;
            }
        }
    }
    if app.dry {
        app.success("Preview complete. Git settings are unchanged.");
    } else {
        app.success(&format!("Switched to {name}"));
    }
    Ok(())
}
