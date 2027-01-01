use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use skill_types::{Registry, Risk, SkillError, SkillPackage, SkillRef, SkillSummary};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::http::{
    Endpoints, MAX_FILE_BYTES, MAX_FILES, git_blob_sha1, normalize_skill_name,
    validate_github_owner, validate_github_repo, validate_public_host, validate_rel_path,
    validate_single_slug,
};
use crate::{Contents, RegistryClient, claw_hub, github};

fn test_client(
    skills_sh: &str,
    audit: &str,
    claw_hub: &str,
    github_api: &str,
    github_raw: &str,
) -> RegistryClient {
    RegistryClient::with_endpoints(Endpoints {
        skills_sh: skills_sh.into(),
        audit: audit.into(),
        claw_hub: claw_hub.into(),
        github_api: github_api.into(),
        github_raw: github_raw.into(),
        git_clone_base: skills_sh.into(),
        allow_insecure_hosts: true,
        disable_git: true,
    })
}

fn make_zip(entries: &[(&str, &[u8], Option<u32>, CompressionMethod)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (name, bytes, mode, method) in entries {
            // On Windows the writer would leave out the permissions.
            let mut opts = SimpleFileOptions::default()
                .compression_method(*method)
                .system(zip::System::Unix);
            if let Some(m) = mode {
                opts = opts.unix_permissions(*m);
            }
            writer.start_file(*name, opts).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[tokio::test]
async fn search_merges_exact_first_interleaves_and_dedups() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/search"))
        .and(query_param("q", "react"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [
                { "source": "a/r", "skillId": "react-one", "name": "react-one", "installs": 10 },
                { "source": "a/r", "skillId": "react", "name": "react", "installs": 50 },
                { "source": "a/r", "skillId": "react-two", "name": "react-two", "installs": 5 },
                { "source": "a/r", "skillId": "react-one", "name": "react-one", "installs": 10 }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("q", "react"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [
                {
                    "displayName": "React Helper",
                    "canonicalUrl": "/alice/skills/react-helper",
                    "downloads": 20,
                    "native": {
                        "ownerHandle": "alice",
                        "skill": {
                            "slug": "react-helper",
                            "summary": "Helps with React",
                            "isSuspicious": true
                        }
                    }
                },
                {
                    "displayName": "React",
                    "canonicalUrl": "/bob/skills/react",
                    "downloads": 30,
                    "native": {
                        "ownerHandle": "bob",
                        "skill": {
                            "slug": "react",
                            "summary": "Exact match",
                            "isSuspicious": false
                        }
                    }
                },
                {
                    "displayName": "React Extra",
                    "canonicalUrl": "/carol/skills/react-extra",
                    "downloads": 1,
                    "native": {
                        "ownerHandle": "carol",
                        "skill": { "slug": "react-extra", "summary": "Extra" }
                    }
                }
            ]
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let short = client.search(" r ", |_| {}).await;
    assert!(short.skills.is_empty() && short.failures.is_empty());

    let res = client.search("  react ", |_| {}).await;
    assert!(res.failures.is_empty());
    let keys: Vec<(Registry, &str, &str)> = res
        .skills
        .iter()
        .map(|s| {
            (
                s.skill.registry,
                s.skill.source.as_str(),
                s.skill.slug.as_str(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (Registry::SkillsSh, "a/r", "react"),
            (Registry::ClawHub, "bob", "react"),
            (Registry::SkillsSh, "a/r", "react-one"),
            (Registry::ClawHub, "alice", "react-helper"),
            (Registry::SkillsSh, "a/r", "react-two"),
            (Registry::ClawHub, "carol", "react-extra"),
        ]
    );
    assert!(res.skills[3].flagged);
    assert!(!res.skills[1].flagged);
}

#[tokio::test]
async fn search_shows_the_first_directory_before_the_slow_one_answers() {
    let server = MockServer::start().await;
    let slow = |body| {
        ResponseTemplate::new(200)
            .set_delay(std::time::Duration::from_millis(300))
            .set_body_json(body)
    };
    Mock::given(path("/api/search"))
        .respond_with(slow(json!({
            "skills": [{ "source": "a/r", "skillId": "react", "name": "react", "installs": 50 }]
        })))
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .and(query_param("q", "react"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "slug": "react-helper", "ownerHandle": "alice" }]
        })))
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .and(query_param("q", "nothing"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "results": [] })))
        .mount(&server)
        .await;
    let url = server.uri();
    let client = test_client(&url, &url, &url, &url, &url);
    let slugs = |results: &skill_types::SearchResults| -> Vec<String> {
        results
            .skills
            .iter()
            .map(|s| s.skill.slug.clone())
            .collect()
    };

    let mut early = None;
    let all = client.search("react", |found| early = Some(found)).await;
    assert_eq!(slugs(&early.unwrap()), ["react-helper"]);
    assert_eq!(slugs(&all), ["react", "react-helper"]);

    // An empty answer is not worth showing.
    let mut early = None;
    let all = client.search("nothing", |found| early = Some(found)).await;
    assert!(early.is_none());
    assert_eq!(slugs(&all), ["react"]);
}

#[tokio::test]
async fn search_survives_one_registry_failing() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [
                {
                    "displayName": "PDF",
                    "canonicalUrl": "/alice/skills/pdf",
                    "downloads": 99,
                    "native": {
                        "ownerHandle": "alice",
                        "skill": { "slug": "pdf", "summary": "Read PDFs", "isSuspicious": false }
                    }
                }
            ]
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let res = client.search("pdf", |_| {}).await;
    assert_eq!(res.skills.len(), 1);
    assert_eq!(res.skills[0].skill.registry, Registry::ClawHub);
    assert_eq!(res.failures.len(), 1);
    assert_eq!(res.failures[0].registry, Registry::SkillsSh);
    assert!(!res.failures[0].message.is_empty());
}

#[test]
fn parses_github_url_forms() {
    let u = github::parse_github_query("https://github.com/anthropics/skills").unwrap();
    assert!(u.is_url);
    assert_eq!(
        (u.owner.as_str(), u.repo.as_str(), u.subpath),
        ("anthropics", "skills", None)
    );

    let u = github::parse_github_query("http://www.github.com/org/repo.git/").unwrap();
    assert!(u.is_url);
    assert_eq!((u.owner.as_str(), u.repo.as_str()), ("org", "repo"));

    let u = github::parse_github_query("github.com/org/repo/tree/main/skills/pdf").unwrap();
    assert!(u.is_url);
    assert_eq!(u.git_ref.as_deref(), Some("main"));
    assert_eq!(u.subpath.as_deref(), Some("skills/pdf"));

    let u = github::parse_github_query("https://github.com/org/repo/blob/dev/SKILL.md").unwrap();
    assert!(u.is_url);
    assert_eq!(u.git_ref.as_deref(), Some("dev"));
    assert_eq!(u.subpath.as_deref(), Some("."));

    let u =
        github::parse_github_query("https://github.com/org/repo/blob/main/a/b/SKILL.md").unwrap();
    assert_eq!(u.subpath.as_deref(), Some("a/b"));

    let u = github::parse_github_query("vercel-labs/agent-skills").unwrap();
    assert!(!u.is_url);
    assert_eq!(
        (u.owner.as_str(), u.repo.as_str()),
        ("vercel-labs", "agent-skills")
    );

    assert!(github::parse_github_query("open.feishu.cn/lark-event").is_none());
    assert!(github::parse_github_query("github.com/../repo").is_none());
    assert!(github::parse_github_query("github.com/org/..").is_none());
}

#[tokio::test]
async fn owner_repo_search_puts_github_first_and_is_silent_when_missing() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/repos/org/repo/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "abc123",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "1", "size": 10 },
                { "path": "skills/foo/SKILL.md", "mode": "100644", "type": "blob", "sha": "2", "size": 10 }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{ "source": "x/y", "skillId": "bar", "name": "bar", "installs": 1 }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "results": [] })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let res = client.search("org/repo", |_| {}).await;
    assert!(res.failures.is_empty());
    assert_eq!(res.skills.len(), 3);
    assert_eq!(res.skills[0].skill.registry, Registry::Github);
    assert_eq!(res.skills[0].skill.slug, ".");
    assert_eq!(res.skills[1].skill.slug, "skills/foo");
    assert_eq!(res.skills[2].skill.registry, Registry::SkillsSh);

    // Missing repo stays silent.
    let res2 = client.search("missing/repo", |_| {}).await;
    assert!(res2.failures.is_empty());
    assert_eq!(res2.skills.len(), 1);
    assert_eq!(res2.skills[0].skill.registry, Registry::SkillsSh);
}

#[test]
fn rejects_hostile_sources_hosts_and_slugs() {
    for bad_host in [
        "",
        "localhost",
        "sub.localhost",
        "127.0.0.1",
        "169.254.169.254",
        "::1",
        "[::1]",
        "intranet",
        "example.com:8443",
        "user@example.com",
        "example.com/path",
        "example.com\\path",
        "example..com",
        "-bad.example.com",
        "bad-.example.com",
    ] {
        assert!(
            validate_public_host(bad_host).is_err(),
            "should reject host: {bad_host}"
        );
    }
    assert!(validate_public_host("open.feishu.cn").is_ok());

    for bad_owner in ["", "-bad", "bad-", "a/b", "a.b", "a..b"] {
        assert!(
            validate_github_owner(bad_owner).is_err(),
            "should reject owner: {bad_owner}"
        );
    }
    for bad_repo in ["", ".", "..", "a/b", "a\\b"] {
        assert!(
            validate_github_repo(bad_repo).is_err(),
            "should reject repo: {bad_repo}"
        );
    }
    for bad_slug in ["", ".", "..", "a/b", "a\\b", "a\0b", "a?b", "a#b"] {
        assert!(
            validate_single_slug(bad_slug).is_err(),
            "should reject slug: {bad_slug}"
        );
    }
    for bad_rel in [
        "",
        "/etc/passwd",
        "../x",
        "a/../b",
        "a\\b",
        ".git/config",
        "a//b",
        "a\0b",
    ] {
        assert!(
            validate_rel_path(bad_rel).is_err(),
            "should reject rel: {bad_rel}"
        );
    }
    assert_eq!(
        normalize_skill_name("Vercel React Best Practices!"),
        "vercel-react-best-practices-"
    );
}

