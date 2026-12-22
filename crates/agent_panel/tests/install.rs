//! KTD7: HTTP reaches only the open window's hosts, over HTTPS, redirects included; npm runs
//! with none of the user's npm setup and out only through a proxy to the registry's host; the
//! registry keeps only exactly pinned npm entries; an install is the pinned version or an
//! error.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_panel::install::{
    EgressProxy, MAX_TUNNELS, NPM_REGISTRY, Npm, NpmAgent, REGISTRY_URL, RegistryCacheEntry,
    ScopedHttpClient, connect_target, fetch_registry, fetch_registry_cached, install, is_global_ip,
    load_registry_cache, parse_registry, resolve, save_registry_cache,
};
use flate2::{Compression, write::GzEncoder};
use futures::AsyncReadExt as _;
use http_client::http::header;
use http_client::{AsyncBody, FakeHttpClient, HttpClient, Response};
use proptest::prelude::*;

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

async fn body(client: &impl HttpClient, url: &str) -> anyhow::Result<String> {
    let mut response = client.get(url, AsyncBody::empty(), true).await?;
    let mut text = String::new();
    response.body_mut().read_to_string(&mut text).await?;
    Ok(text)
}

#[test]
fn a_window_reaches_only_its_hosts_over_https() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|_| ok("x"));
        let closed = client.open([]);
        let refused = body(&closed, REGISTRY_URL).await.expect_err("must fail");
        assert!(refused.to_string().contains("bloqueado"), "{refused}");

        let window = client.open([CDN.to_owned()]);
        assert_eq!(body(&window, REGISTRY_URL).await.expect("test step"), "x");
        for url in [
            "http://cdn.agentclientprotocol.com/registry.json",
            "https://registry.npmjs.org/x",
            "https://cdn.agentclientprotocol.com.evil.com/x",
            "https://evil.com/?h=cdn.agentclientprotocol.com",
        ] {
            assert!(body(&window, url).await.is_err(), "{url} must be refused");
        }
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "only the one allowed request left"
        );
    });
}

#[test]
fn each_install_has_its_own_window() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|_| ok("x"));
        let registry = client.open([CDN.to_owned()]);
        let other = client.open(["registry.npmjs.org".to_owned()]);
        assert_eq!(
            body(&registry, REGISTRY_URL)
                .await
                .expect("a second window keeps the first's hosts"),
            "x"
        );
        assert!(
            body(&other, REGISTRY_URL).await.is_err(),
            "nor does it borrow them"
        );
        drop(other);
        assert_eq!(
            body(&registry, REGISTRY_URL)
                .await
                .expect("closing one leaves the other open"),
            "x"
        );
        assert_eq!(count.load(Ordering::SeqCst), 2);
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
        let client = client.open([CDN.to_owned()]);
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
fn a_fifth_redirect_is_followed_and_a_sixth_refused() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|url| {
            let hops: usize = url
                .rsplit("/r")
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            if hops == 0 {
                ok("final")
            } else {
                redirect(&format!("/r{}", hops - 1))
            }
        });
        let client = client.open([CDN.to_owned()]);
        let base = "https://cdn.agentclientprotocol.com";
        assert_eq!(
            body(&client, &format!("{base}/r5"))
                .await
                .expect("five redirects"),
            "final"
        );
        assert_eq!(count.load(Ordering::SeqCst), 6);
        let refused = body(&client, &format!("{base}/r6")).await.expect_err("six");
        assert!(refused.to_string().contains("demais"), "{refused}");
        assert_eq!(
            count.load(Ordering::SeqCst),
            12,
            "the sixth hop never went out"
        );
    });
}

fn npm_hosts() -> BTreeSet<String> {
    ["registry.npmjs.org".to_owned()].into()
}

