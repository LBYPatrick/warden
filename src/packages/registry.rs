pub(super) struct Manager {
    pub name: &'static str,
    pub key: &'static str,
    pub section: &'static str,
    pub os: &'static str,
    pub scan: &'static [&'static str],
    pub install: &'static [&'static str],
}
impl Manager {
    pub fn available_on_host(&self) -> bool {
        self.os.is_empty() || self.os == std::env::consts::OS
    }
    pub fn binary(&self) -> &'static str {
        if self.name == "apt" {
            "apt-get"
        } else {
            self.scan[0]
        }
    }
}
pub(super) static MANAGERS: &[Manager] = &[
    Manager {
        name: "brew",
        key: "brew",
        section: "formulae",
        os: "",
        scan: &["brew", "list", "--formula", "-1"],
        install: &["brew", "install"],
    },
    Manager {
        name: "cask",
        key: "brew",
        section: "casks",
        os: "",
        scan: &["brew", "list", "--cask", "-1"],
        install: &["brew", "install", "--cask"],
    },
    Manager {
        name: "mas",
        key: "mas",
        section: "apps",
        os: "macos",
        scan: &["mas", "list"],
        install: &["mas", "install"],
    },
    Manager {
        name: "apt",
        key: "apt",
        section: "packages",
        os: "linux",
        scan: &["apt-mark", "showmanual"],
        install: &["sudo", "apt-get", "install", "-y"],
    },
    Manager {
        name: "dnf",
        key: "dnf",
        section: "packages",
        os: "linux",
        scan: &["dnf", "repoquery", "--userinstalled", "--qf", "%{name}"],
        install: &["sudo", "dnf", "install", "-y"],
    },
    Manager {
        name: "pacman",
        key: "pacman",
        section: "packages",
        os: "linux",
        scan: &["pacman", "-Qqe"],
        install: &["sudo", "pacman", "-S", "--noconfirm"],
    },
    Manager {
        name: "apk",
        key: "apk",
        section: "packages",
        os: "linux",
        scan: &["apk", "list", "--installed"],
        install: &["sudo", "apk", "add"],
    },
    Manager {
        name: "snap",
        key: "snap",
        section: "packages",
        os: "linux",
        scan: &["snap", "list"],
        install: &["sudo", "snap", "install"],
    },
    Manager {
        name: "flatpak",
        key: "flatpak",
        section: "packages",
        os: "linux",
        scan: &["flatpak", "list", "--app", "--columns=application"],
        install: &["flatpak", "install", "-y"],
    },
    Manager {
        name: "cargo",
        key: "cargo",
        section: "packages",
        os: "",
        scan: &["cargo", "install", "--list"],
        install: &["cargo", "install"],
    },
    Manager {
        name: "npm",
        key: "npm",
        section: "packages",
        os: "",
        scan: &["npm", "list", "-g", "--depth=0", "--json"],
        install: &["npm", "install", "-g"],
    },
    Manager {
        name: "pnpm",
        key: "pnpm",
        section: "packages",
        os: "",
        scan: &["pnpm", "list", "-g", "--depth=0", "--json"],
        install: &["pnpm", "add", "-g"],
    },
    Manager {
        name: "pipx",
        key: "pipx",
        section: "packages",
        os: "",
        scan: &["pipx", "list", "--short"],
        install: &["pipx", "install"],
    },
];
