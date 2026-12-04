use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result};

use crate::App;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Action {
    Switch(String),
    Scan,
    Apply,
    Backup(&'static str),
    Restore(String),
    Update,
    Mole(&'static str),
}

impl Action {
    fn args(&self) -> Vec<&str> {
        match self {
            Self::Switch(name) => vec!["id", "switch", "--", name],
            Self::Restore(path) => vec!["restore", "--", path],
            Self::Scan => vec!["pkg", "scan"],
            Self::Apply => vec!["pkg", "apply"],
            Self::Backup(modules) => vec!["backup", "-m", modules],
            Self::Update => vec!["update"],
            Self::Mole(command) => vec!["mole", command],
        }
    }

    pub fn description(&self) -> String {
        match self {
            Self::Switch(name) => format!("Switch the global Git identity to {name}."),
            Self::Scan => "Save the installed packages and tools.".into(),
            Self::Apply => "Install the packages and tools from the configuration.".into(),
            Self::Backup(modules) => format!("Create a backup for these modules: {modules}."),
            Self::Restore(path) => format!("Restore the selected archive:\n{path}"),
            Self::Update => "Install the latest Warden release.".into(),
            Self::Mole(command) => format!("Run Mole {command}."),
        }
    }

    pub fn interactive(&self) -> bool {
        matches!(self, Self::Mole(_) | Self::Apply)
    }

    pub fn command(&self, app: &App) -> Result<Command> {
        let mut cmd = Command::new(std::env::current_exe()?);
        if let Some(config) = &app.config_file {
            cmd.arg("-c").arg(config);
        }
        if app.dry {
            cmd.arg("--dry-run");
        }
        if app.no_color || !self.interactive() {
            cmd.arg("--no-color");
        }
        cmd.args(self.args());
        Ok(cmd)
    }
}

// Keep stdout and stderr in order without blocking the drawing thread on a pipe.
pub(super) struct Operation {
    child: Option<Child>,
    log: File,
}

impl Operation {
    pub fn start(mut cmd: Command) -> Result<Self> {
        let log = tempfile::tempfile()?;
        let child = cmd
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log.try_clone()?)
            .spawn()
            .context("Start Warden command")?;
        Ok(Self {
            child: Some(child),
            log,
        })
    }

    pub fn result(&mut self) -> Result<Option<String>> {
        let Some(status) = self.child.as_mut().expect("running operation").try_wait()? else {
            return Ok(None);
        };
        self.child = None;
        // Keep the last part of a large log, including the command status.
        const LIMIT: u64 = 512 * 1024;
        let start = self.log.metadata()?.len().saturating_sub(LIMIT);
        self.log.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![];
        self.log.read_to_end(&mut bytes)?;
        let mut result = String::new();
        if start > 0 {
            result.push_str("Earlier output omitted.\n");
        }
        result.extend(
            String::from_utf8_lossy(&bytes)
                .chars()
                .filter(|&c| c == '\n' || c == '\t' || !c.is_control()),
        );
        if !status.success() {
            result.push_str(&format!("\nCommand failed ({status})."));
        } else if result.trim().is_empty() {
            result.push_str("Command complete.");
        }
        Ok(Some(result))
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            // The unreaped group leader owns this PID, including when it just exited.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_option_like_values() {
        assert_eq!(
            Action::Switch("--help".into()).args(),
            ["id", "switch", "--", "--help"]
        );
        assert_eq!(
            Action::Restore("-x y".into()).args(),
            ["restore", "--", "-x y"]
        );
    }
}
