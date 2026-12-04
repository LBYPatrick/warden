use anyhow::{Result, ensure};

/// Split a configuration directive into its keyword and argument string.
fn directive(line: &str) -> (&str, &str) {
    let line = line.trim_start();
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let value = line[end..].trim_start();
    (
        &line[..end],
        value.strip_prefix('=').unwrap_or(value).trim_start(),
    )
}

fn ssh_value(s: &str) -> Result<(String, &str)> {
    let mut value = String::new();
    let mut escaped = false;
    let mut quote = None;
    for (index, ch) in s.char_indices() {
        if escaped {
            value.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() && matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if quote.is_none() && ch.is_whitespace() {
            return Ok((value, &s[index..]));
        } else {
            value.push(ch);
        }
    }
    ensure!(!escaped && quote.is_none(), "Invalid quoted SSH key path");
    Ok((value, ""))
}

pub(super) fn rewrite(
    text: &str,
    mut convert: impl FnMut(&str) -> Result<String>,
) -> Result<String> {
    let mut result = String::new();
    for line in text.lines() {
        let (key, args) = directive(line);
        if key.eq_ignore_ascii_case("IdentityFile") && !args.is_empty() {
            let (value, suffix) = ssh_value(args)?;
            let replacement = convert(&value)?;
            if replacement == value {
                result.push_str(line);
            } else {
                ensure!(
                    !replacement.contains(['\n', '\r', '\0']),
                    "Invalid SSH key path"
                );
                result.push_str(&line[..line.len() - line.trim_start().len()]);
                result.push_str("IdentityFile ");
                if replacement
                    .contains(|c: char| c.is_whitespace() || matches!(c, '\\' | '"' | '\'' | '#'))
                {
                    result.push('"');
                    result.push_str(&replacement.replace('\\', "\\\\").replace('"', "\\\""));
                    result.push('"');
                } else {
                    result.push_str(&replacement);
                }
                result.push_str(suffix);
            }
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Sections {
    pub preamble: String,
    pub blocks: Vec<(String, String)>,
}

pub(super) fn sections(text: &str) -> Sections {
    let mut sections = Sections::default();
    for line in text.lines() {
        let (keyword, args) = directive(line);
        if keyword.eq_ignore_ascii_case("Host") || keyword.eq_ignore_ascii_case("Match") {
            // Keep Match arguments case-sensitive. A command can contain quoted whitespace.
            let name = format!("{} {}", keyword.to_ascii_lowercase(), args.trim_end());
            sections.blocks.push((name, String::new()));
        }
        let dest = sections
            .blocks
            .last_mut()
            .map(|b| &mut b.1)
            .unwrap_or(&mut sections.preamble);
        dest.push_str(line);
        dest.push('\n');
    }
    sections
}

pub(super) fn merge(local: &str, incoming: &str) -> String {
    if local.trim().is_empty() {
        return incoming.to_owned();
    }
    let mut local = sections(local);
    let incoming = sections(incoming);
    for line in incoming.preamble.lines() {
        if !line.trim().is_empty() && !local.preamble.lines().any(|existing| existing == line) {
            local.preamble.push_str(line);
            local.preamble.push('\n');
        }
    }
    // Replace all matching blocks as one group. Repeated Host blocks are valid.
    let mut inserted = std::collections::BTreeSet::new();
    let mut merged = local.preamble;
    for (name, block) in local.blocks {
        if incoming.blocks.iter().any(|b| b.0 == name) {
            if inserted.insert(name.clone()) {
                for (_, text) in incoming.blocks.iter().filter(|b| b.0 == name) {
                    merged.push_str(text);
                }
            }
        } else {
            merged.push_str(&block);
        }
    }
    for (name, block) in incoming.blocks {
        if !inserted.contains(&name) {
            merged.push_str(&block);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_equals_and_quoted_paths() {
        let text = "Host=work\n IdentityFile \"~/old key\" # local\n";
        let rewritten = rewrite(text, |path| {
            assert_eq!(path, "~/old key");
            Ok("/new key".into())
        })
        .unwrap();
        assert_eq!(rewritten, "Host=work\n IdentityFile \"/new key\" # local\n");
        assert_eq!(sections(text).blocks.len(), 1);
    }

    #[test]
    fn merge_preserves_global_settings_and_repeated_blocks() {
        let original = "Include local\nHost=work\n User old\n";
        let incoming = "Include other\nHost work\n User new\nHost work\n Port 22\n";
        let merged = merge(original, incoming);
        assert_eq!(merged, format!("Include local\n{incoming}"));
        assert_eq!(merge(&merged, incoming), merged);
    }
}
