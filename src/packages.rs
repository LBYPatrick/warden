mod inventory;
mod process;
mod recipes;
mod registry;
use crate::{App, write_atomic};
use anyhow::{Context, Result, bail, ensure};
pub use inventory::scan;
use inventory::{installed, parse, tool_installed};
pub use process::ChildFailure;
use process::{capture, live, lookup, script};
use recipes::TOOLS;
use registry::{MANAGERS, Manager};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn manager(name: &str) -> Option<&'static Manager> {
    MANAGERS.iter().find(|m| m.name == name)
}
fn id<'a>(manager: &str, pkg: &'a str) -> &'a str {
    if manager == "mas" {
        pkg.split(':').next().unwrap_or(pkg)
    } else {
        pkg
    }
}
fn groups(specs: &[String], any: bool) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for spec in specs {
        let (mgr, pkg) = spec
            .split_once(':')
            .with_context(|| format!("invalid package spec {spec:?}"))?;
        ensure!(
            !pkg.trim().is_empty() && !pkg.starts_with('-') && !pkg.contains(char::is_control),
            "invalid package spec {spec:?}"
        );
        let mgr = mgr.to_ascii_lowercase();
        if mgr == "tool" {
            ensure!(
                TOOLS.iter().any(|t| t.name == pkg),
                "unknown developer tool {pkg:?}"
            );
            ensure!(
                pkg != "xcode" || cfg!(target_os = "macos"),
                "xcode requires macOS"
            );
        } else {
            let m = manager(&mgr).with_context(|| format!("unknown manager {mgr:?}"))?;
            ensure!(
                any || m.available_on_host(),
                "{} is unavailable on {} (use --any to override)",
                mgr,
                std::env::consts::OS
            );
            if mgr == "mas" {
                let n = id("mas", pkg);
                ensure!(
                    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
                    "invalid App Store ID in {spec:?}"
                );
            }
        }
        groups.entry(mgr).or_default().insert(pkg.to_owned());
    }
    Ok(groups)
}

fn ensure_brew(app: &App) -> Result<()> {
    if lookup("brew").is_some() {
        return Ok(());
    }
    if app.dry {
        println!("Would set up Homebrew");
        return Ok(());
    }
    script(
        r#"warden_tmp="$(mktemp -d)"
trap 'rm -rf "$warden_tmp"' EXIT
curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh -o "$warden_tmp/install.sh"
NONINTERACTIVE=1 /bin/bash "$warden_tmp/install.sh""#,
    )
}
fn bootstrap(app: &App, m: &Manager) -> Result<()> {
    if lookup(m.binary()).is_some() {
        return Ok(());
    }
    let args = match (std::env::consts::OS, m.name) {
        ("macos", "brew" | "cask") => return ensure_brew(app),
        ("macos", "mas" | "pipx") => {
            ensure_brew(app)?;
            vec!["brew", "install", m.name]
        }
        ("linux", "snap" | "flatpak" | "pipx") if lookup("apt-get").is_some() => vec![
            "sudo",
            "apt-get",
            "install",
            "-y",
            if m.name == "snap" { "snapd" } else { m.name },
        ],
        _ => return Ok(()),
    };
    if app.dry {
        println!("Would set up {}", m.name);
        return Ok(());
    }
    live(&args, 10)
}
fn install_args(m: &Manager, force: bool) -> Vec<&str> {
    let mut args = m.install.to_vec();
    if force {
        match m.name {
            "brew" | "cask" => args[1] = "reinstall",
            "apt" => args.push("--reinstall"),
            "cargo" | "pipx" => args.push("--force"),
            _ => (),
        }
    }
    args
}
#[derive(Default)]
struct Outcome {
    installed: usize,
    skipped: usize,
    failed: Vec<String>,
    saved: BTreeMap<String, BTreeSet<String>>,
}
impl Outcome {
    fn success(&mut self, mgr: &str, pkg: &str, already: bool) {
        if already {
            self.skipped += 1;
            println!("Already installed  {mgr}:{pkg}")
        } else {
            self.installed += 1
        }
        self.saved
            .entry(mgr.to_owned())
            .or_default()
            .insert(pkg.to_owned());
    }
    fn fail(&mut self, mgr: &str, pkg: &str) {
        self.failed.push(format!("{mgr}:{pkg}"))
    }
}
fn install_tools(app: &App, pkgs: &BTreeSet<String>, force: bool, result: &mut Outcome) {
    for name in pkgs {
        let t = TOOLS
            .iter()
            .find(|t| t.name == name)
            .expect("validated tool");
        if !force && tool_installed(t) {
            result.success("tool", name, true);
            continue;
        }
        if app.dry {
            println!("Would install  tool:{name}");
            continue;
        }
        let setup = if t.name == "android-tools" && cfg!(target_os = "macos") {
            ensure_brew(app)
        } else {
            Ok(())
        };
        match setup.and_then(|()| script(t.script)) {
            Ok(()) => result.success("tool", name, false),
            Err(e) => {
                eprintln!("{e:#}");
                result.fail("tool", name);
            }
        }
    }
}