#[test]
fn the_proxy_tunnels_only_connect_to_an_allowed_host_on_443() {
    let hosts = npm_hosts();
    let target = |head: &str| connect_target(head, &hosts);
    assert_eq!(
        target("CONNECT registry.npmjs.org:443 HTTP/1.1\r\nHost: x\r\n\r\n").as_deref(),
        Some("registry.npmjs.org")
    );
    assert_eq!(
        target("CONNECT Registry.NPMJS.org:443 HTTP/1.1\r\n\r\n").as_deref(),
        Some("registry.npmjs.org"),
        "host names fold case"
    );
    for refused in [
        "GET http://registry.npmjs.org/x HTTP/1.1\r\n\r\n",
        "CONNECT evil.example:443 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org.evil.example:443 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org.:443 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org:80 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org:4430 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org HTTP/1.1\r\n\r\n",
        "CONNECT 104.16.0.35:443 HTTP/1.1\r\n\r\n",
        "CONNECT [::1]:443 HTTP/1.1\r\n\r\n",
        "CONNECT localhost:443 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org:443 HTTP/1.1 extra\r\n\r\n",
    ] {
        assert_eq!(target(refused), None, "{refused:?}");
    }
    let local: BTreeSet<String> = ["localhost".to_owned(), "127.0.0.1".to_owned()].into();
    assert_eq!(
        connect_target("CONNECT localhost:443 HTTP/1.1\r\n\r\n", &local),
        None
    );
    assert_eq!(
        connect_target("CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n", &local),
        None
    );
}

#[test]
fn the_proxy_answers_403_to_anything_else_and_is_gone_when_dropped() {
    let proxy = EgressProxy::start(npm_hosts()).expect("proxy");
    let addr = proxy.addr();
    assert!(addr.ip().is_loopback(), "{addr}");
    let authorization = proxy.authorization();
    // Loopback first: a proxy that tunnelled anything would fail here without a DNS lookup.
    for request in [
        "CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n",
        "GET http://registry.npmjs.org/x HTTP/1.1\r\nHost: registry.npmjs.org\r\n\r\n",
        "CONNECT evil.example:443 HTTP/1.1\r\n\r\n",
        "CONNECT registry.npmjs.org:80 HTTP/1.1\r\n\r\n",
    ] {
        let request = request.replacen(
            "\r\n\r\n",
            &format!("\r\nProxy-Authorization: {authorization}\r\n\r\n"),
            1,
        );
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
        assert!(
            answer.starts_with("HTTP/1.1 403"),
            "{request:?}: {answer:?}"
        );
    }
    drop(proxy);
    assert!(
        TcpStream::connect(addr).is_err(),
        "nothing listens after the run"
    );
}

/// A fake `npm` that records its argument list, its environment's names (never values) and
/// the size of the configs it is given, then lays out `@s/agent@1.2.3`.
fn fake_npm(root: &std::path::Path) -> (Npm, std::path::PathBuf) {
    let bin = root.join("bin");
    let record = root.join("record");
    fs::create_dir_all(&bin).expect("bin");
    fs::create_dir_all(&record).expect("record");
    fs::write(bin.join("node"), "").expect("node");
    let r = record.display();
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$@" > "{r}/argv"
env | sed 's/=.*//' | sort > "{r}/env"
for a in "$@"; do
  case "$a" in
    --userconfig=*) wc -c < "${{a#--userconfig=}}" | tr -d ' ' > "{r}/userconfig" ;;
    --globalconfig=*) wc -c < "${{a#--globalconfig=}}" | tr -d ' ' > "{r}/globalconfig" ;;
  esac
done
printf '%s' "$npm_config_https_proxy" > "{r}/https-proxy"
printf '%s' "$npm_config_proxy" > "{r}/proxy"
mkdir -p node_modules/@s/agent/dist
printf '{{"version":"1.2.3","bin":"dist/index.js"}}' > node_modules/@s/agent/package.json
: > node_modules/@s/agent/dist/index.js
"#
    );
    let npm = bin.join("npm");
    fs::write(&npm, script).expect("npm");
    fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).expect("chmod");
    (
        Npm {
            node: bin.join("node"),
            npm,
        },
        record,
    )
}