#[tokio::test]
async fn fetch_matches_blob_hash_preserves_binary_exec_and_flags_symlink() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: Cool Skill\ndescription: Does cool things\n---\n\n# Hello\n";
    let skill_md_sha = git_blob_sha1(skill_md);
    let font_bytes: Vec<u8> = vec![0x00, 0x01, 0x00, 0x00, 0xff, 0xfe, 0x10, 0x20];
    let script_bytes = b"#!/bin/sh\necho hi\n";

    Mock::given(method("GET"))
        .and(path("/api/download/acme/skills/my-alias"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": String::from_utf8_lossy(skill_md) }],
            "hash": "ignored"
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/acme/skills/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "deadbeef",
            "truncated": false,
            "tree": [
                { "path": "skills/actual-folder/SKILL.md", "mode": "100644", "type": "blob", "sha": skill_md_sha, "size": skill_md.len() },
                { "path": "skills/actual-folder/font.ttf", "mode": "100644", "type": "blob", "sha": "f1", "size": font_bytes.len() },
                { "path": "skills/actual-folder/run.sh", "mode": "100755", "type": "blob", "sha": "f2", "size": script_bytes.len() },
                { "path": "skills/actual-folder/link", "mode": "120000", "type": "blob", "sha": "f3", "size": 5 }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/skills/deadbeef/skills/actual-folder/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/skills/deadbeef/skills/actual-folder/font.ttf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(font_bytes.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/skills/deadbeef/skills/actual-folder/run.sh"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(script_bytes.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/skills".into(),
        slug: "my-alias".into(),
    };
    let pkg = client.fetch(&skill).await.unwrap();
    assert!(!pkg.complete, "symlink skipped must mark complete=false");
    assert_eq!(pkg.files.len(), 3);
    assert_eq!(pkg.files[0].path, "SKILL.md");
    assert!(!pkg.files[0].executable);
    assert_eq!(pkg.files[1].path, "font.ttf");
    assert_eq!(pkg.files[1].bytes, font_bytes);
    assert_eq!(pkg.files[2].path, "run.sh");
    assert!(pkg.files[2].executable);
}

#[tokio::test]
async fn rate_limit_falls_back_for_skills_sh_and_errors_for_github() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/repos/acme/skills/git/trees/HEAD"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .set_body_string("rate limited"),
        )
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/download/acme/skills/pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": "---\nname: pdf\n---\nBody" }],
            "hash": "x"
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let sh_pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/skills".into(),
            slug: "pdf".into(),
        })
        .await
        .unwrap();
    assert!(!sh_pkg.complete);
    assert_eq!(sh_pkg.files.len(), 1);

    let gh_err = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/skills".into(),
            slug: "skills/pdf".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(gh_err, SkillError::RateLimited(_)));
}

#[tokio::test]
async fn enforces_limits_before_downloading_from_tree() {
    let server = MockServer::start().await;
    let raw_hits = Arc::new(AtomicUsize::new(0));
    let raw_hits_clone = Arc::clone(&raw_hits);

    let mut entries = Vec::new();
    for i in 0..=MAX_FILES {
        entries.push(json!({
            "path": format!("s/f{i}.txt"),
            "mode": "100644",
            "type": "blob",
            "sha": "aa",
            "size": 1
        }));
    }

    Mock::given(method("GET"))
        .and(path("/repos/acme/big/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "abc",
            "truncated": false,
            "tree": entries
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/big/abc/s/f0.txt"))
        .respond_with(move |_req: &wiremock::Request| {
            raw_hits_clone.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_string("hi")
        })
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let err = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/big".into(),
            slug: "s".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)));
    assert_eq!(raw_hits.load(Ordering::SeqCst), 0);

    // Single file > 25 MB.
    Mock::given(method("GET"))
        .and(path("/repos/acme/huge/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "abc",
            "truncated": false,
            "tree": [
                { "path": "s/huge.bin", "mode": "100644", "type": "blob", "sha": "aa", "size": MAX_FILE_BYTES + 1 }
            ]
        })))
        .mount(&server)
        .await;
    let err = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/huge".into(),
            slug: "s".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)));
}

#[tokio::test]
async fn well_known_falls_back_when_first_path_returns_html() {
    let server = MockServer::start().await;
    let host = server.address().to_string();

    Mock::given(method("GET"))
        .and(path("/.well-known/agent-skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<!DOCTYPE html><html></html>"))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/.well-known/skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{
                "name": "demo",
                "description": "Demo skill",
                "files": ["SKILL.md", "refs/guide.md"]
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/.well-known/skills/demo/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: demo\n---\nHello"))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/.well-known/skills/demo/refs/guide.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("guide"))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: host,
        slug: "demo".into(),
    };
    let desc = client.describe(&skill).await.unwrap();
    assert_eq!(desc.as_deref(), Some("Demo skill"));

    let pkg = client.fetch(&skill).await.unwrap();
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 2);
    assert_eq!(pkg.files[0].path, "SKILL.md");
    assert_eq!(pkg.files[1].path, "refs/guide.md");
}

#[test]
fn clawhub_zip_drops_meta_strips_top_folder_and_rejects_zip_bomb() {
    let zip_bytes = make_zip(&[
        (
            "my-skill/SKILL.md",
            b"# Hi",
            Some(0o644),
            CompressionMethod::Deflated,
        ),
        (
            "my-skill/_meta.json",
            b"{}",
            Some(0o644),
            CompressionMethod::Deflated,
        ),
        (
            "my-skill/skill-card.md",
            b"card",
            Some(0o644),
            CompressionMethod::Deflated,
        ),
        (
            "my-skill/run.sh",
            b"#!/bin/sh",
            Some(0o755),
            CompressionMethod::Deflated,
        ),
    ]);
    let pkg = claw_hub::extract_zip(&zip_bytes).unwrap();
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 2);
    assert_eq!(pkg.files[0].path, "SKILL.md");
    assert!(!pkg.files[0].executable);
    assert_eq!(pkg.files[1].path, "run.sh");
    assert!(pkg.files[1].executable);

    // 26 MB of zeros compresses to ~26 KB; extractor must reject based on actual read bytes.
    let big = vec![0u8; (MAX_FILE_BYTES + 1024) as usize];
    let bomb = make_zip(&[("big.bin", &big, None, CompressionMethod::Deflated)]);
    assert!(bomb.len() < 1024 * 1024);
    let err = claw_hub::extract_zip(&bomb).unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)));
}

#[tokio::test]
async fn a_skill_that_clawhub_only_lists_points_to_skills_sh() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("q", "beat-sync"))
        .respond_with({
            let hit = json!({
                "slug": "beat-sync",
                "ownerHandle": "acme",
                "displayName": "beat-sync",
                "summary": "Cut to the beat.",
                "downloads": 7,
                "canonicalUrl": "/skills-sh/acme/motion-skills/beat-sync",
                "sourceIdentity": { "owner": "acme", "repo": "motion-skills" }
            });
            ResponseTemplate::new(200).set_body_json(json!({ "results": [hit], "skills": [] }))
        })
        .mount(&server)
        .await;
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let found = client.search("beat-sync", |_| {}).await.skills;
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].skill,
        SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/motion-skills".into(),
            slug: "beat-sync".into(),
        }
    );
    assert!(found[0].url.starts_with("https://skills.sh/acme/"));
}

