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
    if !names {
        app.heading("Identities");
    }
    if ids.is_empty() && !names {
        println!(
            "No identities. Add an identity to {}",
            app.config_path().display()
        );
    }
    for (key, id) in ids {
        if names {
            println!("{key}");
        } else {
            println!(
                "  {key:22} {} <{}>",
                id.get("name").map_or("", String::as_str),
                id.get("email").map_or("", String::as_str)
            );
        }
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
        app.heading(&title);
        for (key, v) in fields {
            println!("  {key:22} {}", if v.is_empty() { "(not set)" } else { &v });
        }
    }
    Ok(())
}

pub fn switch(app: &App, target: &str) -> Result<()> {
    let (name, id) = find(app, target)?;
    app.heading(&format!("Identity · {name}"));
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
        println!("  {key:22} {value}");
        if !app.dry {
            if key == "core.sshCommand" && value.is_empty() {
                git(&["--unset-all", key], Some(5))?;
            } else {
                git(&["--replace-all", key, &value], None)?;
            }
        }
    }
    if app.dry {
        println!("Preview complete");
    } else {
        println!("Switched to {name}");
    }
    Ok(())
}