/// npm names its error on the first line and ends with the path of its log, which is long under
/// Application Support: the installer looks for `ETARGET` to fall back to an older version.
#[test]
fn a_failed_npm_run_names_npms_error_code() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let (npm, _) = fake_npm(&root);
    let script = format!(
        "#!/bin/sh\necho 'npm error code ETARGET' >&2\necho 'npm error {}' >&2\nexit 1\n",
        "x".repeat(700)
    );
    fs::write(&npm.npm, script).expect("npm");
    let folder = root.join("installs/a/1.2.3");
    let run = npm.run(&folder, &["install"]);
    let error = futures::executor::block_on(run).expect_err("npm fails");
    assert!(format!("{error:#}").contains("ETARGET"), "{error:#}");
}

#[test]
fn npm_runs_with_none_of_the_users_npm_setup() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let (npm, record) = fake_npm(&root);
    let dir = root.join("installs/a/1.2.3");
    let agent = NpmAgent {
        id: "a".into(),
        name: "A".into(),
        package: "@s/agent".into(),
        version: "1.2.3".into(),
        args: vec![],
    };
    let installed = futures::executor::block_on(install(&npm, &dir, &agent)).expect("install");
    assert_eq!(installed.node, npm.node);

    let argv = fs::read_to_string(record.join("argv")).expect("argv");
    let argv: Vec<&str> = argv.lines().collect();
    let value = |flag: &str| {
        argv.iter()
            .find_map(|a| a.strip_prefix(&format!("--{flag}=")))
            .unwrap_or_else(|| panic!("--{flag} missing from {argv:?}"))
    };
    assert_eq!(value("registry"), NPM_REGISTRY);
    assert_eq!(&argv[..3], ["install", "@s/agent@1.2.3", "--save-exact"]);
    assert_eq!(value("prefix"), dir.display().to_string());
    for flag in [
        "--ignore-scripts",
        "--allow-git=none",
        "--allow-remote=none",
        "--noproxy=",
    ] {
        assert!(argv.contains(&flag), "{flag} missing from {argv:?}");
    }
    assert_eq!(value("min-release-age"), "7");
    assert_eq!(
        value("maxsockets"),
        MAX_TUNNELS.to_string(),
        "npm opens no more connections than the proxy holds"
    );
    let proxy = fs::read_to_string(record.join("https-proxy")).expect("proxy env");
    assert!(proxy.starts_with("http://tessera:"), "{proxy}");
    assert!(proxy.contains("@127.0.0.1:"), "{proxy}");
    assert_eq!(
        fs::read_to_string(record.join("proxy")).expect("proxy env"),
        proxy,
        "plain HTTP goes to the same proxy, which refuses it"
    );
    assert!(
        TcpStream::connect(proxy.rsplit('@').next().expect("host")).is_err(),
        "the proxy lived only for the run"
    );
    for flag in ["userconfig", "globalconfig", "cache", "git"] {
        let path = std::path::Path::new(value(flag));
        assert!(
            path.starts_with(dir.join(".npm-run")),
            "--{flag}={}",
            path.display()
        );
    }
    assert!(
        !dir.join(".npm-run").exists(),
        "the private npm folder is removed"
    );
    assert_ne!(
        value("userconfig"),
        value("globalconfig"),
        "npm refuses to load one file as both the user and the global config"
    );
    for config in ["userconfig", "globalconfig"] {
        let size = fs::read_to_string(record.join(config)).expect("size");
        assert_eq!(size.trim(), "0", "--{config} names a blank file");
    }
    let names = fs::read_to_string(record.join("env")).expect("env");
    let names: BTreeSet<&str> = names.lines().collect();
    let shell_own: BTreeSet<&str> = ["PWD", "SHLVL", "_", "OLDPWD"].into();
    let inherited: Vec<&&str> = names
        .iter()
        .filter(|n| {
            !["PATH", "HOME"].contains(n)
                && ![
                    "npm_config_https_proxy",
                    "npm_config_proxy",
                    "npm_config_noproxy",
                ]
                .contains(n)
                && !shell_own.contains(*n)
        })
        .collect();
    assert!(inherited.is_empty(), "npm inherited {inherited:?}");
    assert!(
        names.contains("PATH") && names.contains("HOME"),
        "{names:?}"
    );

    fs::write(dir.join(".npmrc"), "registry=https://evil.example/\n").expect("npmrc");
    let refused = futures::executor::block_on(install(&npm, &dir, &agent)).expect_err("npmrc");
    assert!(refused.to_string().contains(".npmrc"), "{refused}");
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
fn fetching_the_registry_asks_only_the_cdn() {
    futures::executor::block_on(async {
        let text = registry();
        let (client, count) = upstream(move |url| {
            assert_eq!(url, REGISTRY_URL);
            ok(&text)
        });
        assert_eq!(fetch_registry(&client).await.expect("test step").len(), 2);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    });
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).expect("gzip input");
    encoder.finish().expect("gzip output")
}