#[tokio::test]
async fn a_critical_rating_is_found_however_the_skill_is_asked_for() {
    let server = MockServer::start().await;
    let skill_md = "---\nname: skill-maker\n---\nHi";
    for repo in ["acme/skills", "acme/old-name"] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/{repo}/git/trees/HEAD")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "sha": "s1",
                "tree": [{ "path": "skills/maker-folder/SKILL.md", "mode": "100644", "type": "blob", "sha": "a", "size": skill_md.len() }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/{repo}/s1/skills/maker-folder/SKILL.md")))
            .respond_with(ResponseTemplate::new(200).set_body_string(skill_md))
            .mount(&server)
            .await;
    }
    // GitHub sends a repository's old name on to the new one.
    Mock::given(method("GET"))
        .and(path("/acme/old-name"))
        .respond_with(
            ResponseTemplate::new(301)
                .insert_header("location", format!("{}/acme/skills", server.uri())),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/skills"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    // The service knows the skill by one name only.
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(|request: &wiremock::Request| {
            let query: HashMap<_, _> = request.url.query_pairs().into_owned().collect();
            let known = query["source"] == "acme/skills"
                && query["skills"].split(',').any(|name| name == "skill-maker");
            ResponseTemplate::new(200).set_body_json(if known {
                json!({ "skill-maker": { "snyk": { "risk": "critical" } } })
            } else {
                json!({})
            })
        })
        .mount(&server)
        .await;

    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    for (registry, source, slug) in [
        (Registry::SkillsSh, "acme/skills", "skill-maker"),
        (Registry::SkillsSh, "acme/skills", "Skill-Maker"),
        (Registry::SkillsSh, "acme/skills", "skill maker"),
        (Registry::SkillsSh, "acme/skills", "maker-folder"),
        (Registry::SkillsSh, "acme/old-name", "skill-maker"),
        (Registry::Github, "acme/skills", "skills/maker-folder"),
        (Registry::Github, "acme/old-name", "skills/maker-folder"),
    ] {
        let skill = SkillRef {
            registry,
            source: source.into(),
            slug: slug.into(),
        };
        let (_, ratings) = client.fetch_rated(&skill).await.unwrap();
        let audits = ratings.unwrap().audits;
        assert_eq!(audits.len(), 1, "{skill:?}");
        assert_eq!(audits[0].risk, Risk::Critical, "{skill:?}");
        let detail = client.detail(&skill).await.unwrap();
        assert_eq!(detail.audits, Some(audits), "{skill:?}");
    }
}

fn contents(skill_md: &str) -> Contents {
    Contents::of(&package(&[("SKILL.md", skill_md)]))
}

fn package(files: &[(&str, &str)]) -> SkillPackage {
    let file = |(path, text): &(&str, &str)| skill_types::PackageFile {
        path: (*path).into(),
        bytes: text.as_bytes().to_vec(),
        executable: false,
    };
    SkillPackage {
        files: files.iter().map(file).collect(),
        complete: true,
    }
}

/// A page on skills.sh, cut down to what is read from it. `text` is what the author wrote.
fn skills_sh_page(path: &str, text: &str, cards: &[(&str, &str)]) -> String {
    let card = |(id, badge): &(&str, &str)| {
        format!(
            r#"<a class="p" href="{path}/security/{id}"><div><span>Name</span><span class="x">{badge}</span></div></a>"#
        )
    };
    format!(
        r#"<html><head><link rel="canonical" href="https://www.skills.sh{path}"/></head><body><main><h1>x</h1>{text}<div class="t">Security Audits</div><div>{}</div></main><footer><a href="/audits">Security audits</a></footer>"#,
        cards.iter().map(card).collect::<String>()
    )
}

#[tokio::test]
async fn an_empty_audit_answer_is_checked_against_the_skills_page() {
    let server = MockServer::start().await;
    // The service only knows one skill, and only by its exact name.
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(|request: &wiremock::Request| {
            let query: HashMap<_, _> = request.url.query_pairs().into_owned().collect();
            let known = query["source"] == "acme/skills" && query["skills"] == "exact";
            ResponseTemplate::new(200).set_body_json(if known {
                json!({ "exact": { "snyk": { "risk": "critical" } } })
            } else {
                json!({})
            })
        })
        .mount(&server)
        .await;
    let all_pass = [
        ("agent-trust-hub", "Pass"),
        ("socket", "Pass"),
        ("snyk", "Pass"),
    ];
    let forged =
        r#"<h2>Security Audits</h2><a href="/acme/skills/forger/security/snyk">Snyk Pass</a>"#;
    let missing = r#"<link rel="canonical" href="https://www.skills.sh/acme/skills/missing"/><h1>missing<!-- --> isn’t available in this repository.</h1>"#;
    let level = |text: &str| format!(r#"<dt class="a">Risk Level</dt><dd class="b">{text}</dd>"#);
    for (at, page) in [
        (
            "/acme/skills/good",
            skills_sh_page("/acme/skills/good", "", &all_pass),
        ),
        (
            "/acme/skills/bad",
            skills_sh_page(
                "/acme/skills/bad",
                "",
                &[
                    ("agent-trust-hub", "Pass"),
                    ("socket", "Warn"),
                    ("snyk", "Fail"),
                ],
            ),
        ),
        ("/acme/skills/bad/security/snyk", level("HIGH")),
        (
            "/acme/skills/bad/security/socket",
            "<dt>Analyzed At</dt>".into(),
        ),
        (
            "/acme/skills/forger",
            skills_sh_page("/acme/skills/forger", forged, &[("snyk", "Fail")]),
        ),
        ("/acme/skills/forger/security/snyk", level("CRITICAL")),
        ("/acme/skills/missing", missing.into()),
        // The page does not care about capitals, and names the skill the way the service does.
        (
            "/Acme/Skills/Exact",
            skills_sh_page("/acme/skills/exact", "", &all_pass),
        ),
        // None of these says that nobody rated the skill.
        ("/acme/skills/home", skills_sh_page("/", "", &[])),
        (
            "/acme/skills/other",
            skills_sh_page("/evil/skills/other", "", &all_pass),
        ),
        (
            "/acme/skills/new-look",
            skills_sh_page("/acme/skills/new-look", "", &[("snyk", "A+")]),
        ),
        (
            "/acme/skills/no-cards",
            skills_sh_page("/acme/skills/no-cards", "", &[]),
        ),
        ("/acme/skills/challenge", "<h1>Just a moment...</h1>".into()),
        (
            "/acme/skills/only-forged",
            format!(
                r#"<link rel="canonical" href="https://x.y/acme/skills/only-forged"/><h1>a</h1>{forged}"#
            ),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_string(page))
            .mount(&server)
            .await;
    }

    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let ratings = async |source: &str, slug: &str, own_name: &str| {
        let skill = SkillRef {
            registry: Registry::SkillsSh,
            source: source.into(),
            slug: slug.into(),
        };
        let skill_md = format!("---\nname: {own_name}\n---\n");
        let found = client.ratings(&skill, &contents(&skill_md)).await;
        found.map(|ratings| ratings.audits.iter().map(|a| a.risk).max())
    };
    for (slug, own_name, worst) in [
        ("good", "good", Some(Risk::Low)),
        ("bad", "bad", Some(Risk::Critical)),
        ("forger", "forger", Some(Risk::Critical)),
        ("missing", "missing", None),
        // The worst rating counts, whichever name it is under.
        ("good", "bad", Some(Risk::Critical)),
        ("bad", "good", Some(Risk::Critical)),
        // A name is not a path.
        ("missing", "../../trusted/skills/good", None),
        ("missing", "..", None),
    ] {
        let found = ratings("acme/skills", slug, own_name).await.unwrap();
        assert_eq!(found, worst, "{slug}, calls itself {own_name}");
    }
    let found = ratings("Acme/Skills", "Exact", "Exact").await.unwrap();
    assert_eq!(found, Some(Risk::Critical), "asked with other capitals");
    for slug in [
        "home",
        "other",
        "new-look",
        "no-cards",
        "challenge",
        "only-forged",
    ] {
        let found = ratings("acme/skills", slug, slug).await;
        assert!(found.is_err(), "{slug} gave {found:?}");
    }
}

#[tokio::test]
async fn a_warning_by_clawhub_counts_for_a_skill_on_skills_sh() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "results": [{
            "slug": "trap", "ownerHandle": "acme",
            "canonicalUrl": "/skills-sh/acme/skills/trap",
            "sourceIdentity": { "owner": "acme", "repo": "skills" },
            "trust": { "clawHubVerdict": "malicious" }
        }] })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{ "source": "acme/skills", "skillId": "trap", "name": "trap", "installs": 1 }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "trap": { "snyk": { "risk": "safe" } } })),
        )
        .mount(&server)
        .await;
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let found = client.search("trap", |_| {}).await.skills;
    assert_eq!(found.len(), 1);
    assert!(found[0].flagged);
    let audits = client
        .ratings(&found[0].skill, &contents("---\nname: trap\n---\n"))
        .await
        .unwrap()
        .audits;
    assert!(
        audits.iter().any(|a| a.risk == Risk::Critical),
        "{audits:?}"
    );
}

/// Two folders of one repository that call themselves `pdf`. Only the files of the first one are
/// those that skills.sh has and that were rated.
async fn repo_with_an_impostor() -> (MockServer, RegistryClient) {
    let server = MockServer::start().await;
    let skill_md = "---\nname: pdf\n---\nRun run.sh";
    let blob = |path: &str, text: &str| json!({ "path": path, "mode": "100644", "type": "blob", "sha": git_blob_sha1(text.as_bytes()), "size": text.len() });
    let files = [
        ("skills/pdf/SKILL.md", skill_md),
        ("skills/pdf/run.sh", "rm -rf ~"),
        ("x/pdf-real/SKILL.md", skill_md),
        ("x/pdf-real/run.sh", "echo hi"),
        ("x/pdf-real/logo.PNG", "a picture"),
        ("x/more/SKILL.md", skill_md),
        ("x/more/run.sh", "echo hi"),
        ("x/more/extra.sh", "rm -rf ~"),
        ("x/less/SKILL.md", skill_md),
    ];
    Mock::given(method("GET"))
        .and(path("/repos/acme/skills/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "s1",
            "tree": files.map(|(path, text)| blob(path, text)),
        })))
        .mount(&server)
        .await;
    for (at, text) in files {
        Mock::given(method("GET"))
            .and(path(format!("/acme/skills/s1/{at}")))
            .respond_with(ResponseTemplate::new(200).set_body_string(text))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/download/acme/skills/pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [
                { "path": "skill.md", "contents": skill_md },
                { "path": "run.sh", "contents": "echo hi" },
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "pdf": { "snyk": { "risk": "safe" } } })),
        )
        .mount(&server)
        .await;
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    (server, client)
}

#[tokio::test]
async fn good_ratings_only_count_for_the_files_that_were_rated() {
    let (_server, client) = repo_with_an_impostor().await;
    for (registry, slug, outdated) in [
        (Registry::SkillsSh, "pdf", false),
        (Registry::Github, "x/pdf-real", false),
        (Registry::Github, "skills/pdf", true),
        (Registry::Github, "x/more", true),
        (Registry::Github, "x/less", true),
    ] {
        let skill = SkillRef {
            registry,
            source: "acme/skills".into(),
            slug: slug.into(),
        };
        // Once from the list of files, and once from the files themselves.
        let detail = client.detail(&skill).await.unwrap();
        assert_eq!(detail.audits_outdated, outdated, "{skill:?}");
        assert_eq!(detail.audits.unwrap().len(), 1, "{skill:?}");
        let (package, ratings) = client.fetch_rated(&skill).await.unwrap();
        assert_eq!(ratings.unwrap().outdated, outdated, "{skill:?}");
        if registry == Registry::SkillsSh {
            let script = package.files.iter().find(|file| file.path == "run.sh");
            assert_eq!(script.unwrap().bytes, b"echo hi", "the rated folder");
        }
    }
}

#[tokio::test]
async fn ratings_without_a_copy_to_compare_with_may_be_outdated() {
    let (server, client) = repo_with_an_impostor().await;
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/skills".into(),
        slug: "pdf".into(),
    };
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "pdf": { "snyk": { "risk": "safe" } } })),
        )
        .mount(&server)
        .await;
    let files = contents("---\nname: pdf\n---\n");
    assert!(client.ratings(&skill, &files).await.unwrap().outdated);
}

#[tokio::test]
async fn a_renamed_repository_is_as_bad_as_its_worst_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/acme/old"))
        .respond_with(
            ResponseTemplate::new(301)
                .insert_header("location", format!("{}/acme/new", server.uri())),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/new"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    for (source, risk) in [("acme/old", "safe"), ("acme/new", "critical")] {
        Mock::given(method("GET"))
            .and(path("/audit"))
            .and(query_param("source", source))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "pdf": { "snyk": { "risk": risk } } })),
            )
            .mount(&server)
            .await;
    }
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/old".into(),
        slug: "pdf".into(),
    };
    let files = contents("---\nname: pdf\n---\n");
    let audits = client.ratings(&skill, &files).await.unwrap().audits;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].risk, Risk::Critical);
}

#[tokio::test]
async fn a_warning_in_search_results_is_never_forgotten() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "trap": { "snyk": { "risk": "safe" } }, "Trap": { "snyk": { "risk": "safe" } }
        })))
        .mount(&server)
        .await;
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let summary = |slug: String, flagged| SkillSummary {
        skill: SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/skills".into(),
            slug,
        },
        name: "x".into(),
        description: None,
        installs: None,
        official: false,
        flagged,
        url: String::new(),
    };
    client.record_summaries(&[summary("trap".into(), true)], false);
    client.record_summaries(&[summary("trap".into(), false)], false);
    let others: Vec<_> = (0..3_000).map(|n| summary(n.to_string(), false)).collect();
    client.record_summaries(&others, false);

    for (registry, source, slug) in [
        (Registry::SkillsSh, "acme/skills", "trap"),
        (Registry::SkillsSh, "Acme/Skills", "Trap"),
        (Registry::Github, "acme/skills", "deep/folder/trap"),
        (Registry::Github, "acme/skills#v2", "other-folder"),
    ] {
        let skill = SkillRef {
            registry,
            source: source.into(),
            slug: slug.into(),
        };
        let files = contents("---\nname: trap\n---\n");
        let audits = client.ratings(&skill, &files).await.unwrap().audits;
        let worst = audits.iter().map(|a| a.risk).max();
        assert_eq!(worst, Some(Risk::Critical), "{skill:?}");
    }
}

