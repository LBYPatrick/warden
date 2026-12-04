use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::{Result, ensure};

/// Split a configuration directive into its keyword and argument string.
fn directive(line: &str) -> (&str, &str) {
    let line = line.trim_start_matches([' ', '\t']);
    let end = line.find([' ', '\t', '=']).unwrap_or(line.len());
    let value = line[end..].trim_start_matches([' ', '\t']);
    (
        &line[..end],
        value
            .strip_prefix('=')
            .unwrap_or(value)
            .trim_start_matches([' ', '\t']),
    )
}

fn ssh_value(s: &str) -> Result<(String, &str)> {
    let mut value = String::new();
    let mut quote = None;
    let mut chars = s.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == '\\'
            && let Some(&(_, next)) = chars.peek()
            && (matches!(next, '\\' | '\'' | '"')
                || (quote.is_none() && matches!(next, ' ' | '\t')))
        {
            value.push(next);
            chars.next();
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() && matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if quote.is_none() && matches!(ch, ' ' | '\t') {
            return Ok((value, &s[index..]));
        } else {
            value.push(ch);
        }
    }
    ensure!(quote.is_none(), "Invalid quoted SSH argument");
    Ok((value, ""))
}

pub(super) fn rewrite(
    text: &str,
    mut convert: impl FnMut(&str) -> Result<String>,
) -> Result<String> {
    let mut result = String::new();
    let mut identities = BTreeSet::new();
    for line in text.lines() {
        let (key, args) = directive(line);
        if ["Host", "Match", "Include"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            identities.clear();
        }
        if key.eq_ignore_ascii_case("IdentityFile") && !args.is_empty() {
            let (value, suffix) = ssh_value(args)?;
            let replacement = convert(&value)?;
            let tail = suffix.trim_start_matches([' ', '\t']);
            if (tail.is_empty() || tail.starts_with('#')) && !identities.insert(replacement.clone())
            {
                if !tail.is_empty() {
                    result.push_str(&line[..line.len() - line.trim_start().len()]);
                    result.push_str(tail);
                    result.push('\n');
                }
                continue;
            }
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
            let name = format!(
                "{} {}",
                keyword.to_ascii_lowercase(),
                args.trim_end_matches([' ', '\t'])
            );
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

#[derive(Clone, Ord, PartialOrd, Eq, PartialEq)]
enum Selector {
    Host(Vec<String>),
    Literal(String),
}

fn selector(header: &str) -> Selector {
    // Match exec can contain a case-sensitive shell expression. Keep its arguments intact.
    if let Some(mut args) = header.strip_prefix("host ") {
        let mut patterns = Vec::new();
        while !args.is_empty() && !args.starts_with('#') {
            let Ok((word, rest)) = ssh_value(args) else {
                return Selector::Literal(header.to_owned());
            };
            patterns.push(word);
            args = rest.trim_start_matches([' ', '\t']);
        }
        patterns.sort();
        patterns.dedup();
        return Selector::Host(patterns);
    }
    Selector::Literal(header.to_owned())
}

pub(super) fn merge(local: &str, incoming: &str) -> String {
    let mut local = sections(local);
    let incoming = sections(incoming);
    if local.preamble.is_empty() {
        local.preamble = incoming.preamble;
    } else {
        for line in incoming.preamble.lines() {
            if !line.trim().is_empty() && !local.preamble.lines().any(|existing| existing == line) {
                local.preamble.push_str(line);
                local.preamble.push('\n');
            }
        }
    }
    // Preserve the incoming order. Repeated Host blocks can set different options
    // before and after a wildcard block. Moving them together changes precedence.
    let mut seen = BTreeSet::new();
    let mut positions: BTreeMap<Selector, VecDeque<usize>> = BTreeMap::new();
    let mut blocks = Vec::new();
    for (name, block) in &incoming.blocks {
        let key = selector(name);
        if matches!(key, Selector::Host(_)) {
            let body: Vec<_> = block
                .lines()
                .skip(1)
                .map(directive)
                .filter(|(keyword, _)| !keyword.is_empty())
                .map(|(keyword, args)| (keyword.to_ascii_lowercase(), args))
                .collect();
            if !seen.insert((key.clone(), body)) {
                continue;
            }
        }
        positions.entry(key).or_default().push_back(blocks.len());
        blocks.push(block.as_str());
    }

    // Keep local-only blocks beside their matching neighbors.
    let mut before = vec![String::new(); blocks.len() + 1];
    let mut pending = String::new();
    let mut after = 0;
    for (name, block) in local.blocks {
        if let Some(indices) = positions.get_mut(&selector(&name)) {
            if let Some(index) = indices.pop_front() {
                before[index.max(after)].push_str(&pending);
                pending.clear();
                after = after.max(index + 1);
            }
        } else {
            pending.push_str(&block);
        }
    }
    before[after].push_str(&pending);
    let mut merged = local.preamble;
    for (gap, block) in before.iter().zip(blocks) {
        merged.push_str(gap);
        merged.push_str(block);
    }
    merged.push_str(before.last().unwrap());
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

    #[test]
    fn host_pattern_sets_match_across_round_trips() {
        let original = "Host=alpha   beta !lab # here\n User old\n";
        let incoming = "hOST 'beta' !lab alpha alpha # there\n User new\n";
        let duplicate = "Host alpha !lab beta\n\tuser=new\n";
        let other_alias = "Host other\n User new\n";
        let archive = format!("{incoming}{duplicate}{other_alias}");
        let merged = merge(original, &archive);
        assert_eq!(merged, format!("{incoming}{other_alias}"));
        assert_eq!(merge(&merged, &archive), merged);
        assert_eq!(merge("", &archive), merged);
    }

    #[test]
    fn host_matching_preserves_case_negation_and_argument_boundaries() {
        let separate = [
            ("host WORK", "host work"),
            ("host work#local", "host work #local"),
            ("host work !lab", "host work lab"),
            ("host \"a b\"", "host a b"),
            (r"host w\ork", "host work"),
            ("match exec \"Case A\"", "match exec \"case a\""),
        ];
        for (local, remote) in separate {
            assert!(selector(local) != selector(remote));
        }
    }

    #[test]
    fn merge_keeps_repeated_hosts_in_order_around_other_blocks() {
        let first = "Host web\n User alice\n";
        let fallback = "Host *\n Port 2200\n";
        let last = "Host web\n Port 22\n";
        let local_only = "Host here\n User local\n";
        let archive = format!("{first}{fallback}{last}");
        assert_eq!(merge(&archive, &archive), archive);
        assert_eq!(merge(fallback, &archive), archive);
        let local = format!("{first}{local_only}{fallback}{last}");
        assert_eq!(merge(&local, &archive), local);
    }

    #[test]
    fn rewrite_collapses_duplicate_key_paths_only_in_the_same_scope() {
        let text = "Host a\n IdentityFile old\n IdentityFile copy # spare\n Include more\n IdentityFile old\nHost b\n IdentityFile copy\n";
        let rewritten = rewrite(text, |_| Ok("same".into())).unwrap();
        let expected = "Host a\n IdentityFile same\n # spare\n Include more\n IdentityFile same\nHost b\n IdentityFile same\n";
        assert_eq!(rewritten, expected);
        assert_eq!(rewrite(&rewritten, |p| Ok(p.to_owned())).unwrap(), expected);
    }
}
