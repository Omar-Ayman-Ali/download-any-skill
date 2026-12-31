use serde_yaml_ng::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `allowed-tools`: tools the skill lets an agent use without asking.
    pub allowed_tools: Option<String>,
    /// The skill declares hooks, which run commands on agent events.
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
        return (Frontmatter::default(), text);
    };
    let parsed = match serde_yaml_ng::from_str::<Value>(yaml) {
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
            hooks: yaml.lines().any(|row| row.starts_with("hooks:")),
        },
    };
    (parsed, body)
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