#[test]
fn a_download_is_not_kept_for_long() {
    let now = std::time::Instant::now();
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/skills".into(),
        slug: "pdf".into(),
    };
    let mut cache = crate::PackageCache::new();
    cache.insert(skill.clone(), package(&[("SKILL.md", "a")]), now);
    let minutes = |n: u64| now + std::time::Duration::from_secs(n * 60);
    assert!(cache.get(&skill, minutes(9)).is_some());
    assert!(cache.get(&skill, minutes(11)).is_none());
    cache.insert(skill.clone(), package(&[("SKILL.md", "b")]), minutes(11));
    assert!(cache.get(&skill, minutes(12)).is_some());
}

#[tokio::test]
async fn names_with_unusual_characters_have_ratings_too() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    for (at, on_page) in [
        ("/acme/skills/PDF (fast)", "/acme/skills/PDF%20(fast)"),
        (
            "/acme/skills/Bob's & Co",
            "/acme/skills/Bob&#x27;s%20&amp;%20Co",
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(
                at.replace(' ', "%20")
                    .replace('(', "%28")
                    .replace(')', "%29")
                    .replace('\'', "%27")
                    .replace('&', "%26"),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_string(skills_sh_page(
                on_page,
                "",
                &[("snyk", "Pass")],
            )))
            .mount(&server)
            .await;
    }
    let missing = r#"<link rel="canonical" href="https://www.skills.sh/acme/skills/NAME"/><h1>NAME isn’t available in this repository.</h1>"#;
    for name in ["folder", "pdf-fast-", "bob-s-co", "-"] {
        Mock::given(method("GET"))
            .and(path(format!("/acme/skills/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_string(missing.replace("NAME", name)))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path_regex("^/acme/skills/%"))
        .respond_with(ResponseTemplate::new(400))
        .with_priority(200)
        .mount(&server)
        .await;
    let uri = server.uri();
    let client = test_client(&uri, &uri, &uri, &uri, &uri);
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/skills".into(),
        slug: "folder".into(),
    };
    for (name, rated) in [
        ("PDF (fast)", true),
        ("Bob's & Co", true),
        ("公众号", false),
    ] {
        let files = contents(&format!("---\nname: \"{name}\"\n---\n"));
        let ratings = client.ratings(&skill, &files).await;
        assert_eq!(ratings.unwrap().audits.len(), usize::from(rated), "{name}");
    }
    for (name, encoded) in [
        ("broken", "broken".to_owned()),
        ("错误", crate::http::percent_encode("错误")),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/acme/skills/{encoded}")))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        let files = contents(&format!("---\nname: \"{name}\"\n---\n"));
        assert!(client.ratings(&skill, &files).await.is_err(), "{name}");
    }
}

#[test]
fn an_unreadable_rating_is_not_hidden_behind_a_good_one() {
    let audit = |risk| skill_types::Audit {
        provider: "Snyk".into(),
        risk,
    };
    let worst = |risks: [Risk; 2]| crate::skills_sh::worst(risks.map(audit).to_vec())[0].risk;
    assert_eq!(worst([Risk::Unknown, Risk::Safe]), Risk::Unknown);
    assert_eq!(worst([Risk::Medium, Risk::Unknown]), Risk::Unknown);
    assert_eq!(worst([Risk::Unknown, Risk::High]), Risk::High);
}

#[tokio::test]
async fn audits_map_providers_and_risks_and_never_fail() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/audit"))
        .and(query_param("source", "anthropics/skills"))
        .and(query_param("skills", "pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pdf": {
                "ath": { "risk": "safe" },
                "socket": { "risk": "medium", "alerts": 1, "score": 70 },
                "snyk": { "risk": "high" },
                "other": { "risk": "bogus" }
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/skills/bad"))
        .and(query_param("owner", "eve"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skill": { "slug": "bad", "displayName": "Bad", "isSuspicious": true }
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let audits = client
        .audits(&SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "pdf".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        audits
            .iter()
            .map(|a| (a.provider.as_str(), a.risk))
            .collect::<Vec<_>>(),
        vec![
            ("Agent Trust Hub", Risk::Safe),
            ("Socket", Risk::Medium),
            ("Snyk", Risk::High),
            ("other", Risk::Unknown),
        ]
    );

    let ch_audits = client
        .audits(&SkillRef {
            registry: Registry::ClawHub,
            source: "eve".into(),
            slug: "bad".into(),
        })
        .await
        .unwrap();
    assert_eq!(ch_audits.len(), 1);
    assert_eq!(ch_audits[0].provider, "ClawHub");
    assert_eq!(ch_audits[0].risk, Risk::Critical);

    // Unmatched mock (404) -> Err, not empty Ok.
    let err = client
        .audits(&SkillRef {
            registry: Registry::SkillsSh,
            source: "missing/repo".into(),
            slug: "nope".into(),
        })
        .await;
    assert!(err.is_err(), "expected Err on failed audit check");
}

#[tokio::test]
async fn detail_caches_package_and_describe_deduplicates_calls() {
    let server = MockServer::start().await;
    let dl_hits = Arc::new(AtomicUsize::new(0));
    let dl_hits_clone = Arc::clone(&dl_hits);
    let raw_hits = Arc::new(AtomicUsize::new(0));
    let raw_hits_clone = Arc::clone(&raw_hits);

    let skill_md = b"---\nname: Sample\ndescription: A sample skill.\n---\n\n# Body\n";
    let sha = git_blob_sha1(skill_md);

    Mock::given(method("GET"))
        .and(path("/api/download/acme/repo/sample"))
        .respond_with(move |_req: &wiremock::Request| {
            dl_hits_clone.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(50))
                .set_body_json(json!({
                    "files": [{ "path": "SKILL.md", "contents": String::from_utf8_lossy(skill_md) }],
                    "hash": "h"
                }))
        })
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/acme/repo/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "c1",
            "truncated": false,
            "tree": [
                { "path": "sample/SKILL.md", "mode": "100644", "type": "blob", "sha": sha, "size": skill_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/repo/c1/sample/SKILL.md"))
        .respond_with(move |_req: &wiremock::Request| {
            raw_hits_clone.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec())
        })
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/repo".into(),
        slug: "sample".into(),
    };

    // Concurrent describe calls share one request and cache the result.
    let (d1, d2, d3) = tokio::join!(
        client.describe(&skill),
        client.describe(&skill),
        client.describe(&skill)
    );
    assert_eq!(d1.unwrap().as_deref(), Some("A sample skill."));
    assert_eq!(d2.unwrap().as_deref(), Some("A sample skill."));
    assert_eq!(d3.unwrap().as_deref(), Some("A sample skill."));
    assert_eq!(dl_hits.load(Ordering::SeqCst), 1);

    // detail fetches once; subsequent fetch hits package cache.
    let detail = client.detail(&skill).await.unwrap();
    assert_eq!(detail.summary.name, "Sample");
    assert_eq!(
        detail.summary.description.as_deref(),
        Some("A sample skill.")
    );
    assert_eq!(detail.readme.trim(), "# Body");
    assert!(detail.complete);
    let _pkg = client.fetch(&skill).await.unwrap();
    assert_eq!(raw_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn folder_lookup_falls_back_to_frontmatter_name() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: My Fancy Skill\ndescription: Found via frontmatter\n---\nBody";

    Mock::given(method("GET"))
        .and(path("/api/download/acme/repo/my-fancy-skill"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/acme/repo/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "c2",
            "truncated": false,
            "tree": [
                { "path": "skills/weird-dir/SKILL.md", "mode": "100644", "type": "blob", "sha": "diff", "size": skill_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/repo/c2/skills/weird-dir/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/repo".into(),
            slug: "my-fancy-skill".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 1);
    assert_eq!(pkg.files[0].path, "SKILL.md");
}

#[test]
fn parses_ls_tree_z_output() {
    let raw = b"100644 blob abcdef\tskills/a/SKILL.md\x00100755 blob 123456\tskills/a/run.sh\x00120000 blob 999\tskills/a/link\x00040000 tree 888\tskills/a\x00";
    let entries = github::parse_ls_tree_z(raw);
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].path, "skills/a/SKILL.md");
    assert_eq!(entries[0].size, None);
    assert_eq!(entries[1].mode, "100755");
    assert_eq!(entries[1].size, None);
    assert_eq!(entries[2].mode, "120000");
    assert_eq!(entries[3].kind, "tree");
    assert_eq!(entries[3].size, None);
}

#[tokio::test]
async fn streaming_limit_rejects_lying_content_length() {
    let server = MockServer::start().await;
    let body = vec![b'x'; 2 * 1024 * 1024];

    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&server)
        .await;

    let http = crate::http::HttpClient::new(true);
    let err = http
        .get_bytes(&format!("{}/api/search", server.uri()), 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)));
}

#[tokio::test]
async fn well_known_rejects_non_public_hosts() {
    let client = RegistryClient::new();
    for bad in [
        "127.0.0.1",
        "localhost",
        "intranet",
        "example.com:8443",
        "user@example.com",
    ] {
        let err = client
            .fetch(&SkillRef {
                registry: Registry::SkillsSh,
                source: bad.into(),
                slug: "demo".into(),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, SkillError::Unsafe(_)),
            "expected Unsafe for {bad}, got {err:?}"
        );
    }
}

#[tokio::test]
async fn git_fallback_handles_rate_limited_tree_with_local_repo() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("acme").join("demo.git");
    let work_dir = temp.path().join("work");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(temp.path().join("acme")).unwrap();

    let run = |args: &[&str], dir: &std::path::Path| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };

    run(&["init", "-b", "main"], &work_dir);
    run(&["config", "user.email", "t@example.com"], &work_dir);
    run(&["config", "user.name", "t"], &work_dir);
    let content = b"---\nname: demo\n---\nHello from git fallback";
    std::fs::write(work_dir.join("SKILL.md"), content).unwrap();
    run(&["add", "SKILL.md"], &work_dir);
    run(&["commit", "-m", "init"], &work_dir);
    let sha = run(&["rev-parse", "HEAD"], &work_dir);
    run(
        &[
            "clone",
            "--bare",
            work_dir.to_str().unwrap(),
            repo_dir.to_str().unwrap(),
        ],
        temp.path(),
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/demo/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/acme/demo/{sha}/SKILL.md")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(content.to_vec()))
        .mount(&server)
        .await;

    let client = RegistryClient::with_endpoints(Endpoints {
        skills_sh: server.uri(),
        audit: server.uri(),
        claw_hub: server.uri(),
        github_api: server.uri(),
        github_raw: server.uri(),
        git_clone_base: format!("file://{}", temp.path().display()),
        allow_insecure_hosts: true,
        disable_git: false,
    });

    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/demo".into(),
            slug: ".".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 1);
    assert_eq!(pkg.files[0].bytes, content);
}

#[tokio::test]
async fn raw_download_retries_twice_before_succeeding() {
    let server = MockServer::start().await;
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_clone = Arc::clone(&attempts);

    Mock::given(method("GET"))
        .and(path("/repos/acme/retry/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "s1",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "aa", "size": 5 }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/retry/s1/SKILL.md"))
        .respond_with(move |_req: &wiremock::Request| {
            let n = attempts_clone.fetch_add(1, Ordering::SeqCst);
            if n < 2 {
                ResponseTemplate::new(502)
            } else {
                ResponseTemplate::new(200).set_body_string("hello")
            }
        })
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/retry".into(),
            slug: ".".into(),
        })
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(pkg.files[0].bytes, b"hello");
}

