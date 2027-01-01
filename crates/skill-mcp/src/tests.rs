use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use skill_library::Library;
use skill_registry::RegistryClient;
use skill_types::{Audit, PackageFile, Registry, Risk, SkillPackage, SkillRef, Tool};
use tempfile::TempDir;

use crate::{SkillMcpServer, check_audits, check_hooks, cut_instructions, frontmatter};

fn temp_server() -> (TempDir, SkillMcpServer, Library) {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let data = temp.path().join("data");
    let library = Library::new(home.clone(), data.clone());
    let server = SkillMcpServer::new(RegistryClient::new(), Library::new(home, data));
    (temp, server, library)
}

#[test]
fn check_audits_enforces_risk_rules() {
    let err = check_audits(None, false).unwrap_err();
    assert!(err.contains("Could not check whether this skill is safe"));
    let err = check_audits(None, true).unwrap_err();
    assert!(err.contains("Could not check whether this skill is safe"));

    let critical = [Audit {
        provider: "Socket".into(),
        risk: Risk::Critical,
    }];
    let err = check_audits(Some(&critical), true).unwrap_err();
    assert!(err.contains("Socket"));
    assert!(err.contains("app"));

    let high = [Audit {
        provider: "Snyk".into(),
        risk: Risk::High,
    }];
    let err = check_audits(Some(&high), false).unwrap_err();
    assert!(err.contains("Snyk"));
    assert!(err.contains("user_accepted_risk: true"));
    assert!(check_audits(Some(&high), true).is_ok());

    let low = [Audit {
        provider: "Socket".into(),
        risk: Risk::Low,
    }];
    assert!(check_audits(Some(&low), false).is_ok());
    assert!(check_audits(Some(&[]), false).is_ok());
}

#[test]
fn a_skill_with_hooks_needs_the_user() {
    let package = |text: &str| SkillPackage {
        files: vec![PackageFile {
            path: "SKILL.md".into(),
            bytes: text.into(),
            executable: false,
        }],
        complete: true,
    };
    let hooks = frontmatter(&package(
        "---\nname: a\nhooks:\n  Stop:\n    - command: ./run.sh\n---\nHi",
    ));
    assert!(check_hooks(&hooks, false).unwrap_err().contains("hooks"));
    assert!(check_hooks(&hooks, true).is_ok());

    let plain = frontmatter(&package("---\nname: a\nallowed-tools: Read\n---\nHi"));
    assert!(check_hooks(&plain, false).is_ok());
    assert_eq!(plain.allowed_tools.as_deref(), Some("Read"));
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
    if install.is_error == Some(true) && format!("{install:?}").contains("user_accepted_risk: true")
    {
        args.insert("user_accepted_risk".into(), json!(true));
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
