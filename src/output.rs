//! Human-readable CLI output. Machine output and live child processes write directly.
use crate::App;
use std::{
    borrow::Cow,
    env,
    io::{self, IsTerminal},
    sync::OnceLock,
};
use textwrap::{Options, WordSplitter};
use unicode_width::UnicodeWidthStr;

fn width(terminal: bool) -> usize {
    if !terminal {
        return usize::MAX;
    }
    if let Ok((cols, _)) = crossterm::terminal::size()
        && cols > 0
    {
        return usize::from(cols).min(100);
    }
    88
}

fn clean(text: &str) -> Cow<'_, str> {
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Cow::Owned(
            text.chars()
                .map(|c| {
                    if c == '\t' {
                        ' '
                    } else if c.is_control() && c != '\n' {
                        '�'
                    } else {
                        c
                    }
                })
                .collect(),
        );
    }
    Cow::Borrowed(text)
}

fn paint(text: &str, code: &str, color: bool) -> String {
    if color {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.into()
    }
}

fn wrap(text: &str, width: usize) -> Vec<Cow<'_, str>> {
    if text.len() <= width {
        return text.split('\n').map(Cow::Borrowed).collect();
    }
    textwrap::wrap(
        text,
        Options::new(width.max(1)).word_splitter(WordSplitter::NoHyphenation),
    )
}

fn dumb_terminal() -> bool {
    env::var_os("TERM").is_some_and(|value| value == "dumb")
}

impl App {
    fn color(&self) -> bool {
        !self.no_color && io::stdout().is_terminal() && !dumb_terminal()
    }

    pub fn heading(&self, title: &str) {
        static ACCENT: OnceLock<String> = OnceLock::new();
        let color = self.color();
        let brand = if color {
            let code = ACCENT.get_or_init(|| {
                let (r, g, b) = crate::tui::accent_rgb(&self.home);
                format!("1;38;2;{r};{g};{b}")
            });
            paint("Warden", code, true)
        } else {
            "Warden".into()
        };
        let width = width(io::stdout().is_terminal());
        let title = clean(title);
        let divider = paint("/", "2", color);
        println!();
        for (i, part) in wrap(&title, width.saturating_sub(11)).iter().enumerate() {
            let text = paint(part, "1", color);
            if i == 0 {
                println!("  {brand} {divider} {text}");
            } else {
                println!("           {text}");
            }
        }
    }

    pub fn section(&self, title: &str) {
        println!();
        for line in wrap(
            &clean(title),
            width(io::stdout().is_terminal()).saturating_sub(2),
        ) {
            println!("  {}", paint(&line, "1", self.color()));
        }
    }

    pub fn field(&self, label: &str, value: &str) {
        let cols = width(io::stdout().is_terminal());
        let label = clean(label);
        let value = clean(if value.is_empty() { "—" } else { value });
        let available = cols.saturating_sub(4);
        let column = (available / 3).clamp(1, 22);
        let stacked = cols < 36 || label.width() > column;
        let indent = if stacked { 6 } else { column + 6 };
        if stacked {
            for line in wrap(&label, available) {
                println!("    {}", paint(&line, "2", self.color()));
            }
        }
        for (n, line) in wrap(&value, cols.saturating_sub(indent))
            .into_iter()
            .enumerate()
        {
            if n == 0 && !stacked {
                let space = column - label.width() + 2;
                println!(
                    "    {}{:space$}{line}",
                    paint(&label, "2", self.color()),
                    ""
                );
            } else {
                println!("{:indent$}{line}", "");
            }
        }
    }

    pub fn note(&self, text: &str) {
        for line in wrap(
            &clean(text),
            width(io::stdout().is_terminal()).saturating_sub(2),
        ) {
            println!("  {line}");
        }
    }

    pub fn success(&self, text: &str) {
        let mark = paint("✓", "32", self.color());
        println!();
        for (n, line) in wrap(
            &clean(text),
            width(io::stdout().is_terminal()).saturating_sub(4),
        )
        .into_iter()
        .enumerate()
        {
            println!("  {} {line}", if n == 0 { &mark } else { " " });
        }
    }

    pub fn warning(&self, text: &str) {
        diagnostic("Warning", "33", text, !self.no_color);
    }
}

fn diagnostic(label: &str, code: &str, text: &str, allow_color: bool) {
    let tty = io::stderr().is_terminal();
    let tag = paint(label, code, allow_color && tty && !dumb_terminal());
    let indent = label.len() + 4;
    for (n, line) in wrap(&clean(text), width(tty).saturating_sub(indent))
        .into_iter()
        .enumerate()
    {
        if n == 0 {
            eprintln!("  {tag}  {line}");
        } else {
            eprintln!("{:indent$}{line}", "");
        }
    }
}

pub fn error(text: &str) {
    let plain = env::args_os()
        .skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--no-color")
        || env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
        || crate::truthy("WARDEN_NO_COLOR");
    diagnostic("Error", "1;31", text, !plain);
}