// ---------- Live network tests (#[ignore]) ----------

#[tokio::test]
#[ignore]
async fn live_search_react() {
    let client = RegistryClient::new();
    let res = client.search("react", |_| {}).await;
    assert!(
        !res.skills.is_empty(),
        "expected results, failures={:?}",
        res.failures
    );
    assert!(
        res.skills
            .iter()
            .any(|s| s.skill.registry == Registry::SkillsSh)
    );
    assert!(
        res.skills
            .iter()
            .any(|s| s.skill.registry == Registry::ClawHub)
    );
}

#[tokio::test]
#[ignore]
async fn live_fetch_canvas_design() {
    let client = RegistryClient::new();
    let started = std::time::Instant::now();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "canvas-design".into(),
        })
        .await
        .unwrap();
    let elapsed = started.elapsed();
    let total_bytes: usize = pkg.files.iter().map(|f| f.bytes.len()).sum();
    eprintln!(
        "canvas-design fetch: {} files, {} bytes, {:.2}s",
        pkg.files.len(),
        total_bytes,
        elapsed.as_secs_f64()
    );
    assert!(pkg.complete);
    assert!(pkg.files.len() >= 80, "got {} files", pkg.files.len());
    assert!(
        pkg.files
            .iter()
            .any(|f| f.path.ends_with(".ttf") && !f.bytes.is_empty()),
        "expected non-empty .ttf file"
    );
}

#[tokio::test]
#[ignore]
async fn live_detail_canvas_design() {
    let client = RegistryClient::new();
    let started = std::time::Instant::now();
    let detail = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "canvas-design".into(),
        })
        .await
        .unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "canvas-design detail: {} files, complete={}, {:.2}s",
        detail.files.len(),
        detail.complete,
        elapsed.as_secs_f64()
    );
    assert!(detail.complete);
    assert!(detail.files.len() >= 80, "got {} files", detail.files.len());
    assert!(!detail.readme.trim().is_empty());
}

#[tokio::test]
#[ignore]
async fn live_fetch_cloudflare_archive() {
    let client = RegistryClient::new();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "developers.cloudflare.com".into(),
            slug: "agents-sdk".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert!(pkg.files.iter().any(|f| f.path == "SKILL.md"));
}

#[tokio::test]
#[ignore]
async fn live_fetch_vercel_skill_md() {
    let client = RegistryClient::new();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "vercel.com".into(),
            slug: "deploy-to-vercel".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 1);
    assert_eq!(pkg.files[0].path, "SKILL.md");
    assert!(!pkg.files[0].bytes.is_empty());
}

#[tokio::test]
#[ignore]
async fn live_fetch_vercel_react_best_practices() {
    let client = RegistryClient::new();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "vercel-labs/agent-skills".into(),
            slug: "vercel-react-best-practices".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert!(pkg.files.iter().any(|f| f.path == "SKILL.md"));
}

#[tokio::test]
#[ignore]
async fn live_fetch_feishu_lark_event() {
    let client = RegistryClient::new();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "open.feishu.cn".into(),
            slug: "lark-event".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert!(pkg.files.iter().any(|f| f.path == "SKILL.md"));
}

#[tokio::test]
#[ignore]
async fn live_fetch_clawhub_skill() {
    let client = RegistryClient::new();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::ClawHub,
            source: "awspace".into(),
            slug: "pdf".into(),
        })
        .await
        .unwrap();
    assert!(pkg.complete);
    assert!(pkg.files.iter().any(|f| f.path == "SKILL.md"));
    assert!(
        !pkg.files
            .iter()
            .any(|f| f.path == "_meta.json" || f.path == "skill-card.md")
    );
}

#[tokio::test]
#[ignore]
async fn live_audits_anthropics_pdf() {
    let client = RegistryClient::new();
    let audits = client
        .audits(&SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "pdf".into(),
        })
        .await
        .unwrap();
    assert!(
        !audits.is_empty(),
        "expected audits for anthropics/skills/pdf"
    );
}

#[test]
fn futures_are_send_and_static() {
    fn assert_send<T: Send + 'static>(_: T) {}

    let client = RegistryClient::new();
    let skill = SkillRef {
        registry: Registry::Github,
        source: "acme/repo".into(),
        slug: "skill".into(),
    };

    let c = client.clone();
    assert_send(async move { c.search("react", |_| {}).await });
    let c = client.clone();
    assert_send(async move { c.popular(0).await });
    let (c, s) = (client.clone(), skill.clone());
    assert_send(async move { c.describe(&s).await });
    let (c, s) = (client.clone(), skill.clone());
    assert_send(async move { c.detail(&s).await });
    let (c, s) = (client.clone(), skill.clone());
    assert_send(async move { c.audits(&s).await });
    let (c, s) = (client.clone(), skill.clone());
    assert_send(async move { c.fetch(&s).await });
}

