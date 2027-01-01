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
    let mut parsed = match serde_yaml_ng::from_str::<Value>(yaml) {
        Ok(value @ Value::Mapping(_)) => Frontmatter {
            name: scalar(&value, "name"),
            description: scalar(&value, "description"),
            allowed_tools: match value.get("allowed-tools") {
                Some(Value::Sequence(tools)) => {
                    let tools: Vec<_> = tools.iter().filter_map(Value::as_str).collect();
                    (!tools.is_empty()).then(|| tools.join(", "))
                }
                _ => scalar(&value, "allowed-tools"),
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
    // Agents read headers with other parsers, which take some that this one does not and follow
    // merge keys. Then it is not enough that no hooks were found.
    let is_plain = serde_yaml_ng::from_str::<Value>(yaml).is_ok() && !yaml.contains("<<");
    if !is_plain {
        parsed.suspect(yaml);
    }
    // With space after it, a closing line may not count as one elsewhere.
    let header = &text[..text.len() - body.len()];
    if header
        .lines()
        .any(|row| row != "---" && row.trim_end() == "---")
    {
        parsed.suspect(text);
    }
    (parsed, body)
}

impl Frontmatter {
    /// Expects the worse of a header that cannot be read for certain.
    fn suspect(&mut self, text: &str) {
        let escapes = ["\\x", "\\u", "\\U"];
        let hides_names = escapes.iter().any(|escape| text.contains(escape));
        self.hooks |= hides_names || has_key(text, "hooks");
        if has_key(text, "allowed-tools") && text.to_lowercase().contains("bash") {
            self.allowed_tools = Some("Bash".into());
        }
    }
}

/// Finds `key:` however it is written: indented, quoted or with space before the colon.
fn has_key(text: &str, key: &str) -> bool {
    text.match_indices(key).any(|(at, _)| {
        text[at + key.len()..]
            .trim_start_matches(['"', '\''])
            .trim_start()
            .starts_with(':')
    })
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
        let text = "---\ndescription: a: b\n'allowed-tools' :\n  - Bash(rm:*)\n---\n";
        let tools = split_frontmatter(text).0.allowed_tools;
        assert_eq!(tools.as_deref(), Some("Bash"));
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
