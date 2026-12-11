use anyhow::{Context, Result, bail};
use std::{
    env, fmt, fs,
    io::{Read, Seek},
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::PathBuf,
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

#[derive(Debug)]
pub struct ChildFailure {
    pub code: i32,
}
impl fmt::Display for ChildFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "command exited with status {}", self.code)
    }
}
impl std::error::Error for ChildFailure {}
pub(super) fn lookup(program: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .filter(|p| !p.as_os_str().is_empty())
        .chain(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/home/linuxbrew/.linuxbrew/bin",
            ]
            .map(PathBuf::from),
        )
        .map(|p| p.join(program))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}
fn root_without_sudo() -> bool {
    // geteuid has no preconditions and does not modify process state.
    cfg!(target_os = "linux") && unsafe { libc::geteuid() } == 0 && lookup("sudo").is_none()
}

fn command(args: &[&str]) -> Command {
    // Minimal Linux systems can run as root without sudo.
    let args = if args[0] == "sudo" && root_without_sudo() {
        &args[1..]
    } else {
        args
    };
    let mut cmd = Command::new(lookup(args[0]).unwrap_or_else(|| PathBuf::from(args[0])));
    cmd.args(&args[1..]);
    if crate::truthy("WARDEN_USE_CN") {
        cmd.envs([
            ("RUSTUP_DIST_SERVER", "https://rsproxy.cn"),
            ("RUSTUP_UPDATE_ROOT", "https://rsproxy.cn/rustup"),
            ("FNM_NODE_DIST_MIRROR", "https://npmmirror.com/mirrors/node"),
            ("NPM_CONFIG_REGISTRY", "https://registry.npmmirror.com"),
            ("PIP_INDEX_URL", "https://mirrors.aliyun.com/pypi/simple/"),
            (
                "HOMEBREW_BREW_GIT_REMOTE",
                "https://mirrors.ustc.edu.cn/brew.git",
            ),
            (
                "HOMEBREW_CORE_GIT_REMOTE",
                "https://mirrors.ustc.edu.cn/homebrew-core.git",
            ),
            (
                "HOMEBREW_BOTTLE_DOMAIN",
                "https://mirrors.ustc.edu.cn/homebrew-bottles",
            ),
            (
                "HOMEBREW_API_DOMAIN",
                "https://mirrors.ustc.edu.cn/homebrew-bottles/api",
            ),
        ]);
    }
    cmd
}
fn run(mut cmd: Command, limit: Option<Duration>) -> Result<ExitStatus> {
    let program = cmd.get_program().to_owned();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("start {}", program.to_string_lossy()))?;
    match limit {
        None => Ok(child.wait()?),
        Some(limit) => match child.wait_timeout(limit)? {
            Some(status) => Ok(status),
            None => {
                let _ = child.kill();
                child.wait()?;
                bail!("{} timed out", program.to_string_lossy())
            }
        },
    }
}
fn check(status: ExitStatus) -> Result<()> {
    if !status.success() {
        return Err(ChildFailure {
            code: status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
        }
        .into());
    }
    Ok(())
}
pub(super) fn live(args: &[&str], minutes: u64) -> Result<()> {
    let limit = (minutes > 0).then(|| Duration::from_secs(minutes * 60));
    check(run(command(args), limit)?).with_context(|| format!("run {}", args[0]))
}
pub(super) fn capture(args: &[&str]) -> Result<String> {
    capture_inventory(args, None)
}

// Some inventory commands use a distinct status for an empty result.
pub(super) fn capture_inventory(args: &[&str], empty_status: Option<i32>) -> Result<String> {
    let mut out = tempfile::tempfile()?;
    let mut err = tempfile::tempfile()?;
    let mut cmd = command(args);
    cmd.stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?);
    let status = run(cmd, Some(Duration::from_secs(600)))?;
    if let Some(expected) = empty_status
        && status.code() == Some(expected)
        && out.metadata()?.len() == 0
        && err.metadata()?.len() == 0
    {
        return Ok(String::new());
    }
    if !status.success() {
        err.rewind()?;
        let mut bytes = Vec::new();
        err.take(8192).read_to_end(&mut bytes)?;
        check(status).with_context(|| {
            format!(
                "run {}: {}",
                args[0],
                String::from_utf8_lossy(&bytes).trim()
            )
        })?;
    }
    out.rewind()?;
    let mut text = String::new();
    out.read_to_string(&mut text)?;
    Ok(text)
}
pub(super) fn script(text: &str) -> Result<()> {
    let script = if crate::truthy("WARDEN_USE_CN") {
        let mut s = text.replace("https://sh.rustup.rs", "https://rsproxy.cn/rustup-init.sh");
        for url in [
            "https://fnm.vercel.app/install",
            "https://get.pnpm.io/install.sh",
            "https://sdk.cloud.google.com",
            "https://github.com/",
            "https://raw.githubusercontent.com/",
        ] {
            s = s.replace(url, &format!("https://ghp.ci/{url}"));
        }
        s
    } else {
        text.to_owned()
    };
    // The AWS and Android installers call sudo from their fixed shell recipes.
    let script = if root_without_sudo() {
        format!("sudo() {{ \"$@\"; }}\n{script}")
    } else {
        script
    };
    live(&["bash", "-euo", "pipefail", "-c", &script], 10)
}