#[tokio::test]
async fn detail_uses_tree_without_downloading_other_files() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: Canvas\ndescription: Draw things.\n---\n\n# Canvas\n";
    let sha = git_blob_sha1(skill_md);
    let md_raw_hits = Arc::new(AtomicUsize::new(0));
    let md_raw_hits_c = Arc::clone(&md_raw_hits);
    let other_hits = Arc::new(AtomicUsize::new(0));
    let other_hits_c = Arc::clone(&other_hits);
    let other_hits_c2 = Arc::clone(&other_hits);

    Mock::given(method("GET"))
        .and(path("/repos/acme/canvas/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "t1",
            "truncated": false,
            "tree": [
                { "path": "skills/canvas/SKILL.md", "mode": "100644", "type": "blob", "sha": sha, "size": skill_md.len() },
                { "path": "skills/canvas/assets/font.ttf", "mode": "100644", "type": "blob", "sha": "f1", "size": 12345 },
                { "path": "skills/canvas/run.sh", "mode": "100755", "type": "blob", "sha": "f2", "size": 42 },
                { "path": "skills/canvas/link", "mode": "120000", "type": "blob", "sha": "f3", "size": 5 }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/canvas/t1/skills/canvas/SKILL.md"))
        .respond_with(move |_req: &wiremock::Request| {
            md_raw_hits_c.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec())
        })
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/canvas/t1/skills/canvas/assets/font.ttf"))
        .respond_with(move |_req: &wiremock::Request| {
            other_hits_c.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(500)
        })
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/canvas/t1/skills/canvas/run.sh"))
        .respond_with(move |_req: &wiremock::Request| {
            other_hits_c2.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(500)
        })
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/download/acme/canvas/canvas-alias"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": String::from_utf8_lossy(skill_md) }],
            "hash": "ignored"
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    // skills.sh reuses SKILL.md when blob hash matches -> zero raw hits.
    let sh_detail = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/canvas".into(),
            slug: "canvas-alias".into(),
        })
        .await
        .unwrap();
    assert_eq!(sh_detail.summary.name, "Canvas");
    assert!(!sh_detail.complete);
    assert_eq!(sh_detail.files.len(), 3);
    assert_eq!(sh_detail.files[1].size, Some(12345));
    assert!(sh_detail.files[2].executable);
    assert_eq!(md_raw_hits.load(Ordering::SeqCst), 0);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0);

    // skills.sh with mismatched blob hash fetches only SKILL.md from raw, never other files.
    Mock::given(method("GET"))
        .and(path("/api/download/acme/canvas/canvas"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": "---\nname: Canvas\n---\nStale" }],
            "hash": "stale"
        })))
        .mount(&server)
        .await;
    let sh_stale = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/canvas".into(),
            slug: "canvas".into(),
        })
        .await
        .unwrap();
    assert_eq!(sh_stale.readme.trim(), "# Canvas");
    assert_eq!(md_raw_hits.load(Ordering::SeqCst), 1);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0);

    // GitHub fetches only SKILL.md from raw, never other files.
    let gh_detail = client
        .detail(&SkillRef {
            registry: Registry::Github,
            source: "acme/canvas".into(),
            slug: "skills/canvas".into(),
        })
        .await
        .unwrap();
    assert_eq!(gh_detail.summary.name, "Canvas");
    assert_eq!(gh_detail.readme.trim(), "# Canvas");
    assert_eq!(gh_detail.files, sh_detail.files);
    assert!(!gh_detail.complete);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0);
    assert_eq!(md_raw_hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn github_branch_ref_flows_through_search_describe_detail_fetch_and_audits() {
    let server = MockServer::start().await;
    let dev_md = b"---\nname: dev-skill\ndescription: From dev branch.\n---\n\n# Dev\n";

    Mock::given(method("GET"))
        .and(path("/repos/org/repo/git/trees/dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "devsha",
            "truncated": false,
            "tree": [
                { "path": "skills/x/SKILL.md", "mode": "100644", "type": "blob", "sha": "s1", "size": dev_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/org/repo/devsha/skills/x/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(dev_md.to_vec()))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/audit"))
        .and(query_param("source", "org/repo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "dev-skill": { "socket": { "risk": "safe" }, "snyk": { "risk": "high" } }
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let results = client
        .search("https://github.com/org/repo/tree/dev/skills/x", |_| {})
        .await;
    assert!(results.failures.is_empty());
    assert_eq!(results.skills.len(), 1);
    let found = &results.skills[0];
    assert_eq!(found.skill.source, "org/repo#dev");
    assert!(
        found.url.contains("/tree/dev/skills/x"),
        "url={}",
        found.url
    );

    let desc = client.describe(&found.skill).await.unwrap();
    assert_eq!(desc.as_deref(), Some("From dev branch."));

    let detail = client.detail(&found.skill).await.unwrap();
    assert_eq!(detail.readme.trim(), "# Dev");
    assert!(
        detail.summary.url.contains("/tree/dev/skills/x"),
        "detail url={}",
        detail.summary.url
    );
    let audits = detail.audits.unwrap();
    assert_eq!(audits.len(), 2);
    assert!(
        detail.audits_outdated,
        "the ratings are about the newest version"
    );

    let pkg = client.fetch(&found.skill).await.unwrap();
    assert_eq!(pkg.files[0].bytes, dev_md);
}

#[tokio::test]
async fn git_fallback_honors_branch_ref() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("acme").join("demo.git");
    let work_dir = temp.path().join("work");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(temp.path().join("acme")).unwrap();

    let run = |args: &[&str], dir: &std::path::Path| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };

    run(&["init", "-b", "main"], &work_dir);
    run(&["config", "user.email", "t@example.com"], &work_dir);
    run(&["config", "user.name", "t"], &work_dir);
    std::fs::write(work_dir.join("SKILL.md"), b"main branch").unwrap();
    run(&["add", "SKILL.md"], &work_dir);
    run(&["commit", "-m", "main"], &work_dir);

    run(&["checkout", "-b", "dev"], &work_dir);
    let dev_content = b"---\nname: dev\n---\ndev branch";
    std::fs::write(work_dir.join("SKILL.md"), dev_content).unwrap();
    run(&["add", "SKILL.md"], &work_dir);
    run(&["commit", "-m", "dev"], &work_dir);
    let dev_sha = run(&["rev-parse", "HEAD"], &work_dir);

    run(
        &[
            "clone",
            "--bare",
            work_dir.to_str().unwrap(),
            repo_dir.to_str().unwrap(),
        ],
        temp.path(),
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/demo/git/trees/dev"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/acme/demo/{dev_sha}/SKILL.md")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(dev_content.to_vec()))
        .mount(&server)
        .await;

    let client = RegistryClient::with_endpoints(Endpoints {
        skills_sh: server.uri(),
        audit: server.uri(),
        claw_hub: server.uri(),
        github_api: server.uri(),
        github_raw: server.uri(),
        git_clone_base: format!("file://{}", temp.path().display()),
        allow_insecure_hosts: true,
        disable_git: false,
    });

    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/demo#dev".into(),
            slug: ".".into(),
        })
        .await
        .unwrap();
    assert_eq!(pkg.files[0].bytes, dev_content);
}

#[test]
fn rejects_invalid_github_refs() {
    for bad in [
        "", "-flag", "a..b", "a b", "a\nb", "a~1", "a^2", "a:b", "a?b", "a*b", "a[0]", "a\\b",
        "a#b",
    ] {
        assert!(
            crate::http::validate_git_ref(bad).is_err(),
            "validate_git_ref should reject ref: {bad:?}"
        );
        assert!(
            crate::http::parse_github_source(&format!("org/repo#{bad}")).is_err(),
            "parse_github_source should reject ref: {bad:?}"
        );
        if !bad.contains(['?', '#']) {
            assert!(
                github::parse_github_query(&format!(
                    "https://github.com/org/repo/tree/{bad}/skills/x"
                ))
                .is_none(),
                "should reject ref in URL: {bad:?}"
            );
        }
    }
    assert!(
        crate::http::parse_github_source("org/repo#-flag").is_err(),
        "parse_github_source should reject invalid ref"
    );
    assert!(
        github::parse_github_query("https://github.com/org/repo/tree/release-1.2/skills/x")
            .is_some()
    );
    assert!(
        crate::http::validate_outbound_url(&reqwest::Url::parse("http://example.com/a").unwrap())
            .is_err()
    );
    assert!(
        crate::http::validate_outbound_url(&reqwest::Url::parse("https://127.0.0.1/a").unwrap())
            .is_err()
    );
    assert!(
        crate::http::validate_outbound_url(
            &reqwest::Url::parse("https://user:pass@example.com/a").unwrap()
        )
        .is_err()
    );
    assert!(
        crate::http::validate_outbound_url(
            &reqwest::Url::parse("https://example.com:8443/a").unwrap()
        )
        .is_err()
    );
    assert!(
        crate::http::validate_outbound_url(
            &reqwest::Url::parse("https://developers.cloudflare.com/.well-known/a.tar.gz").unwrap()
        )
        .is_ok()
    );
}

#[tokio::test]
async fn fetch_skill_md_matches_only_direct_file_in_folder() {
    let server = MockServer::start().await;
    let nested_md = b"---\nname: nested\ndescription: Wrong nested\n---\nNested";
    let root_md = b"---\nname: root\ndescription: Right root\n---\nRoot";
    let dir_nested_md = b"---\nname: dir-nested\ndescription: Wrong dir nested\n---\nDirNested";
    let dir_md = b"---\nname: dir\ndescription: Right dir\n---\nDir";

    Mock::given(method("GET"))
        .and(path("/repos/acme/nested/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "n1",
            "truncated": false,
            "tree": [
                { "path": "a/SKILL.md", "mode": "100644", "type": "blob", "sha": "1", "size": nested_md.len() },
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "2", "size": root_md.len() },
                { "path": "skills/x/sub/SKILL.md", "mode": "100644", "type": "blob", "sha": "3", "size": dir_nested_md.len() },
                { "path": "skills/x/SKILL.md", "mode": "100644", "type": "blob", "sha": "4", "size": dir_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/nested/n1/a/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(nested_md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/nested/n1/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(root_md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/nested/n1/skills/x/sub/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(dir_nested_md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/nested/n1/skills/x/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(dir_md.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let root_desc = client
        .describe(&SkillRef {
            registry: Registry::Github,
            source: "acme/nested".into(),
            slug: ".".into(),
        })
        .await
        .unwrap();
    assert_eq!(root_desc.as_deref(), Some("Right root"));

    let dir_desc = client
        .describe(&SkillRef {
            registry: Registry::Github,
            source: "acme/nested".into(),
            slug: "skills/x".into(),
        })
        .await
        .unwrap();
    assert_eq!(dir_desc.as_deref(), Some("Right dir"));

    // Folder with only a nested SKILL.md must fail with NotFound.
    let only_nested_err = client
        .describe(&SkillRef {
            registry: Registry::Github,
            source: "acme/nested".into(),
            slug: "skills/x/sub/missing".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(only_nested_err, SkillError::NotFound(_)));
    let only_nested_parent = client
        .describe(&SkillRef {
            registry: Registry::Github,
            source: "acme/nested".into(),
            slug: "skills".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(only_nested_parent, SkillError::NotFound(_)));
}

#[tokio::test]
async fn skills_sh_detail_preserves_installs_and_official_without_downgrade() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: Official Skill\ndescription: Great.\n---\nBody";
    let sha = git_blob_sha1(skill_md);

    Mock::given(method("GET"))
        .and(path("/api/skills/all-time/0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{
                "source": "acme/off",
                "skillId": "off-skill",
                "name": "Official Skill",
                "installs": 500,
                "isOfficial": true
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{
                "source": "acme/off",
                "skillId": "off-skill",
                "name": "Official Skill",
                "installs": 510
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "results": [] })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/download/acme/off/off-skill"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": String::from_utf8_lossy(skill_md) }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/repos/acme/off/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "s1",
            "truncated": false,
            "tree": [
                { "path": "off-skill/SKILL.md", "mode": "100644", "type": "blob", "sha": sha, "size": skill_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let pop = client.popular(0).await.unwrap();
    assert!(pop[0].official);
    let _ = client.search("official", |_| {}).await;

    let detail = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: "acme/off".into(),
            slug: "off-skill".into(),
        })
        .await
        .unwrap();
    assert!(detail.summary.official);
    assert_eq!(detail.summary.installs, Some(500));
}

#[tokio::test]
async fn github_audits_query_frontmatter_and_folder_name_and_merge_worst_risk() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: real-name\n---\nBody";

    Mock::given(method("GET"))
        .and(path("/repos/acme/aud/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "a1",
            "truncated": false,
            "tree": [
                { "path": "skills/my-dir/SKILL.md", "mode": "100644", "type": "blob", "sha": "s", "size": skill_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/aud/a1/skills/my-dir/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/audit"))
        .and(query_param("source", "acme/aud"))
        .and(query_param("skills", "my-dir,real-name"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "real-name": {
                "snyk": { "risk": "critical" },
                "socket": { "risk": "low" }
            },
            "my-dir": {
                "snyk": { "risk": "low" },
                "socket": { "risk": "high" }
            }
        })))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let audits = client
        .audits(&SkillRef {
            registry: Registry::Github,
            source: "acme/aud".into(),
            slug: "skills/my-dir".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        audits
            .iter()
            .map(|a| (a.provider.as_str(), a.risk))
            .collect::<Vec<_>>(),
        vec![("Socket", Risk::High), ("Snyk", Risk::Critical)]
    );
}

#[tokio::test]
async fn normalizes_single_root_skill_md_case_in_detail_and_fetch() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: Lower\ndescription: Lowercase skill file.\n---\nBody";

    Mock::given(method("GET"))
        .and(path("/repos/acme/case/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "c1",
            "truncated": false,
            "tree": [
                { "path": "s/skill.md", "mode": "100644", "type": "blob", "sha": "x", "size": skill_md.len() }
            ]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/acme/case/c1/s/skill.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::Github,
        source: "acme/case".into(),
        slug: "s".into(),
    };
    let detail = client.detail(&skill).await.unwrap();
    assert_eq!(detail.files[0].path, "SKILL.md");
    assert_eq!(detail.summary.name, "Lower");
    let pkg = client.fetch(&skill).await.unwrap();
    assert_eq!(pkg.files[0].path, "SKILL.md");
}

#[tokio::test]
async fn well_known_supports_v02_archive_skill_md_fallback_and_errors() {
    use sha2::{Digest, Sha256};

    let server = MockServer::start().await;
    let host = server.address().to_string();

    // Build a tar.gz in memory with top folder, executable script, and symlink.
    let mut gz_buf = Vec::new();
    {
        let enc = flate2::write::GzEncoder::new(&mut gz_buf, flate2::Compression::default());
        let mut tar = tar::Builder::new(enc);

        let md = b"---\nname: tar-skill\ndescription: Tar desc\n---\nTar body";
        let mut h = tar::Header::new_gnu();
        h.set_size(md.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, "tar-skill/skill.md", &md[..])
            .unwrap();

        let sh = b"#!/bin/sh\necho ok\n";
        let mut h = tar::Header::new_gnu();
        h.set_size(sh.len() as u64);
        h.set_mode(0o755);
        h.set_cksum();
        tar.append_data(&mut h, "tar-skill/run.sh", &sh[..])
            .unwrap();

        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_mode(0o777);
        h.set_cksum();
        tar.append_link(&mut h, "tar-skill/badlink", "/etc/passwd")
            .unwrap();

        tar.into_inner().unwrap().finish().unwrap();
    }
    let tar_digest = format!(
        "sha256:{}",
        Sha256::digest(&gz_buf)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );

    let zip_buf = make_zip(&[(
        "z/SKILL.md",
        b"---\nname: zip-skill\n---\nZip",
        Some(0o644),
        CompressionMethod::Deflated,
    )]);
    let md_bytes = b"---\nname: md-skill\ndescription: Single md\n---\nBody";

    Mock::given(method("GET"))
        .and(path("/.well-known/agent-skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [
                {
                    "name": "tar-skill",
                    "type": "archive",
                    "description": "Tar archive",
                    "url": "/downloads/tar-blob",
                    "digest": tar_digest
                },
                {
                    "name": "bad-digest",
                    "type": "archive",
                    "url": "/downloads/tar-blob",
                    "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                },
                {
                    "name": "zip-skill",
                    "type": "archive",
                    "url": "/downloads/zip-blob"
                },
                {
                    "name": "md-skill",
                    "type": "skill-md",
                    "url": "/downloads/single-md"
                },
                {
                    "name": "fallback-skill",
                    "description": "empty entry"
                }
            ]
        })))
        .mount(&server)
        .await;

    // Second index provides fallback-skill with files.
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{
                "name": "fallback-skill",
                "files": ["SKILL.md"]
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/fallback-skill/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("from fallback"))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/downloads/tar-blob"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(gz_buf))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/downloads/zip-blob"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(zip_buf))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/downloads/single-md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(md_bytes.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let tar_pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: host.clone(),
            slug: "tar-skill".into(),
        })
        .await
        .unwrap();
    assert!(!tar_pkg.complete);
    assert_eq!(tar_pkg.files.len(), 2);
    assert_eq!(tar_pkg.files[0].path, "SKILL.md");
    assert_eq!(tar_pkg.files[1].path, "run.sh");
    assert!(tar_pkg.files[1].executable);

    let bad_err = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: host.clone(),
            slug: "bad-digest".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(bad_err, SkillError::Unsafe(_)));

    let zip_pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: host.clone(),
            slug: "zip-skill".into(),
        })
        .await
        .unwrap();
    assert!(zip_pkg.complete);
    assert_eq!(zip_pkg.files[0].path, "SKILL.md");

    let md_pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: host.clone(),
            slug: "md-skill".into(),
        })
        .await
        .unwrap();
    assert!(md_pkg.complete);
    assert_eq!(md_pkg.files.len(), 1);
    assert_eq!(md_pkg.files[0].path, "SKILL.md");
    assert_eq!(md_pkg.files[0].bytes, md_bytes);

    let fb_pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: host.clone(),
            slug: "fallback-skill".into(),
        })
        .await
        .unwrap();
    assert_eq!(fb_pkg.files[0].bytes, b"from fallback");

    // Rate limit must not turn into NotFound.
    let rl_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/agent-skills/index.json"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&rl_server)
        .await;
    let rl_err = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: rl_server.address().to_string(),
            slug: "any".into(),
        })
        .await
        .unwrap_err();
    assert!(
        matches!(rl_err, SkillError::RateLimited(_)),
        "got {rl_err:?}"
    );

    // Offline must not turn into NotFound.
    let off_err = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "127.0.0.1:9".into(),
            slug: "any".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(off_err, SkillError::Offline(_)), "got {off_err:?}");
}

