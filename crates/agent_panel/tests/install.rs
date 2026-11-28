//! KTD7: HTTP reaches only the open window's hosts, over HTTPS, redirects included; the
//! registry keeps only exactly pinned npm entries; an install is the pinned version or an
//! error.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_panel::install::{
    NpmAgent, REGISTRY_URL, ScopedHttpClient, fetch_registry, parse_registry, resolve,
};
use futures::AsyncReadExt as _;
use http_client::{AsyncBody, FakeHttpClient, HttpClient, Response};

const CDN: &str = "cdn.agentclientprotocol.com";

fn registry() -> String {
    serde_json::json!({ "agents": [
        { "id": "codex-acp", "name": "Codex", "distribution": { "npx": { "package": "@agentclientprotocol/codex-acp@2.12.1" } } },
        { "id": "gemini", "name": "Gemini", "distribution": { "npx": { "package": "@google/gemini-cli@0.71.1", "args": ["--acp"] } } },
        { "id": "range", "name": "R", "distribution": { "npx": { "package": "x@^1.0.0" } } },
        { "id": "tag", "name": "T", "distribution": { "npx": { "package": "x@latest" } } },
        { "id": "unpinned", "name": "U", "distribution": { "npx": { "package": "x" } } },
        { "id": "path", "name": "P", "distribution": { "npx": { "package": "../evil@1.0.0" } } },
        { "id": "option", "name": "O", "distribution": { "npx": { "package": "-x@1.0.0" } } },
        { "id": "scoped-option", "name": "S", "distribution": { "npx": { "package": "@-x/y@1.0.0" } } },
        { "id": "url", "name": "W", "distribution": { "npx": { "package": "git+https://e.com/x@1.0.0" } } },
        { "id": "badargs", "name": "B", "distribution": { "npx": { "package": "y@1.0.0", "args": [1] } } },
        { "id": "binary", "name": "Bin", "distribution": { "binary": { "darwin-aarch64": { "archive": "https://github.com/a/b" } } } }
    ]})
    .to_string()
}

/// A fake upstream that counts requests and answers each with `answer(url)`.
fn upstream(
    answer: impl Fn(&str) -> Response<AsyncBody> + Send + Sync + 'static,
) -> (Arc<ScopedHttpClient>, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let answer = Arc::new(answer);
    let fake = FakeHttpClient::create(move |req| {
        seen.fetch_add(1, Ordering::SeqCst);
        let response = answer(&req.uri().to_string());
        async move { Ok(response) }
    });
    (ScopedHttpClient::new(fake), count)
}

fn ok(body: &str) -> Response<AsyncBody> {
    Response::builder()
        .status(200)
        .body(AsyncBody::from(body.to_owned()))
        .expect("test step")
}

fn redirect(to: &str) -> Response<AsyncBody> {
    Response::builder()
        .status(302)
        .header("location", to)
        .body(AsyncBody::empty())
        .expect("test step")
}

async fn body(client: &ScopedHttpClient, url: &str) -> anyhow::Result<String> {
    let mut response = client.get(url, AsyncBody::empty(), true).await?;
    let mut text = String::new();
    response.body_mut().read_to_string(&mut text).await?;
    Ok(text)
}

#[test]
fn nothing_goes_out_unless_a_window_is_open() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|_| ok("x"));
        let refused = body(&client, REGISTRY_URL).await.expect_err("must fail");
        assert!(refused.to_string().contains("bloqueado"), "{refused}");

        let window = client.open([CDN.to_owned()]);
        assert_eq!(body(&client, REGISTRY_URL).await.expect("test step"), "x");
        for url in [
            "http://cdn.agentclientprotocol.com/registry.json",
            "https://registry.npmjs.org/x",
            "https://cdn.agentclientprotocol.com.evil.com/x",
            "https://evil.com/?h=cdn.agentclientprotocol.com",
        ] {
            assert!(body(&client, url).await.is_err(), "{url} must be refused");
        }
        drop(window);
        assert!(body(&client, REGISTRY_URL).await.is_err());
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "only the one allowed request left"
        );
    });
}