fn registry_response(encoding: Option<&str>, bytes: Vec<u8>) -> Response<AsyncBody> {
    let mut response = Response::builder().status(200);
    if let Some(encoding) = encoding {
        response = response.header(header::CONTENT_ENCODING, encoding);
    }
    response
        .body(AsyncBody::from(bytes))
        .expect("registry response")
}

proptest! {
    #[test]
    fn registry_gzip_matches_identity(name in "[a-z]{1,32}", copies in 1..40usize) {
        let mut document: serde_json::Value = serde_json::from_str(&registry()).expect("fixture");
        document["agents"][0]["name"] = format!("Codex ação {}", name.repeat(copies)).into();
        let plaintext = document.to_string().into_bytes();
        let (first, second) = plaintext.split_at(plaintext.len() / 2);
        let mut compressed = gzip(first);
        compressed.extend(gzip(second));
        prop_assert!(compressed.len() < plaintext.len());

        let (identity, _) = upstream(move |_| registry_response(Some("identity"), plaintext.clone()));
        let (gzip, _) = upstream(move |_| registry_response(Some("GZip"), compressed.clone()));
        let (identity, gzip) = futures::executor::block_on(async {
            (fetch_registry(&identity).await, fetch_registry(&gzip).await)
        });
        prop_assert_eq!(gzip.expect("gzip registry"), identity.expect("identity registry"));
    }
}

#[test]
fn registry_negotiates_gzip_at_every_redirect_hop() {
    let bytes = gzip(registry().as_bytes());
    let fake = FakeHttpClient::create(move |request| {
        assert_eq!(request.method(), http_client::http::Method::GET);
        assert_eq!(
            request
                .headers()
                .get(header::ACCEPT_ENCODING)
                .expect("gzip negotiation header"),
            "gzip"
        );
        let response = match request.uri().path() {
            "/registry/v1/latest/registry.json" => redirect("/registry/v1/next"),
            "/registry/v1/next" => redirect("/registry/v1/final"),
            "/registry/v1/final" => registry_response(Some("gzip"), bytes.clone()),
            path => panic!("unexpected registry path: {path}"),
        };
        async move { Ok(response) }
    });
    let client = ScopedHttpClient::new(fake);
    let agents = futures::executor::block_on(fetch_registry(&client)).expect("gzip registry");
    assert_eq!(
        agents,
        parse_registry(registry().as_bytes()).expect("fixture")
    );
}

