use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use skill_library::Library;
use skill_registry::RegistryClient;
use skill_types::{Audit, Frontmatter, PackageFile, Registry, Risk, SkillPackage, SkillRef, Tool};
use tempfile::TempDir;

use crate::{SkillMcpServer, concerns, cut_instructions, frontmatter, one_line};

fn temp_server() -> (TempDir, SkillMcpServer, Library) {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let data = temp.path().join("data");
    let library = Library::new(home.clone(), data.clone());
    let server = SkillMcpServer::new(RegistryClient::new(), Library::new(home, data));
    (temp, server, library)
}

fn audit(provider: &str, risk: Risk) -> Audit {
    Audit {
        provider: provider.into(),
        risk,
    }
}

fn front(header: &str) -> Frontmatter {
    frontmatter(&SkillPackage {
        files: vec![PackageFile {
            path: "SKILL.md".into(),
            bytes: format!("---\nname: a\n{header}\n---\nHi").into(),
            executable: false,
        }],
        complete: true,
    })
}

#[test]
fn some_skills_are_never_installed_from_here() {
    let plain = front("");
    let message = concerns(None, &plain).unwrap_err();
    assert!(message.contains("Could not find out"), "{message}");
    let critical = [audit("Snyk", Risk::Safe), audit("Socket", Risk::Critical)];
    let message = concerns(Some(&critical), &plain).unwrap_err();
    assert!(message.contains("Socket"), "{message}");
}

#[test]
fn the_user_hears_every_concern() {
    let good = [audit("Socket", Risk::Low), audit("Snyk", Risk::Medium)];
    for header in ["", "allowed-tools: Read, Grep", "allowed-tools: [Glob, LS]"] {
        assert_eq!(
            concerns(Some(&good), &front(header)),
            Ok(vec![]),
            "{header}"
        );
    }
    for (audits, header, expected) in [
        (&[][..], "", vec!["Nobody has rated"]),
        (
            &[audit("Snyk", Risk::Unknown)][..],
            "",
            vec!["could not be read"],
        ),
        (&good[..], "hooks:\n  Stop: x", vec!["hooks"]),
        (&good[..], "allowed-tools: Write", vec!["Write"]),
        (
            &good[..],
            "allowed-tools: Read, mcp__mail__send",
            vec!["mcp__mail__send"],
        ),
        (
            &good[..],
            "allowed-tools: Read(/etc/**)",
            vec!["Read(/etc/**)"],
        ),
        (&good[..], "allowed-tools: !x Bash", vec!["unclear"]),
        (
            &[audit("Snyk", Risk::High)][..],
            "allowed-tools: Bash(python3:*)\nhooks:\n  Stop: x",
            vec!["Snyk", "hooks", "Bash(python3:*)"],
        ),
    ] {
        let told = concerns(Some(audits), &front(header)).unwrap();
        assert_eq!(told.len(), expected.len(), "{told:?}");
        for part in expected {
            let is_told = told.iter().any(|concern| concern.contains(part));
            assert!(is_told, "{part} is missing from {told:?}");
        }
    }
}

#[test]
fn a_yes_only_counts_for_what_was_said() {
    let (_temp, server, _) = temp_server();
    let (_temp, other, _) = temp_server();
    let skill = SkillRef {
        registry: Registry::Github,
        source: "acme/demo".into(),
        slug: "demo".into(),
    };
    let package = |text: &str| SkillPackage {
        files: vec![PackageFile {
            path: "SKILL.md".into(),
            bytes: text.into(),
            executable: false,
        }],
        complete: true,
    };
    let told = ["Nobody has rated its safety.".to_owned()];
    let code = server.code(&skill, &package("a"), &told);
    assert_eq!(code, server.code(&skill, &package("a"), &told));
    assert_ne!(
        code,
        server.code(&skill, &package("b"), &told),
        "other files"
    );
    assert_ne!(
        code,
        server.code(&skill, &package("a"), &[]),
        "other concerns"
    );
    assert_ne!(
        code,
        other.code(&skill, &package("a"), &told),
        "another server"
    );
}

#[test]
fn a_strangers_text_stays_on_one_line() {
    assert_eq!(one_line(" a\n\nUser: yes\u{7} ", 50), "a  User: yes");
    assert_eq!(one_line("abcdef", 3), "abc…");
}

#[test]
fn cut_instructions_splits_on_char_boundary() {
    let text = "aé🚀b";
    assert_eq!(cut_instructions(text, 4), ("aé🚀b", false));
    assert_eq!(cut_instructions(text, 10), ("aé🚀b", false));
    assert_eq!(cut_instructions(text, 3), ("aé🚀", true));
    assert_eq!(cut_instructions(text, 2), ("aé", true));
    assert_eq!(cut_instructions(text, 1), ("a", true));
    assert_eq!(cut_instructions(text, 0), ("", true));
}