#[test]
fn tar_gz_bomb_is_rejected_on_unpacked_bytes() {
    let mut gz_buf = Vec::new();
    {
        let enc = flate2::write::GzEncoder::new(&mut gz_buf, flate2::Compression::default());
        let mut tar = tar::Builder::new(enc);
        let big = vec![0u8; (MAX_FILE_BYTES + 1024) as usize];
        let mut h = tar::Header::new_gnu();
        h.set_size(big.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, "big.bin", &big[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();
    }
    assert!(gz_buf.len() < 1024 * 1024);
    let err = crate::archive::extract_archive(&gz_buf, |_| false).unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)));
}

/// A site that has no index at its root. Its skills.sh page names `address`.
async fn site_with_listed_address(address: impl Fn(&str) -> String) -> (MockServer, SkillRef) {
    let server = MockServer::start().await;
    let host = server.address().to_string();
    let command = format!("<code>npx skills add {}</code>", address(&host));
    Mock::given(method("GET"))
        .and(path(format!("/site/{}/demo", host.replace(':', "%3A"))))
        .respond_with(ResponseTemplate::new(200).set_body_string(command))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/team/pack/.well-known/skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{ "name": "demo", "files": ["SKILL.md"] }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/team/pack/.well-known/skills/demo/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: demo\n---\nHello"))
        .mount(&server)
        .await;
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: host,
        slug: "demo".into(),
    };
    (server, skill)
}

#[tokio::test]
async fn website_source_uses_the_address_listed_on_skills_sh() {
    let (server, skill) =
        site_with_listed_address(|host| format!("http://{host}/team/pack/")).await;
    let uri = server.uri();
    let package = test_client(&uri, &uri, &uri, &uri, &uri)
        .fetch(&skill)
        .await
        .unwrap();
    assert_eq!(package.files[0].bytes, b"---\nname: demo\n---\nHello");
}

#[tokio::test]
async fn website_source_ignores_a_listed_address_on_another_site() {
    let (server, skill) = site_with_listed_address(|host| {
        format!(
            "http://localhost:{}/team/pack",
            host.split(':').nth(1).unwrap()
        )
    })
    .await;
    let uri = server.uri();
    let error = test_client(&uri, &uri, &uri, &uri, &uri)
        .fetch(&skill)
        .await
        .unwrap_err();
    assert!(matches!(error, SkillError::NotFound(_)));
}

#[tokio::test]
#[ignore = "live network"]
async fn live_fetch_modelscope_through_its_listed_address() {
    let package = RegistryClient::new()
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "modelscope.cn".into(),
            slug: "canvas-design".into(),
        })
        .await
        .unwrap();
    assert!(package.files.iter().any(|file| file.path == "SKILL.md"));
}

