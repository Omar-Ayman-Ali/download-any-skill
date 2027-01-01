use serde_yaml_ng::Value;

/// What `allowed_tools` says when a header does not show for certain which tools it allows.
pub const UNCLEAR: &str = "unclear";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `allowed-tools`: tools the skill lets an agent use without asking, or [`UNCLEAR`].
    pub allowed_tools: Option<String>,
    /// The skill declares hooks, which run commands on agent events. Also true when the header is
    /// written in a way that could hide them.
    pub hooks: bool,
}

/// Splits `SKILL.md` into its frontmatter and body.
///
/// Many real headers are not valid YAML, most often because of a colon in an unquoted description.
/// Those are read as if the text had quotes.
///
/// Agents read headers with other parsers than this one. So a header that is still not plain could
/// show them something that is not seen here, and counts as one with hooks and any tool.
pub fn split_frontmatter(text: &str) -> (Frontmatter, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some((yaml, body)) = fences(text) else {
        // An agent may see a whole header here.
        let front = match text.trim_start_matches(is_blank).starts_with("---") {
            true => Frontmatter::unclear(None, None),
            false => Frontmatter::default(),
        };
        return (front, text);
    };
    // With space after it, a closing line may not count as one elsewhere, and dashes inside may.
    let header = &text[..text.len() - body.len()];
    let has_clear_end = header
        .lines()
        .all(|row| row == "---" || !row.contains("---"));
    let front = parse(yaml)
        .or_else(|| parse(&quote_texts(yaml)?))
        .filter(|value| has_clear_end && is_plain_header(value) && !is_odd(yaml))
        .map(|value| Frontmatter {
            name: scalar(&value, "name"),
            description: scalar(&value, "description"),
            allowed_tools: tools(&value),
            hooks: value.get("hooks").is_some_and(|hooks| !hooks.is_null()),
        })
        .unwrap_or_else(|| Frontmatter::unclear(line(yaml, "name"), line(yaml, "description")));
    (front, body)
}

impl Frontmatter {
    fn unclear(name: Option<String>, description: Option<String>) -> Self {
        Self {
            name,
            description,
            allowed_tools: Some(UNCLEAR.into()),
            hooks: true,
        }
    }
}

fn tools(header: &Value) -> Option<String> {
    let tools = match header.get("allowed-tools")? {
        Value::Null => return None,
        Value::String(tools) => tools.trim().to_owned(),
        Value::Sequence(tools) => {
            let tools: Option<Vec<_>> = tools.iter().map(Value::as_str).collect();
            tools.map_or(UNCLEAR.into(), |tools| tools.join(", "))
        }
        _ => UNCLEAR.into(),
    };
    (!tools.is_empty()).then_some(tools)
}

