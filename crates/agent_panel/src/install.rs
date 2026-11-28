//! Installs (KTD7): the user starts each one, and while it runs HTTP may reach only the
//! registry CDN. Every agent is installed from its registry npm entry with
//! `npm install --save-exact --ignore-scripts` on the login shell's Node, so the version is
//! pinned, npm's lockfile checks each tarball's integrity, and no package code runs during
//! the install. The registry's binary entries are not used: their downloads redirect to hosts
//! the entry does not name.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow, bail};
use futures::AsyncReadExt as _;
use futures::future::BoxFuture;
use http_client::http::{HeaderValue, header};
use http_client::{AsyncBody, HttpClient, RedirectPolicy, Request, Response, Url};
use node_runtime::NodeRuntime;

/// The ACP registry's index.
pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// Redirects followed per request, each to an allowed host.
const MAX_REDIRECTS: usize = 5;

/// An [`HttpClient`] that refuses everything except HTTPS to the hosts of an open
/// [`InstallWindow`]. Redirects are followed here, one hop at a time, so each hop's host is
/// checked too.
pub struct ScopedHttpClient {
    inner: Arc<dyn HttpClient>,
    hosts: Arc<Mutex<BTreeSet<String>>>,
}

/// While alive, its hosts are allowed; dropping it closes them again.
pub struct InstallWindow {
    hosts: Arc<Mutex<BTreeSet<String>>>,
}

impl Drop for InstallWindow {
    fn drop(&mut self) {
        self.hosts.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl ScopedHttpClient {
    pub fn new(inner: Arc<dyn HttpClient>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            hosts: Arc::default(),
        })
    }

    /// Opens `hosts` until the window drops. A second open replaces the first's hosts.
    pub fn open(&self, hosts: impl IntoIterator<Item = String>) -> InstallWindow {
        *self.hosts.lock().unwrap_or_else(|e| e.into_inner()) = hosts.into_iter().collect();
        InstallWindow {
            hosts: self.hosts.clone(),
        }
    }

    fn check(hosts: &Mutex<BTreeSet<String>>, url: &Url) -> Result<()> {
        let allowed = hosts.lock().unwrap_or_else(|e| e.into_inner());
        match url.host_str() {
            Some(host) if url.scheme() == "https" && allowed.contains(host) => Ok(()),
            _ => bail!("acesso bloqueado: {}", url.origin().ascii_serialization()),
        }
    }
}

impl HttpClient for ScopedHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        self.inner.user_agent()
    }

    fn proxy(&self) -> Option<&Url> {
        self.inner.proxy()
    }

    fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, Result<Response<AsyncBody>>> {
        let inner = self.inner.clone();
        let hosts = self.hosts.clone();
        Box::pin(async move {
            let (mut parts, body) = req.into_parts();
            let mut url = Url::parse(&parts.uri.to_string())?;
            Self::check(&hosts, &url)?;
            parts.extensions.insert(RedirectPolicy::NoFollow);
            let mut response = inner.send(Request::from_parts(parts, body)).await?;
            for _ in 0..MAX_REDIRECTS {
                if !response.status().is_redirection() {
                    return Ok(response);
                }
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .context("redirecionamento sem destino")?;
                url = url.join(location)?;
                Self::check(&hosts, &url)?;
                let next = Request::get(url.as_str())
                    .extension(RedirectPolicy::NoFollow)
                    .body(AsyncBody::empty())?;
                response = inner.send(next).await?;
            }
            bail!("redirecionamentos demais")
        })
    }
}

/// A registry agent installable through npm, at the exact version the registry pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmAgent {
    pub id: String,
    pub name: String,
    /// The npm package name, without the version.
    pub package: String,
    pub version: String,
    pub args: Vec<String>,
}

/// An exact semver version, `1.2.3` or `1.2.3-rc.1`: never a range or a tag.
pub fn is_exact_version(v: &str) -> bool {
    let (core, pre) = v.split_once('-').unwrap_or((v, ""));
    let parts: Vec<_> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && pre
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// A lowercase npm name, optionally `@scope/`, with no path tricks.
fn is_package_name(name: &str) -> bool {
    let bare = match name.strip_prefix('@') {
        Some(scoped) => match scoped.split_once('/') {
            Some((scope, rest)) if !scope.is_empty() => {
                if !valid_segment(scope) {
                    return false;
                }
                rest
            }
            _ => return false,
        },
        None => name,
    };
    valid_segment(bare)
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '-', '_'])
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}