#[test]
fn each_redirect_hop_is_checked() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|url| {
            if url.ends_with("/off") {
                redirect("https://evil.com/steal")
            } else if url.ends_with("/down") {
                redirect("http://cdn.agentclientprotocol.com/plain")
            } else if url.ends_with("/same") {
                redirect("/final")
            } else if url.ends_with("/loop") {
                redirect("/loop")
            } else {
                ok("final")
            }
        });
        let _window = client.open([CDN.to_owned()]);
        let base = "https://cdn.agentclientprotocol.com";
        assert_eq!(
            body(&client, &format!("{base}/same"))
                .await
                .expect("test step"),
            "final"
        );
        assert_eq!(count.load(Ordering::SeqCst), 2);
        for path in ["/off", "/down"] {
            let before = count.load(Ordering::SeqCst);
            let refused = body(&client, &format!("{base}{path}"))
                .await
                .expect_err("must fail");
            assert!(
                refused.to_string().contains("bloqueado"),
                "{path}: {refused}"
            );
            assert_eq!(
                count.load(Ordering::SeqCst),
                before + 1,
                "{path}: the hop never went out"
            );
        }
        assert!(body(&client, &format!("{base}/loop")).await.is_err());
    });
}

#[test]
fn the_registry_keeps_only_exactly_pinned_npm_entries() {
    let agents = parse_registry(registry().as_bytes()).expect("test step");
    assert_eq!(
        agents,
        [
            NpmAgent {
                id: "codex-acp".into(),
                name: "Codex".into(),
                package: "@agentclientprotocol/codex-acp".into(),
                version: "2.12.1".into(),
                args: vec![],
            },
            NpmAgent {
                id: "gemini".into(),
                name: "Gemini".into(),
                package: "@google/gemini-cli".into(),
                version: "0.71.1".into(),
                args: vec!["--acp".into()],
            },
        ]
    );
    assert!(parse_registry(b"not json").is_err());
    assert!(parse_registry(b"{}").is_err());
}

#[test]
fn fetching_the_registry_opens_only_the_cdn_and_closes_it() {
    futures::executor::block_on(async {
        let text = registry();
        let (client, count) = upstream(move |url| {
            assert_eq!(url, REGISTRY_URL);
            ok(&text)
        });
        assert_eq!(fetch_registry(&client).await.expect("test step").len(), 2);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(
            body(&client, REGISTRY_URL).await.is_err(),
            "the window closed"
        );
    });
}

fn package(dir: &std::path::Path, manifest: serde_json::Value) -> std::path::PathBuf {
    let pkg = dir.join("node_modules/@s/agent");
    fs::create_dir_all(pkg.join("dist")).expect("test step");
    fs::write(pkg.join("dist/index.js"), "").expect("test step");
    fs::write(pkg.join("package.json"), manifest.to_string()).expect("test step");
    pkg
}

#[test]
fn an_install_is_the_pinned_version_or_an_error() {
    let agent = NpmAgent {
        id: "a".into(),
        name: "A".into(),
        package: "@s/agent".into(),
        version: "1.2.3".into(),
        args: vec!["--acp".into()],
    };
    let tmp = tempfile::tempdir().expect("test step");
    let dir = tmp.path();
    let pkg = package(
        dir,
        serde_json::json!({ "version": "1.2.3", "bin": { "agent": "dist/index.js" } }),
    );
    let installed = resolve(dir, &agent).expect("test step");
    assert_eq!(
        installed.script,
        fs::canonicalize(pkg.join("dist/index.js")).expect("test step")
    );
    assert_eq!(installed.args, ["--acp"]);

    package(
        dir,
        serde_json::json!({ "version": "1.2.4", "bin": "dist/index.js" }),
    );
    let err = resolve(dir, &agent).expect_err("must fail").to_string();
    assert!(err.contains("difere"), "{err}");

    package(
        dir,
        serde_json::json!({ "version": "1.2.3", "bin": "../../../outside.js" }),
    );
    fs::write(dir.join("outside.js"), "").expect("test step");
    let err = resolve(dir, &agent).expect_err("must fail").to_string();
    assert!(err.contains("fora do pacote"), "{err}");

    package(dir, serde_json::json!({ "version": "1.2.3" }));
    assert!(resolve(dir, &agent).is_err(), "no bin");
}