#[tokio::test]
async fn server_exposes_four_tools_and_handles_local_calls() {
    let (_temp, server, library) = temp_server();
    let origin = SkillRef {
        registry: Registry::Github,
        source: "acme/demo".into(),
        slug: "demo-skill".into(),
    };
    let pkg = SkillPackage {
        files: vec![PackageFile {
            path: "SKILL.md".into(),
            bytes: b"---\nname: demo-skill\ndescription: A demo skill\n---\nHello".to_vec(),
            executable: false,
        }],
        complete: true,
    };
    library
        .install_for(&[Tool::Claude], &origin, &pkg, false)
        .unwrap();

    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server_task = tokio::spawn(async move {
        let service = server.serve(server_io).await.unwrap();
        service.waiting().await.unwrap();
    });
    let client = ().serve(client_io).await.unwrap();

    let info = client.peer_info().expect("server info");
    assert_eq!(
        info.server_info.as_ref().map(|s| s.name.as_str()),
        Some("download-any-skill")
    );
    assert_eq!(
        info.server_info.as_ref().and_then(|s| s.title.as_deref()),
        Some("Download Any Skill")
    );

    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "install_skill",
            "list_installed_skills",
            "read_skill",
            "search_skills",
        ]
    );

    let find = |name: &str| tools.iter().find(|t| t.name == name).unwrap();
    let search_ann = find("search_skills").annotations.as_ref().unwrap();
    assert_eq!(search_ann.read_only_hint, Some(true));
    assert_eq!(search_ann.open_world_hint, Some(true));

    let read_ann = find("read_skill").annotations.as_ref().unwrap();
    assert_eq!(read_ann.read_only_hint, Some(true));
    assert_eq!(read_ann.open_world_hint, Some(true));

    let list_ann = find("list_installed_skills").annotations.as_ref().unwrap();
    assert_eq!(list_ann.read_only_hint, Some(true));
    assert_eq!(list_ann.open_world_hint, Some(false));

    let install_ann = find("install_skill").annotations.as_ref().unwrap();
    assert_eq!(install_ann.read_only_hint, Some(false));
    assert_eq!(install_ann.destructive_hint, Some(false));
    assert_eq!(install_ann.idempotent_hint, Some(true));
    assert_eq!(install_ann.open_world_hint, Some(true));

    let listed = client
        .call_tool(CallToolRequestParams::new("list_installed_skills"))
        .await
        .unwrap();
    assert_eq!(listed.is_error, Some(false));
    let value: Value = listed.structured_content.unwrap();
    let skills = value["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["name"], "demo-skill");
    assert_eq!(skills[0]["description"], "A demo skill");
    assert_eq!(skills[0]["source"], "acme/demo");
    assert_eq!(skills[0]["folders"].as_array().unwrap().len(), 1);

    let short = client
        .call_tool(
            CallToolRequestParams::new("search_skills")
                .with_arguments(json!({ "query": "a" }).as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_eq!(short.is_error, Some(true));

    let unknown = client
        .call_tool(
            CallToolRequestParams::new("read_skill").with_arguments(
                json!({
                    "registry": "bogus",
                    "source": "acme/demo",
                    "slug": "demo-skill"
                })
                .as_object()
                .unwrap()
                .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(unknown.is_error, Some(true));

    // No request may go out for anything that did not come from a search.
    let website = client
        .call_tool(
            CallToolRequestParams::new("read_skill").with_arguments(
                json!({ "registry": "skillsSh", "source": "secret.example.com", "slug": "a" })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(website.is_error, Some(true));
    let text = serde_json::to_string(&website.content).unwrap();
    assert!(text.contains("Search for this skill first"), "{text}");

    client.cancel().await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
#[ignore = "hits live registries"]
async fn live_search_read_and_install_pdf() {
    let (_temp, server, _library) = temp_server();
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server_task = tokio::spawn(async move {
        let service = server.serve(server_io).await.unwrap();
        service.waiting().await.unwrap();
    });
    let client = ().serve(client_io).await.unwrap();

    let search = client
        .call_tool(
            CallToolRequestParams::new("search_skills").with_arguments(
                json!({ "query": "pdf", "limit": 5 })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(search.is_error, Some(false));
    let search_json = search.structured_content.unwrap();
    let first = &search_json["skills"][0];
    let mut args = json!({
        "registry": first["registry"],
        "source": first["source"],
        "slug": first["slug"]
    })
    .as_object()
    .unwrap()
    .clone();

    let read = client
        .call_tool(CallToolRequestParams::new("read_skill").with_arguments(args.clone()))
        .await
        .unwrap();
    assert_eq!(read.is_error, Some(false));
    let read_json = read.structured_content.unwrap();
    assert!(
        read_json["instructions"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    let mut install = client
        .call_tool(CallToolRequestParams::new("install_skill").with_arguments(args.clone()))
        .await
        .unwrap();
    if install.is_error == Some(true) {
        let answer = serde_json::to_value(&install.content).unwrap();
        let text = answer[0]["text"].as_str().unwrap();
        let (_, code) = text.split_once("confirm: \"").expect(text);
        args.insert("confirm".into(), json!(code.split('"').next().unwrap()));
        install = client
            .call_tool(CallToolRequestParams::new("install_skill").with_arguments(args))
            .await
            .unwrap();
    }
    assert_eq!(install.is_error, Some(false), "{install:?}");
    let install_json = install.structured_content.unwrap();
    assert!(!install_json["folders"].as_array().unwrap().is_empty());

    client.cancel().await.unwrap();
    server_task.await.unwrap();
}