#[test]
fn registry_cache_revalidates_with_etag_and_drops_validators_on_redirect() {
    let bytes = gzip(registry().as_bytes());
    let expected_wire_bytes = bytes.len();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let fake = FakeHttpClient::create(move |request| {
        let idx = seen.fetch_add(1, Ordering::SeqCst);
        let response = match (idx, request.uri().path()) {
            (0, "/registry/v1/latest/registry.json") => {
                assert!(request.headers().get(header::IF_NONE_MATCH).is_none());
                Response::builder()
                    .status(200)
                    .header(header::CONTENT_ENCODING, "gzip")
                    .header(header::ETAG, "\"v1-etag\"")
                    .header(header::LAST_MODIFIED, "Wed, 16 Dec 2026 01:15:29 GMT")
                    .body(AsyncBody::from(bytes.clone()))
                    .expect("200 response")
            }
            (1, "/registry/v1/latest/registry.json") => {
                assert_eq!(
                    request
                        .headers()
                        .get(header::IF_NONE_MATCH)
                        .and_then(|v| v.to_str().ok()),
                    Some("\"v1-etag\"")
                );
                assert_eq!(
                    request
                        .headers()
                        .get(header::IF_MODIFIED_SINCE)
                        .and_then(|v| v.to_str().ok()),
                    Some("Wed, 16 Dec 2026 01:15:29 GMT")
                );
                Response::builder()
                    .status(304)
                    .header(header::ETAG, "\"v1-etag-rotated\"")
                    .body(AsyncBody::empty())
                    .expect("304 response")
            }
            (2, "/registry/v1/latest/registry.json") => {
                assert_eq!(
                    request
                        .headers()
                        .get(header::IF_NONE_MATCH)
                        .and_then(|v| v.to_str().ok()),
                    Some("\"v1-etag-rotated\"")
                );
                redirect("/registry/v1/redirected")
            }
            (3, "/registry/v1/redirected") => {
                assert!(
                    request.headers().get(header::IF_NONE_MATCH).is_none(),
                    "redirect hop must never leak If-None-Match"
                );
                assert!(
                    request.headers().get(header::IF_MODIFIED_SINCE).is_none(),
                    "redirect hop must never leak If-Modified-Since"
                );
                Response::builder()
                    .status(200)
                    .header(header::CONTENT_ENCODING, "gzip")
                    .header(header::ETAG, "\"v2-etag\"")
                    .body(AsyncBody::from(bytes.clone()))
                    .expect("200 redirected")
            }
            (4, "/registry/v1/latest/registry.json") => {
                assert!(
                    request.headers().get(header::IF_NONE_MATCH).is_none(),
                    "redirected response must not leave cached validators on original URL"
                );
                assert!(
                    request.headers().get(header::IF_MODIFIED_SINCE).is_none(),
                    "redirected response must not leave cached Last-Modified on original URL"
                );
                redirect("/registry/v1/bad304")
            }
            (5, "/registry/v1/bad304") => Response::builder()
                .status(304)
                .body(AsyncBody::empty())
                .expect("invalid 304 after redirect"),
            other => panic!("unexpected request {other:?}"),
        };
        async move { Ok(response) }
    });
    let client = ScopedHttpClient::new(fake);
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache_path = tmp.path().join("registry-cache.json");

    // Cold fetch caches ETag and Last-Modified on disk.
    let first = futures::executor::block_on(fetch_registry_cached(
        &client,
        load_registry_cache(&cache_path).as_ref(),
    ))
    .expect("cold fetch");
    assert!(!first.not_modified);
    assert_eq!(first.wire_bytes, expected_wire_bytes);
    save_registry_cache(&cache_path, &first.cache).expect("save cache");

    // Warm conditional fetch receives 304 with 0 body bytes and updates rotated ETag.
    let loaded = load_registry_cache(&cache_path).expect("load cache");
    let second = futures::executor::block_on(fetch_registry_cached(&client, Some(&loaded)))
        .expect("304 fetch");
    assert!(second.not_modified);
    assert_eq!(second.wire_bytes, 0);
    assert_eq!(second.agents, first.agents);
    assert_eq!(second.cache.etag.as_deref(), Some("\"v1-etag-rotated\""));
    save_registry_cache(&cache_path, &second.cache).expect("save rotated cache");

    // Redirect hop never leaks If-None-Match / If-Modified-Since and does not persist validators
    // from another URL under the original cache key.
    let third = futures::executor::block_on(fetch_registry_cached(
        &client,
        load_registry_cache(&cache_path).as_ref(),
    ))
    .expect("redirected 200");
    assert!(!third.not_modified);
    assert_eq!(third.cache.etag, None);
    assert_eq!(third.cache.last_modified, None);
    save_registry_cache(&cache_path, &third.cache).expect("save cleared cache");

    // Next request after redirected 200 sends no conditional headers, and spurious 304 is refused.
    let redirected_304 = futures::executor::block_on(fetch_registry_cached(
        &client,
        load_registry_cache(&cache_path).as_ref(),
    ));
    assert!(redirected_304.is_err());

    // Spurious 304 after a redirect hop even with validators still cached is refused.
    let (redirected_with_cached_304, _) = upstream(|url| {
        if url.ends_with("/registry/v1/latest/registry.json") {
            redirect("/registry/v1/bad304")
        } else {
            Response::builder()
                .status(304)
                .body(AsyncBody::empty())
                .expect("invalid 304")
        }
    });
    assert!(
        futures::executor::block_on(fetch_registry_cached(
            &redirected_with_cached_304,
            Some(&second.cache),
        ))
        .is_err()
    );

    // Spurious 304 on cold cache is refused.
    let (empty_304_client, _) = upstream(|_| {
        Response::builder()
            .status(304)
            .body(AsyncBody::empty())
            .expect("304")
    });
    assert!(
        futures::executor::block_on(fetch_registry_cached(&empty_304_client, None)).is_err(),
        "304 without cached entry must be rejected"
    );

    // Tampered / corrupt / symlink cache files fall back cleanly to None (unconditional GET).
    fs::write(&cache_path, "{corrupt json").expect("corrupt cache");
    assert!(load_registry_cache(&cache_path).is_none());
    let tampered = RegistryCacheEntry {
        etag: Some("\"ok\"".into()),
        last_modified: None,
        agents: vec![NpmAgent {
            id: "codex-acp".into(),
            name: "Codex".into(),
            package: "../evil".into(),
            version: "latest".into(),
            args: vec![],
        }],
    };
    assert!(save_registry_cache(&cache_path, &tampered).is_err());
    fs::write(&cache_path, serde_json::to_vec(&tampered).expect("json")).expect("write tampered");
    assert!(load_registry_cache(&cache_path).is_none());

    let symlink_target = tmp.path().join("target.json");
    fs::write(&symlink_target, "{}").expect("target");
    fs::remove_file(&cache_path).expect("remove cache");
    std::os::unix::fs::symlink(&symlink_target, &cache_path).expect("symlink");
    assert!(load_registry_cache(&cache_path).is_none());
    assert!(save_registry_cache(&cache_path, &first.cache).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn registry_cache_rejects_cr_lf_validators_and_keeps_valid_round_trip(
        bad_etag in "[a-z0-9]{1,8}[\r\n][a-z0-9]{1,8}",
    ) {
        let mut valid = RegistryCacheEntry {
            etag: Some("\"prop-etag\"".into()),
            last_modified: Some("Wed, 16 Dec 2026 01:15:29 GMT".into()),
            agents: parse_registry(registry().as_bytes()).expect("fixture"),
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("cache.json");
        save_registry_cache(&path, &valid).expect("save valid");
        let loaded = load_registry_cache(&path).expect("load valid");
        prop_assert_eq!(loaded, valid.clone());

        valid.etag = Some(bad_etag);
        valid.last_modified = None;
        prop_assert!(save_registry_cache(&path, &valid).is_err());
    }
}

#[test]
fn registry_rejects_corrupt_and_oversized_responses() {
    const LIMIT: usize = 4 * 1024 * 1024;
    let text = registry();
    let mut corrupt = gzip(text.as_bytes());
    let checksum = corrupt.len() - 8;
    corrupt[checksum] ^= 1;
    let mut oversized = text.into_bytes();
    oversized.resize(LIMIT + 1, b' ');
    let compressed = gzip(&oversized);
    assert!(compressed.len() < LIMIT);

    for (case, encoding, bytes) in [
        ("corrupt checksum", Some("gzip"), corrupt),
        ("oversized transfer", None, oversized),
        ("oversized expansion", Some("gzip"), compressed),
        ("unsupported encoding", Some("br"), registry().into_bytes()),
    ] {
        let (client, _) = upstream(move |_| registry_response(encoding, bytes.clone()));
        assert!(
            futures::executor::block_on(fetch_registry(&client)).is_err(),
            "{case} must fail"
        );
    }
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

/// Live, opt in: the real npm, given every pinned flag and only the egress proxy, reaches
/// the registry, knows each flag, and installs no tarball from another host. Runs only with
/// `AN_REV_NODE` and `AN_REV_NPM` naming a Node and an npm; it needs the network.
#[test]
fn live_real_npm_goes_out_only_through_the_proxy() {
    let (Some(node), Some(npm)) = (
        std::env::var_os("AN_REV_NODE"),
        std::env::var_os("AN_REV_NPM"),
    ) else {
        return;
    };
    let npm = Npm {
        node: node.into(),
        npm: npm.into(),
    };
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = fs::canonicalize(tmp.path()).expect("canonical").join("run");
    let out = futures::executor::block_on(npm.run(&dir, &["view", "is-number@7.0.0", "version"]))
        .expect("npm view through the proxy");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "7.0.0");
    let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    assert!(
        !stderr.contains("unknown"),
        "npm does not know a pinned flag: {stderr}"
    );
    let other_host = futures::executor::block_on(npm.run(
        &dir,
        &[
            "install",
            "https://registry.yarnpkg.com/is-number/-/is-number-7.0.0.tgz",
        ],
    ));
    assert!(
        other_host.is_err(),
        "a tarball from another host must be refused"
    );
    assert!(!dir.join("node_modules/is-number").exists());
}

#[test]
fn is_global_ip_rejects_loopback_private_link_local_cgnat_and_v4_mapped() {
    use std::net::IpAddr;
    for blocked in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "::ffff:10.0.0.1",
        "::ffff:192.168.1.10",
        "64:ff9b::127.0.0.1",
        "64:ff9b::10.0.0.1",
        "64:ff9b:1::1",
        "64:ff9b:1::127.0.0.1",
        "64:ff9b:1:ffff::1.1.1.1",
        "2002:7f00:0001::",
        "2002:c0a8:0101::",
        "::127.0.0.1",
        "::8.8.8.8",
        "::ffff:0:8.8.8.8",
        "fec0::1",
        "100::1",
        "100:0:0:1::1",
        "2001::1",
        "2001:2::1",
        "2001:10::1",
        "2001:20::1",
        "2001:db8::1",
        "3fff::1",
        "5f00::1",
        "192.88.99.1",
    ] {
        let ip: IpAddr = blocked.parse().expect("valid test ip");
        assert!(!is_global_ip(ip), "{ip} must be blocked");
    }
    for allowed in [
        "1.1.1.1",
        "8.8.8.8",
        "104.16.0.35",
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
        "64:ff9b::1.1.1.1",
    ] {
        let ip: IpAddr = allowed.parse().expect("valid global ip");
        assert!(is_global_ip(ip), "{ip} should be permitted");
    }
}

#[test]
fn install_window_rejects_userinfo_and_non_443_ports() {
    futures::executor::block_on(async {
        let (client, count) = upstream(|_| ok("ok"));
        let client = client.open([CDN.to_owned()]);
        for bad in [
            "https://user:pass@cdn.agentclientprotocol.com/registry.json",
            "https://user@cdn.agentclientprotocol.com/registry.json",
            "https://cdn.agentclientprotocol.com:8443/registry.json",
            "https://cdn.agentclientprotocol.com:80/registry.json",
        ] {
            let err = body(&client, bad).await.expect_err("must be blocked");
            assert!(err.to_string().contains("bloqueado"), "{bad}: {err}");
        }
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // Port 443 explicitly or by default stays allowed.
        assert_eq!(
            body(
                &client,
                "https://cdn.agentclientprotocol.com:443/registry.json"
            )
            .await
            .expect("explicit 443 allowed"),
            "ok"
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
    });
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    /// Guards `install::is_global_ip` (`cccc` cog=11): every non-global IPv4 class (unspecified,
    /// loopback, RFC1918, link-local, CGNAT `100.64.0.0/10`, 192.0.0.0/24, benchmark `198.18/15`,
    /// multicast/reserved `>=224`) is blocked, and IPv4-mapped IPv6 addresses obey the exact
    /// same decision as their underlying IPv4 address.
    #[test]
    fn is_global_ip_matches_rfc_classification_and_v4_mapped_equivalence(a: u8, b: u8, c: u8, d: u8) {
        let v4 = Ipv4Addr::new(a, b, c, d);
        let mapped_v6 = v4.to_ipv6_mapped();
        prop_assert_eq!(
            is_global_ip(IpAddr::V6(mapped_v6)),
            is_global_ip(IpAddr::V4(v4)),
            "v4-mapped address must never bypass v4 SSRF check for {}",
            v4
        );
        let nat64 = Ipv6Addr::new(
            0x0064,
            0xff9b,
            0,
            0,
            0,
            0,
            u16::from_be_bytes([a, b]),
            u16::from_be_bytes([c, d]),
        );
        prop_assert_eq!(
            is_global_ip(IpAddr::V6(nat64)),
            is_global_ip(IpAddr::V4(v4)),
            "NAT64 64:ff9b::/96 address must match IPv4 decision for {}",
            v4
        );
        let six_to_four = Ipv6Addr::new(
            0x2002,
            u16::from_be_bytes([a, b]),
            u16::from_be_bytes([c, d]),
            0,
            0,
            0,
            0,
            1,
        );
        prop_assert_eq!(
            is_global_ip(IpAddr::V6(six_to_four)),
            is_global_ip(IpAddr::V4(v4)),
            "6to4 2002::/16 address must match IPv4 decision for {}",
            v4
        );
        let expected_blocked = a == 0
            || a == 10
            || (a == 100 && (64..=127).contains(&b))
            || a == 127
            || (a == 169 && b == 254)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && b == 0 && c == 0)
            || (a == 192 && b == 0 && c == 2)
            || (a == 192 && b == 88 && c == 99)
            || (a == 192 && b == 168)
            || (a == 198 && (b == 18 || b == 19))
            || (a == 198 && b == 51 && c == 100)
            || (a == 203 && b == 0 && c == 113)
            || a >= 224;
        if expected_blocked {
            prop_assert!(!is_global_ip(IpAddr::V4(v4)), "{} must be blocked", v4);
        }
    }

    /// Guards `install::is_global_ip` for non-global IPv6 prefixes outside `2000::/3`,
    /// special-purpose `2001::/23`, documentation (`2001:db8::/32`, `3fff::/20`), and RFC 8215.
    #[test]
    fn is_global_ip_blocks_non_global_ipv6_blocks(s0: u16, s1: u16, tail: u16) {
        let v6 = Ipv6Addr::new(s0, s1, 0, 0, 0, 0, 0, tail);
        let outside_global_unicast = (s0 & 0xe000) != 0x2000;
        let special_2001 = s0 == 0x2001 && s1 < 0x0200;
        let doc_3849 = s0 == 0x2001 && s1 == 0x0db8;
        let doc_9637 = s0 == 0x3fff && s1 < 0x1000;
        if s0 != 0x2002 && (outside_global_unicast || special_2001 || doc_3849 || doc_9637) {
            prop_assert!(!is_global_ip(IpAddr::V6(v6)), "{} must be blocked", v6);
        }
        let local_use_nat64 = Ipv6Addr::new(0x0064, 0xff9b, 0x0001, s0, s1, 0, 0, tail);
        prop_assert!(
            !is_global_ip(IpAddr::V6(local_use_nat64)),
            "RFC 8215 local-use IPv6 {local_use_nat64} must be blocked"
        );
    }
}