/// The registry's npm agents. An entry whose package is not `name@exact-version` is left out.
pub fn parse_registry(bytes: &[u8]) -> Result<Vec<NpmAgent>> {
    let index: serde_json::Value = serde_json::from_slice(bytes).context("registro inválido")?;
    let agents = index
        .get("agents")
        .and_then(|a| a.as_array())
        .context("registro sem agentes")?;
    let mut found = Vec::new();
    for agent in agents {
        let text = |key: &str| agent.get(key).and_then(|v| v.as_str());
        let (Some(id), Some(name)) = (text("id"), text("name")) else {
            continue;
        };
        let Some(npx) = agent.pointer("/distribution/npx") else {
            continue;
        };
        let Some(spec) = npx.get("package").and_then(|p| p.as_str()) else {
            continue;
        };
        let Some((package, version)) = spec.rsplit_once('@') else {
            continue;
        };
        if !is_package_name(package) || !is_exact_version(version) {
            continue;
        }
        let args = match npx.get("args") {
            None => Vec::new(),
            Some(args) => match args.as_array().and_then(|a| {
                a.iter()
                    .map(|v| v.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            }) {
                Some(args) => args,
                None => continue,
            },
        };
        found.push(NpmAgent {
            id: id.to_owned(),
            name: name.to_owned(),
            package: package.to_owned(),
            version: version.to_owned(),
            args,
        });
    }
    Ok(found)
}

/// Fetches the registry, with only its CDN open for the fetch.
pub async fn fetch_registry(client: &ScopedHttpClient) -> Result<Vec<NpmAgent>> {
    let url = Url::parse(REGISTRY_URL)?;
    let _window = client.open(url.host_str().map(str::to_owned));
    let mut response = client
        .get(REGISTRY_URL, AsyncBody::empty(), true)
        .await
        .context("o registro não respondeu")?;
    if !response.status().is_success() {
        bail!("o registro respondeu {}", response.status());
    }
    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    parse_registry(&body)
}

/// An installed agent: run `script` with `node`, then `args`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub node: PathBuf,
    pub script: PathBuf,
    pub args: Vec<String>,
}

/// Installs `agent` into `dir` (one folder per agent and version) through `node`'s npm, and
/// checks that the installed package is exactly the pinned version.
pub async fn install(node: &NodeRuntime, dir: &Path, agent: &NpmAgent) -> Result<Installed> {
    std::fs::create_dir_all(dir)?;
    let manifest = dir.join("package.json");
    if !manifest.exists() {
        std::fs::write(&manifest, "{\"private\":true}\n")?;
    }
    let spec = format!("{}@{}", agent.package, agent.version);
    let output = node
        .run_npm_subcommand(
            Some(dir),
            "install",
            &[
                &spec,
                "--save-exact",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
            ],
        )
        .await?;
    if !output.status.success() {
        bail!("npm install falhou ({})", output.status);
    }
    let installed = resolve(dir, agent)?;
    Ok(Installed {
        node: node.binary_path().await?,
        ..installed
    })
}

/// The pinned package's entry script inside `dir`, or an error if what is there is not
/// exactly the pinned version.
pub fn resolve(dir: &Path, agent: &NpmAgent) -> Result<Installed> {
    let package_dir = dir.join("node_modules").join(&agent.package);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(package_dir.join("package.json"))?)?;
    let version = manifest.get("version").and_then(|v| v.as_str());
    if version != Some(agent.version.as_str()) {
        bail!(
            "versão instalada {} difere da fixada {}",
            version.unwrap_or("?"),
            agent.version
        );
    }
    let bin = match manifest.get("bin") {
        Some(serde_json::Value::String(bin)) => bin.clone(),
        Some(serde_json::Value::Object(bins)) if bins.len() == 1 => bins
            .values()
            .next()
            .and_then(|b| b.as_str())
            .context("bin inválido")?
            .to_owned(),
        Some(serde_json::Value::Object(bins)) => {
            let short = agent.package.rsplit('/').next().unwrap_or(&agent.package);
            bins.get(short)
                .and_then(|b| b.as_str())
                .with_context(|| format!("{} tem vários bins", agent.package))?
                .to_owned()
        }
        _ => bail!("{} não tem bin", agent.package),
    };
    let script = package_dir.join(&bin);
    let real = std::fs::canonicalize(&script)?;
    if !real.starts_with(std::fs::canonicalize(&package_dir)?) {
        return Err(anyhow!("bin fora do pacote: {bin}"));
    }
    Ok(Installed {
        node: PathBuf::new(),
        script: real,
        args: agent.args.clone(),
    })
}