fn is_blank(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Has characters that some parsers take for the end of a line and others do not.
fn is_odd(text: &str) -> bool {
    let is_odd = |c: char| {
        matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') || (c.is_control() && !"\n\r\t".contains(c))
    };
    text.contains(is_odd) || text.replace("\r\n", "\n").contains('\r')
}

const MAX_BYTES: usize = 16 * 1024;

/// Parsing takes very long when a header is huge or nested very deeply. Real ones are neither.
fn parse(yaml: &str) -> Option<Value> {
    const MAX_BRACKETS: usize = 200;
    if yaml.len() > MAX_BYTES || yaml.matches(['[', '{']).count() > MAX_BRACKETS {
        return None;
    }
    serde_yaml_ng::from_str(yaml).ok()
}

/// Puts quotes around every value that is broken by itself. `None` when anything but a key is at the
/// start of a line, or when such a value could hide hooks or tools.
fn quote_texts(yaml: &str) -> Option<String> {
    if yaml.len() > MAX_BYTES {
        return None;
    }
    let mut fixed = String::with_capacity(yaml.len() + 64);
    let mut rows = yaml.lines().peekable();
    while let Some(first) = rows.next() {
        if first.trim().is_empty() || first.starts_with('#') {
            continue;
        }
        let (key, value) = first.split_once(':')?;
        let is_key = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
        if key.is_empty()
            || !key.chars().all(is_key)
            || !(value.is_empty() || value.starts_with([' ', '\t']))
        {
            return None;
        }
        let mut text = first.to_owned();
        while let Some(row) =
            rows.next_if(|row| row.trim().is_empty() || row.starts_with([' ', '\t', '-']))
        {
            text.push('\n');
            text.push_str(row);
        }
        if parse(&text).is_some() || matches!(key, "hooks" | "allowed-tools") {
            fixed.push_str(&text);
        } else {
            // Some parsers take a line below a broken value for a key of the header.
            let (_, below) = text.split_once('\n').unwrap_or_default();
            if ["hooks", "allowed-tools", "\\"]
                .iter()
                .any(|key| below.contains(key))
            {
                return None;
            }
            let value: Vec<_> = text[key.len() + 1..].lines().map(str::trim).collect();
            let value = value.join(" ");
            let value = value.trim().trim_matches(['"', '\'']);
            fixed.push_str(&format!("{key}: '{}'", value.replace('\'', "''")));
        }
        fixed.push('\n');
    }
    Some(fixed)
}

fn is_plain_header(value: &Value) -> bool {
    fn is_plain(value: &Value) -> bool {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => true,
            Value::Sequence(items) => items.iter().all(is_plain),
            Value::Mapping(map) => map.iter().all(|(key, value)| {
                // `<<` takes over the keys of another part.
                matches!(key, Value::String(key) if key != "<<") && is_plain(value)
            }),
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
            "---\ndescription: a: b\rhooks: {Stop: x}\n---\nBody",
            "---\rname: a\rhooks: {Stop: x}\r---\rBody",
            "---\n{name: a, name: b,\ndescription: t, hooks: {Stop: x}}\n---\nBody",
            "---\nbase: &a\n  \"\\x68ooks\": {Stop: x}\n\"<\\x3c\": *a\n---\nBody",
            "---\na: \"\nhooks: {Stop: x}\nb: --- \"\n---\nBody",
            "---\na: b: c\n? \"hoo\\\n  ks\"\n: {Stop: x}\n---\nBody",
            "\n---\nhooks: {Stop: x}\n---\nBody",
            "---\nargument-hint: [file] [style]\n\thooks: {Stop: x}\n---\nBody",
            "---\ntags:\n- a\n- b\n\thooks: {Stop: x}\n---\nBody",
            "---\na: [b] c\n\t\"hoo\\x6bs\": {Stop: x}\n---\nBody",
        ] {
            assert!(hooks(hidden), "{hidden:?}");
        }
        for harmless in [
            "---\ndescription: Use for: React hooks\n---\nCustom hooks: see below.",
            "---\nname: react-hooks\ndescription: Use for: React hooks: all\n  of them\n---\nBody",
            "---\nname: a\nargument-hint: [file] [hooks: yes]\nmetadata:\n  note: a: b\n---\nBody",
            "---\nname: a\nhooks:\n---\nBody",
            "# Hooks\nhooks: not a header",
        ] {
            assert!(!hooks(harmless), "{harmless:?}");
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
            "allowed-tools: {Bash: yes}",
            "allowed-tools:\n  - Read\n  - [Bash]",
            "allowed-tools: Read # a\rallowed-tools: Bash",
            "a: b: c\n? \"allowed-\\\n  tools\"\n: Bash",
        ] {
            assert_eq!(tools(hidden).as_deref(), Some("unclear"), "{hidden}");
        }
    }

    #[test]
    fn reads_text_that_is_broken_by_itself() {
        let of = |yaml: &str| split_frontmatter(&format!("---\n{yaml}\n---\n")).0;
        let front = of(
            "name: 'it's'\n# note\ndescription: \"Say \"hi\" when: asked\n  or not\"\nallowed-tools:\n- Read\nhooks:",
        );
        assert_eq!(front.name.as_deref(), Some("it's"));
        assert_eq!(
            front.description.as_deref(),
            Some("Say \"hi\" when: asked or not")
        );
        assert_eq!(front.allowed_tools.as_deref(), Some("Read"));
        assert!(!front.hooks);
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