fn apt_cache() -> Option<BTreeSet<String>> {
    if let Err(e) = live(&["sudo", "apt-get", "update", "-qq"], 10) {
        eprintln!("APT index refresh failed. Using the existing cache. {e:#}");
    }
    match capture(&["apt-cache", "pkgnames"]) {
        Ok(s) if !s.trim().is_empty() => Some(s.split_whitespace().map(str::to_owned).collect()),
        _ => {
            eprintln!("APT cache unavailable. Trying the requested packages.");
            None
        }
    }
}
fn apt_name(spec: &str) -> &str {
    spec.split([':', '=', '/']).next().unwrap_or(spec)
}

fn install_group(
    app: &App,
    m: &Manager,
    pkgs: &BTreeSet<String>,
    force: bool,
    result: &mut Outcome,
) -> Result<()> {
    // Existing pipx and mas installations can run without Homebrew.
    let current = if !force && lookup(m.binary()).is_some() {
        installed(m)?
    } else {
        BTreeSet::new()
    };
    let current: BTreeSet<_> = current.iter().map(|p| id(m.name, p)).collect();
    let mut todo = Vec::new();
    for p in pkgs {
        if current.contains(id(m.name, p)) {
            result.success(m.name, p, true)
        } else {
            todo.push(p.as_str())
        }
    }
    if todo.is_empty() {
        return Ok(());
    }
    bootstrap(app, m)?;
    if app.dry {
        for p in todo {
            println!("Would install  {}:{p}", m.name);
        }
        return Ok(());
    }
    if m.name == "apt"
        && let Some(cache) = apt_cache()
    {
        todo.retain(|p| {
            if cache.contains(apt_name(p)) {
                true
            } else {
                eprintln!("Unavailable  {p}");
                result.fail("apt", p);
                false
            }
        });
    }
    if todo.is_empty() {
        return Ok(());
    }
    let base = install_args(m, force);
    if matches!(m.name, "apt" | "brew" | "cask") && todo.len() > 1 {
        let mut cmd = base.clone();
        cmd.extend(&todo);
        if live(&cmd, 20).is_ok() {
            for p in todo {
                result.success(m.name, p, false)
            }
            return Ok(());
        }
        eprintln!("Bulk install failed. Retrying each package.");
    }
    for p in todo {
        let mut cmd = base.clone();
        cmd.push(id(m.name, p));
        println!("Installing  {}:{p}", m.name);
        match live(&cmd, 10) {
            Ok(()) => result.success(m.name, p, false),
            Err(e) => {
                eprintln!("{e:#}");
                result.fail(m.name, p)
            }
        }
    }
    Ok(())
}
pub fn install(app: &App, specs: &[String], force: bool, save: bool, any: bool) -> Result<()> {
    let groups = groups(specs, any)?;
    if save {
        app.load()?;
    }
    let mut result = Outcome::default();
    for (name, pkgs) in groups {
        if let Some(m) = manager(&name) {
            if let Err(e) = install_group(app, m, &pkgs, force, &mut result) {
                eprintln!("{e:#}");
                for p in &pkgs {
                    if !result.saved.get(&name).is_some_and(|s| s.contains(p)) {
                        result.fail(&name, p)
                    }
                }
            }
        } else {
            install_tools(app, &pkgs, force, &mut result)
        }
    }
    if save && !app.dry && !result.saved.is_empty() {
        let mut config = app.load()?;
        for (name, mut values) in result.saved {
            let dest = if let Some(m) = manager(&name) {
                config
                    .packages
                    .entry(m.key.to_owned())
                    .or_default()
                    .entry(m.section.to_owned())
                    .or_default()
            } else {
                &mut config.tools
            };
            values.extend(std::mem::take(dest));
            *dest = values.into_iter().collect();
        }
        app.save(&config)?;
    }
    println!(
        "{} installed · {} already present · {} failed",
        result.installed,
        result.skipped,
        result.failed.len()
    );
    ensure!(
        result.failed.is_empty(),
        "installation failed: {}",
        result.failed.join(", ")
    );
    Ok(())
}
pub fn apply(app: &App, force: bool) -> Result<()> {
    let config = app.load()?;
    let mut specs = Vec::new();
    for m in MANAGERS.iter().filter(|m| m.available_on_host()) {
        if let Some(pkgs) = config.packages.get(m.key).and_then(|s| s.get(m.section)) {
            specs.extend(pkgs.iter().map(|p| format!("{}:{p}", m.name)));
        }
    }
    specs.extend(
        config
            .tools
            .iter()
            .filter(|t| t.as_str() != "xcode" || cfg!(target_os = "macos"))
            .map(|t| format!("tool:{t}")),
    );
    install(app, &specs, force, false, false)
}
pub fn deps(app: &App, output: Option<&str>) -> Result<()> {
    let raw = capture(&["brew", "deps", "--installed", "--for-each"])?;
    let leaves = capture(&["brew", "leaves"]).unwrap_or_else(|e| {
        eprintln!("Could not read Homebrew leaves. {e:#}");
        String::new()
    });
    let all_leaves: BTreeSet<_> = leaves.split_whitespace().collect();
    let casks = capture(&["brew", "list", "--cask", "-1"])
        .and_then(|s| parse("cask", &s))
        .unwrap_or_else(|e| {
            eprintln!("Could not read Homebrew casks. {e:#}");
            BTreeSet::new()
        });
    let mut formulae = BTreeMap::new();
    let mut leaves = BTreeSet::new();
    for line in raw.lines() {
        if let Some((name, dependencies)) = line.split_once(':') {
            let name = name.trim();
            let is_leaf = all_leaves.contains(name);
            if is_leaf {
                leaves.insert(name);
            }
            formulae.insert(name,json!({"dependencies":dependencies.split_whitespace().collect::<BTreeSet<_>>(),"is_leaf":is_leaf}));
        }
    }
    let data = json!({"formulae":formulae,"leaves":leaves,"casks":casks,"summary":{"total_formulae":formulae.len(),"total_casks":casks.len(),"leaves":leaves.len(),"dependencies_only":formulae.len()-leaves.len()}});
    let text = format!("{}\n", serde_json::to_string_pretty(&data)?);
    if let Some(path) = output {
        if app.dry {
            println!("Would write  {path}");
        } else {
            write_atomic(&app.expand(path), text.as_bytes(), 0o600)?;
        }
    } else {
        print!("{text}")
    }
    Ok(())
}
pub fn mole(app: &App, args: &[String], json: bool) -> Result<()> {
    ensure!(cfg!(target_os = "macos"), "Mole requires macOS");
    let mut cmd = vec!["mo"];
    let Some((action, rest)) = args.split_first() else {
        bail!("usage: warden mole <clean|optimize|analyze|status>")
    };
    ensure!(
        matches!(action.as_str(), "clean" | "optimize" | "analyze" | "status"),
        "unknown Mole command {action:?}"
    );
    ensure!(
        rest.is_empty() || action == "analyze" && rest.len() == 1,
        "unexpected Mole arguments"
    );
    ensure!(!json || action == "status", "--json requires mole status");
    cmd.extend(args.iter().map(String::as_str));
    if json {
        cmd.push("--json");
    }
    if app.dry && matches!(action.as_str(), "clean" | "optimize") {
        cmd.push("--dry-run");
    }
    if lookup("mo").is_none() {
        if app.dry {
            println!(
                "Would set up Mole via Homebrew\nWould run  {}",
                cmd.join(" ")
            );
            return Ok(());
        }
        ensure_brew(app)?;
        live(&["brew", "install", "mole"], 10)?;
    }
    live(&cmd, 0)
}
pub fn help(_app: &App, any: bool) -> Result<()> {
    println!("Usage  warden pkg install MANAGER:PKG [MANAGER:PKG ...]");
    for m in MANAGERS.iter().filter(|m| any || m.available_on_host()) {
        println!(
            "  {:22} {}",
            m.name,
            if lookup(m.binary()).is_some() {
                "available"
            } else {
                "not installed"
            }
        );
    }
    println!(
        "  {:22} {}",
        "tool",
        TOOLS
            .iter()
            .filter(|t| t.name != "xcode" || cfg!(target_os = "macos"))
            .map(|t| t.name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!("Options  --save  --any  -f, --force  --dry-run  -c PATH  --no-color");
    Ok(())
}
