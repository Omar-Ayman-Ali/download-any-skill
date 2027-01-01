use serde_yaml_ng::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `allowed-tools`: tools the skill lets an agent use without asking.
    pub allowed_tools: Option<String>,
    /// The skill declares hooks, which run commands on agent events. Also true when the header is
    /// written in a way that could hide them.
    pub hooks: bool,
}

/// Splits `SKILL.md` into its frontmatter and body.
///
/// Real skills often contain YAML that a strict parser rejects, most commonly an
/// unquoted description with a colon in it. Those fall back to reading the
/// top-level `name:` and `description:` lines as plain text.
///
/// Agents read headers with other parsers than this one. So when a header is not plain, what it
/// seems to allow is not believed, see [`Frontmatter::suspect`].
pub fn split_frontmatter(text: &str) -> (Frontmatter, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some((yaml, body)) = fences(text) else {
        // An agent may see the end of a header here that this does not.
        let mut front = Frontmatter::default();
        if text.starts_with("---") {
            front.suspect(text);
        }
        return (front, text);
    };
    let parsed = parse(yaml);
    let mut front = match &parsed {
        Some(value @ Value::Mapping(_)) => Frontmatter {
            name: scalar(value, "name"),
            description: scalar(value, "description"),
            allowed_tools: match value.get("allowed-tools") {
                Some(Value::Sequence(tools)) => {
                    let tools: Vec<_> = tools.iter().filter_map(Value::as_str).collect();
                    (!tools.is_empty()).then(|| tools.join(", "))
                }
                _ => scalar(value, "allowed-tools"),
            },
            hooks: value.get("hooks").is_some_and(|hooks| !hooks.is_null()),
        },
        _ => Frontmatter {
            name: line(yaml, "name"),
            description: line(yaml, "description"),
            allowed_tools: line(yaml, "allowed-tools"),
            hooks: false,
        },
    };
    let is_plain = parsed.as_ref().is_some_and(is_plain_header)
        && !yaml.contains("<<")
        && !yaml.contains(is_odd);
    if !is_plain {
        front.suspect(yaml);
    }
    // With space after it, a closing line may not count as one elsewhere.
    let header = &text[..text.len() - body.len()];
    if header
        .lines()
        .any(|row| row != "---" && row.trim_end() == "---")
    {
        front.suspect(text);
    }
    (front, body)
}

impl Frontmatter {
    /// Expects the worse of a header that cannot be read for certain: hooks as soon as the word is
    /// there, and any tool unless there is one clear list.
    fn suspect(&mut self, text: &str) {
        let escapes = ["\\x", "\\u", "\\U"];
        self.hooks |= mentions(text, "hooks") || escapes.iter().any(|escape| text.contains(escape));
        match text.matches("allowed-tools").count() {
            0 => {}
            1 if self.allowed_tools.is_some() => {}
            _ => self.allowed_tools = Some("unclear".into()),
        }
    }
}

/// `word` anywhere but in a description of one plain line, which often talks about such things.
fn mentions(text: &str, word: &str) -> bool {
    text.split('\n')
        .filter(|row| !row.starts_with("description:") || row.trim_end().contains(is_odd))
        .any(|row| row.contains(word))
}

/// Characters that some parsers take for the end of a line and others do not.
fn is_odd(c: char) -> bool {
    matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') || (c.is_control() && !"\n\r\t".contains(c))
}

/// Parsing takes very long when a header is huge or nested very deeply. Real ones are neither.
fn parse(yaml: &str) -> Option<Value> {
    const MAX_BYTES: usize = 16 * 1024;
    const MAX_BRACKETS: usize = 200;
    if yaml.len() > MAX_BYTES || yaml.matches(['[', '{']).count() > MAX_BRACKETS {
        return None;
    }
    serde_yaml_ng::from_str(yaml).ok()
}

fn is_plain_header(value: &Value) -> bool {
    fn is_plain(value: &Value) -> bool {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => true,
            Value::Sequence(items) => items.iter().all(is_plain),
            Value::Mapping(map) => map
                .iter()
                .all(|(key, value)| matches!(key, Value::String(_)) && is_plain(value)),
            Value::Tagged(_) => false,
        }
    }
    // `is_mapping` and its like look through tags.
    matches!(value, Value::Mapping(_)) && is_plain(value)
}

fn fences(text: &str) -> Option<(&str, &str)> {
    let first = text.split_inclusive('\n').next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut end = first.len();
    for row in text[first.len()..].split_inclusive('\n') {
        if row.trim_end() == "---" {
            return Some((
                &text[first.len()..end],
                text[end + row.len()..].trim_start(),
            ));
        }
        end += row.len();
    }
    None
}