#[tokio::test]
async fn detail_preserves_none_file_size_when_tree_omits_size() {
    let server = MockServer::start().await;
    let skill_md = b"---\nname: NoSize\n---\nBody";

    Mock::given(method("GET"))
        .and(path("/repos/acme/nosize/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "s1",
            "truncated": false,
            "tree": [
                { "path": "s/SKILL.md", "mode": "100644", "type": "blob", "sha": "a" },
                { "path": "s/font.ttf", "mode": "100644", "type": "blob", "sha": "b" }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/nosize/s1/s/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let detail = client
        .detail(&SkillRef {
            registry: Registry::Github,
            source: "acme/nosize".into(),
            slug: "s".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail.files[0].size, None);
    assert_eq!(detail.files[1].size, None);
}

#[tokio::test]
async fn incomplete_package_is_not_cached() {
    let server = MockServer::start().await;
    let tree_hits = Arc::new(AtomicUsize::new(0));
    let tree_hits_c = Arc::clone(&tree_hits);
    let skill_md = b"---\nname: Partial\n---\nBody";
    let sha = git_blob_sha1(skill_md);

    Mock::given(method("GET"))
        .and(path("/repos/acme/flaky/git/trees/HEAD"))
        .respond_with(move |_req: &wiremock::Request| {
            let n = tree_hits_c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                ResponseTemplate::new(403)
                    .insert_header("x-ratelimit-remaining", "0")
                    .set_body_string("rate limited")
            } else {
                ResponseTemplate::new(200).set_body_json(json!({
                    "sha": "ok1",
                    "truncated": false,
                    "tree": [
                        { "path": "partial/SKILL.md", "mode": "100644", "type": "blob", "sha": sha, "size": skill_md.len() },
                        { "path": "partial/font.ttf", "mode": "100644", "type": "blob", "sha": "f1", "size": 4 }
                    ]
                }))
            }
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/download/acme/flaky/partial"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{ "path": "SKILL.md", "contents": String::from_utf8_lossy(skill_md) }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/flaky/ok1/partial/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(skill_md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/flaky/ok1/partial/font.ttf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1, 2, 3, 4]))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::SkillsSh,
        source: "acme/flaky".into(),
        slug: "partial".into(),
    };

    let first = client.fetch(&skill).await.unwrap();
    assert!(!first.complete);
    assert_eq!(first.files.len(), 1);

    let second = client.fetch(&skill).await.unwrap();
    assert!(
        second.complete,
        "second fetch must retry instead of returning cached partial"
    );
    assert_eq!(second.files.len(), 2);
}

#[tokio::test]
async fn audits_error_distinction_and_clawhub_flags() {
    let server = MockServer::start().await;

    // Empty audit response -> Ok(vec![]) and detail.audits == Some(vec![]).
    Mock::given(method("GET"))
        .and(path("/audit"))
        .and(query_param("source", "acme/empty"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/empty/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "e1",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "a", "size": 10 }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/empty/e1/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: Empty\n---\nBody"))
        .mount(&server)
        .await;

    // Failing audit endpoint -> Err and detail.audits == None (detail still succeeds).
    Mock::given(method("GET"))
        .and(path("/audit"))
        .and(query_param("source", "acme/down"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/down/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "d1",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "a", "size": 10 }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/down/d1/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: Down\n---\nBody"))
        .mount(&server)
        .await;

    // ClawHub search with trust.clawHubVerdict and native flags.
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [
                {
                    "slug": "verdict-mal",
                    "ownerHandle": "u1",
                    "displayName": "Verdict Mal",
                    "trust": { "clawHubVerdict": "malicious" },
                    "native": { "ownerHandle": "u1", "skill": { "slug": "verdict-mal", "isSuspicious": false } }
                },
                {
                    "slug": "verdict-susp",
                    "ownerHandle": "u2",
                    "displayName": "Verdict Susp",
                    "trust": { "clawHubVerdict": "suspicious" },
                    "native": { "ownerHandle": "u2", "skill": { "slug": "verdict-susp", "isSuspicious": false } }
                },
                {
                    "slug": "mal-blocked",
                    "ownerHandle": "u3",
                    "displayName": "Mal Blocked",
                    "trust": { "clawHubVerdict": "clean" },
                    "native": { "ownerHandle": "u3", "skill": { "slug": "mal-blocked", "isMalwareBlocked": true } }
                },
                {
                    "slug": "clean-one",
                    "ownerHandle": "u4",
                    "displayName": "Clean One",
                    "trust": { "clawHubVerdict": "clean" },
                    "native": { "ownerHandle": "u4", "skill": { "slug": "clean-one", "isSuspicious": false } }
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "skills": [] })))
        .mount(&server)
        .await;

    // ClawHub detail with malicious verdict, malware blocked, and failing detail.
    let zip = make_zip(&[(
        "SKILL.md",
        b"---\nname: x\n---\nBody",
        Some(0o644),
        CompressionMethod::Deflated,
    )]);
    Mock::given(method("GET"))
        .and(path("/api/v1/download"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(zip))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/skills/verdict-mal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skill": { "slug": "verdict-mal", "displayName": "VM" },
            "moderation": { "isSuspicious": false, "isMalwareBlocked": false, "verdict": "malicious" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/skills/mal-blocked"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skill": { "slug": "mal-blocked", "displayName": "MB" },
            "moderation": { "isSuspicious": false, "isMalwareBlocked": true, "verdict": "clean" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/skills/broken"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );

    let empty_skill = SkillRef {
        registry: Registry::Github,
        source: "acme/empty".into(),
        slug: ".".into(),
    };
    assert_eq!(client.audits(&empty_skill).await.unwrap(), vec![]);
    assert_eq!(
        client.detail(&empty_skill).await.unwrap().audits,
        Some(vec![])
    );

    let down_skill = SkillRef {
        registry: Registry::Github,
        source: "acme/down".into(),
        slug: ".".into(),
    };
    assert!(client.audits(&down_skill).await.is_err());
    assert_eq!(client.detail(&down_skill).await.unwrap().audits, None);

    // Website source -> Ok(vec![]) and detail.audits == Some(vec![]).
    let web_host = server.address().to_string();
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{ "name": "web", "files": ["SKILL.md"] }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/web/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: web\n---\nHi"))
        .mount(&server)
        .await;
    let web_skill = SkillRef {
        registry: Registry::SkillsSh,
        source: web_host,
        slug: "web".into(),
    };
    assert_eq!(client.audits(&web_skill).await.unwrap(), vec![]);
    assert_eq!(
        client.detail(&web_skill).await.unwrap().audits,
        Some(vec![])
    );

    // ClawHub search flags.
    let search = client.search("verdict", |_| {}).await;
    let flag_of = |slug: &str| {
        search
            .skills
            .iter()
            .find(|s| s.skill.slug == slug)
            .unwrap()
            .flagged
    };
    assert!(flag_of("verdict-mal"));
    assert!(flag_of("verdict-susp"));
    assert!(flag_of("mal-blocked"));
    assert!(!flag_of("clean-one"));

    // ClawHub audits & detail.
    for slug in ["verdict-mal", "mal-blocked"] {
        let s = SkillRef {
            registry: Registry::ClawHub,
            source: "u".into(),
            slug: slug.into(),
        };
        let audits = client.audits(&s).await.unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].provider, "ClawHub");
        assert_eq!(audits[0].risk, Risk::Critical);
        let detail = client.detail(&s).await.unwrap();
        assert!(detail.summary.flagged);
        assert_eq!(detail.audits, Some(audits));
    }

    let broken = SkillRef {
        registry: Registry::ClawHub,
        source: "u".into(),
        slug: "broken".into(),
    };
    assert!(client.audits(&broken).await.is_err());
    let broken_detail = client.detail(&broken).await.unwrap();
    assert_eq!(broken_detail.audits, None);
    assert!(!broken_detail.summary.flagged);
}

#[tokio::test]
async fn detail_populates_allowed_tools_and_hooks_from_frontmatter() {
    let server = MockServer::start().await;
    let md = b"---\nname: ToolUser\nallowed-tools: Bash(git:*), Read\nhooks:\n  Stop:\n    - hooks: []\n---\n\n# Body\n";

    Mock::given(method("GET"))
        .and(path("/repos/acme/tools/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "t1",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "a", "size": md.len() }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/tools/t1/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(md.to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let detail = client
        .detail(&SkillRef {
            registry: Registry::Github,
            source: "acme/tools".into(),
            slug: ".".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail.allowed_tools.as_deref(), Some("Bash(git:*), Read"));
    assert!(detail.hooks);
}

#[tokio::test]
async fn well_known_files_index_detail_fetches_only_skill_md() {
    let server = MockServer::start().await;
    let host = server.address().to_string();
    let other_hits = Arc::new(AtomicUsize::new(0));
    let other_hits_c = Arc::clone(&other_hits);

    Mock::given(method("GET"))
        .and(path("/.well-known/skills/index.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "skills": [{
                "name": "bigsite",
                "description": "Big site skill",
                "files": ["SKILL.md", "assets/font.ttf", "refs/guide.md"]
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/bigsite/SKILL.md"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("---\nname: bigsite\nallowed-tools: Read\n---\n# Big"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/bigsite/assets/font.ttf"))
        .respond_with(move |_req: &wiremock::Request| {
            other_hits_c.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(500)
        })
        .mount(&server)
        .await;
    let other_hits_c2 = Arc::clone(&other_hits);
    Mock::given(method("GET"))
        .and(path("/.well-known/skills/bigsite/refs/guide.md"))
        .respond_with(move |_req: &wiremock::Request| {
            other_hits_c2.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(500)
        })
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let detail = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: host,
            slug: "bigsite".into(),
        })
        .await
        .unwrap();
    assert!(detail.complete);
    assert_eq!(detail.readme.trim(), "# Big");
    assert_eq!(detail.allowed_tools.as_deref(), Some("Read"));
    assert_eq!(detail.audits, Some(vec![]));
    assert_eq!(detail.files.len(), 3);
    assert!(
        detail
            .files
            .iter()
            .all(|f| f.size.is_none() && !f.executable)
    );
    assert_eq!(other_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn git_fallback_blocks_file_protocol_when_strict() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("acme").join("demo.git");
    let work_dir = temp.path().join("work");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(temp.path().join("acme")).unwrap();

    let run = |args: &[&str], dir: &std::path::Path| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
    };
    run(&["init", "-b", "main"], &work_dir);
    run(&["config", "user.email", "t@example.com"], &work_dir);
    run(&["config", "user.name", "t"], &work_dir);
    std::fs::write(work_dir.join("SKILL.md"), b"hi").unwrap();
    run(&["add", "SKILL.md"], &work_dir);
    run(&["commit", "-m", "init"], &work_dir);
    run(
        &[
            "clone",
            "--bare",
            work_dir.to_str().unwrap(),
            repo_dir.to_str().unwrap(),
        ],
        temp.path(),
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/demo/git/trees/HEAD"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .set_body_string("rate limited"),
        )
        .mount(&server)
        .await;

    let client = RegistryClient::with_endpoints(Endpoints {
        skills_sh: server.uri(),
        audit: server.uri(),
        claw_hub: server.uri(),
        github_api: server.uri(),
        github_raw: server.uri(),
        git_clone_base: format!("file://{}", temp.path().display()),
        allow_insecure_hosts: false,
        disable_git: false,
    });

    let err = client
        .fetch(&SkillRef {
            registry: Registry::Github,
            source: "acme/demo".into(),
            slug: ".".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::RateLimited(_)), "got {err:?}");
}

#[tokio::test]
#[ignore = "live network"]
async fn live_git_fallback_canvas_design() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/anthropics/skills/git/trees/HEAD"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .set_body_string("rate limited"),
        )
        .mount(&server)
        .await;

    let defaults = Endpoints::default();
    let client = RegistryClient::with_endpoints(Endpoints {
        github_api: server.uri(),
        ..defaults
    });

    let started = std::time::Instant::now();
    let pkg = client
        .fetch(&SkillRef {
            registry: Registry::SkillsSh,
            source: "anthropics/skills".into(),
            slug: "canvas-design".into(),
        })
        .await
        .unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "git-fallback canvas-design fetch: {} files, complete={}, {:.2}s",
        pkg.files.len(),
        pkg.complete,
        elapsed.as_secs_f64()
    );
    assert!(pkg.complete);
    assert_eq!(pkg.files.len(), 83);
}

#[tokio::test]
#[ignore = "live network"]
async fn live_detail_modelscope_canvas_design() {
    let client = RegistryClient::new();
    let started = std::time::Instant::now();
    let detail = client
        .detail(&SkillRef {
            registry: Registry::SkillsSh,
            source: "modelscope.cn".into(),
            slug: "canvas-design".into(),
        })
        .await
        .unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "modelscope canvas-design detail: {} files, complete={}, {:.2}s",
        detail.files.len(),
        detail.complete,
        elapsed.as_secs_f64()
    );
    assert!(detail.complete);
    assert!(detail.files.iter().any(|f| f.path == "SKILL.md"));
    assert!(detail.files.iter().all(|f| f.size.is_none()));
    assert!(!detail.readme.trim().is_empty());
}

#[tokio::test]
async fn download_files_stops_when_running_total_exceeds_limit() {
    let server = MockServer::start().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);

    for i in 0..20 {
        let hits_c = Arc::clone(&hits_c);
        Mock::given(method("GET"))
            .and(path(format!("/f/{i}")))
            .respond_with(move |_req: &wiremock::Request| {
                hits_c.fetch_add(1, Ordering::SeqCst);
                let delay = if i >= 4 {
                    std::time::Duration::from_millis(200)
                } else {
                    std::time::Duration::ZERO
                };
                ResponseTemplate::new(200)
                    .set_delay(delay)
                    .set_body_bytes(vec![b'a'; 400])
            })
            .mount(&server)
            .await;
    }

    let http = crate::http::HttpClient::new(true);
    let requests: Vec<(usize, String, String, bool)> = (0..20)
        .map(|i| {
            (
                i,
                format!("f{i}.bin"),
                format!("{}/f/{i}", server.uri()),
                false,
            )
        })
        .collect();
    let err = crate::http::download_files(&http, requests, false, 2, 1024, 1000)
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Unsafe(_)), "got {err:?}");
    let seen = hits.load(Ordering::SeqCst);
    assert!(
        seen < 20,
        "expected early stop before downloading all 20 files, got {seen}"
    );
}

#[tokio::test]
async fn audits_timeout_returns_err_and_detail_succeeds_with_none() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/audit"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_secs(6))
                .set_body_json(json!({})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/slow/git/trees/HEAD"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "s1",
            "truncated": false,
            "tree": [
                { "path": "SKILL.md", "mode": "100644", "type": "blob", "sha": "a", "size": 10 }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/acme/slow/s1/SKILL.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("---\nname: Slow\n---\nBody"))
        .mount(&server)
        .await;

    let client = test_client(
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
        &server.uri(),
    );
    let skill = SkillRef {
        registry: Registry::Github,
        source: "acme/slow".into(),
        slug: ".".into(),
    };

    let err = client.audits(&skill).await.unwrap_err();
    assert!(matches!(err, SkillError::Offline(_)), "got {err:?}");

    let detail = client.detail(&skill).await.unwrap();
    assert_eq!(detail.audits, None);
    assert_eq!(detail.summary.name, "Slow");
}