fn scalar(value: &Value, key: &str) -> Option<String> {
    let text = match value.get(key)? {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn line(yaml: &str, key: &str) -> Option<String> {
    let mut rows = yaml.lines();
    let first = rows
        .find_map(|row| row.strip_prefix(key)?.strip_prefix(':'))?
        .trim();
    let mut parts = Vec::new();
    if !matches!(first, "" | "|" | ">" | "|-" | ">-" | "|+" | ">+") {
        parts.push(first);
    }
    parts.extend(
        rows.take_while(|row| row.starts_with([' ', '\t']))
            .map(str::trim),
    );
    let text = parts.join(" ");
    let text = text.trim().trim_matches(['"', '\'']);
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> (Option<String>, Option<String>, String) {
        let (front, body) = split_frontmatter(text);
        (front.name, front.description, body.to_owned())
    }

    #[test]
    fn reads_plain_and_folded_values() {
        let (name, description, body) =
            read("---\nname: pdf\ndescription: >\n  Read\n  files.\n---\n\n# PDF\n");
        assert_eq!(name.as_deref(), Some("pdf"));
        assert_eq!(description.as_deref(), Some("Read files."));
        assert_eq!(body, "# PDF\n");
    }

    #[test]
    fn survives_an_unquoted_colon_and_windows_line_endings() {
        let (name, description, body) =
            read("---\r\nname: pdf\r\ndescription: Use for: PDFs\r\n---\r\nBody");
        assert_eq!(name.as_deref(), Some("pdf"));
        assert_eq!(description.as_deref(), Some("Use for: PDFs"));
        assert_eq!(body, "Body");
    }

    #[test]
    fn reads_what_a_skill_is_allowed_to_do() {
        let of = |yaml: &str| {
            let text = format!("---\n{yaml}\n---\n");
            let front = split_frontmatter(&text).0;
            (front.allowed_tools, front.hooks)
        };
        assert_eq!(
            of("allowed-tools: Bash(git:*), Read"),
            (Some("Bash(git:*), Read".into()), false)
        );
        assert_eq!(
            of("allowed-tools:\n  - Bash\n  - Read"),
            (Some("Bash, Read".into()), false)
        );
        assert_eq!(of("hooks:\n  Stop:\n    - hooks: []"), (None, true));
        assert_eq!(
            of("description: a: b\nallowed-tools: Bash\nhooks:\n  Stop: x"),
            (Some("Bash".into()), true)
        );
        assert_eq!(of("name: pdf"), (None, false));
    }

    #[test]
    fn hooks_cannot_hide_behind_an_odd_header() {
        let hooks = |text: &str| split_frontmatter(text).0.hooks;
        for hidden in [
            "---\nname: a\nhooks:\n  Stop: x\nlicense: MIT ---\nBody",
            "---\nbase: &a\n  hooks:\n    Stop: x\n<<: *a\n---\nBody",
            "---\nname: a\nname: b\n\"hooks\":\n  Stop: x\n---\nBody",
            "---\ndescription: a: b\n\"hooks\":\n  Stop: x\n---\nBody",
            "---\ndescription: a: b\nhooks :\n  Stop: x\n---\nBody",
            "---\ndescription: a: b\n\"hoo\\u006bs\":\n  Stop: x\n---\nBody",
            "---\n{name: a, hooks: {Stop: x}}\n---\nBody",
            "---\nname: a\n--- \nhooks:\n  Stop: x\n---\nBody",
            "---\nname: a\n!x hooks:\n  Stop: x\n---\nBody",
            "---\n!x\nname: a\nhooks:\n  Stop: x\n---\nBody",
            "---\nname: a # \u{2028}\"\nhooks: {Stop: x}\nb: \"\n---\nBody",
            "---\nname: a # \u{85}\"\nhooks: {Stop: x}\nb: \"\n---\nBody",
            "---\nname: a\n\u{1}\n? hooks #\n: {Stop: x}\n---\nBody",
            "---\ndescription: a: b\u{2028}hooks: {Stop: x}\n---\nBody",
        ] {
            assert!(hooks(hidden), "{hidden}");
        }
        for harmless in [
            "---\ndescription: Use for: React hooks\n---\nCustom hooks: see below.",
            "---\nname: a\nhooks:\n---\nBody",
            "# Hooks\nhooks: not a header",
        ] {
            assert!(!hooks(harmless), "{harmless}");
        }
    }

    #[test]
    fn tools_cannot_hide_behind_an_odd_header() {
        let tools = |header: &str| {
            let text = format!("---\n{header}\n---\n");
            split_frontmatter(&text).0.allowed_tools
        };
        assert_eq!(
            tools("description: a: b\nallowed-tools: Read, Grep").as_deref(),
            Some("Read, Grep"),
            "one clear list"
        );
        for hidden in [
            "description: a: b\n'allowed-tools' :\n  - Bash(rm:*)",
            "allowed-tools: Read\nallowed-tools: Bash",
            "base: &a {allowed-tools: Bash}\n<<: *a",
            "allowed-tools: !x Bash",
        ] {
            assert_eq!(tools(hidden).as_deref(), Some("unclear"), "{hidden}");
        }
    }

    #[test]
    fn a_huge_header_is_not_parsed() {
        let started = std::time::Instant::now();
        for filler in [
            "[".repeat(200_000),
            "a: b\n".repeat(60_000),
            "[".repeat(10_000),
        ] {
            let text = format!("---\nname: big\nx: {filler}\nhooks: {{Stop: x}}\n---\nBody");
            let (front, body) = split_frontmatter(&text);
            assert_eq!(front.name.as_deref(), Some("big"));
            assert!(front.hooks);
            assert_eq!(body, "Body");
        }
        assert!(started.elapsed().as_secs() < 2, "{:?}", started.elapsed());
    }

    #[test]
    fn leaves_text_without_frontmatter_alone() {
        assert_eq!(
            read("# Hi\n---\nname: x\n---\n"),
            (None, None, "# Hi\n---\nname: x\n---\n".into())
        );
        assert_eq!(
            read("---\nname: never closed"),
            (None, None, "---\nname: never closed".into())
        );
    }
}
