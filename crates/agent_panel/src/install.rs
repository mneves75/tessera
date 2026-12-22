//! Installs (KTD7): the user starts each one, and while it runs the network reaches only the
//! hosts that install needs, over HTTPS, every redirect hop checked. The registry index comes
//! through an [`InstallWindow`]; npm, a subprocess, goes out through an [`EgressProxy`] that
//! tunnels only to the npm registry's host. Every agent is installed from its registry npm
//! entry with `npm install --save-exact --ignore-scripts` on the login shell's Node, so the
//! version is pinned, npm's lockfile checks each tarball's integrity, and no package code runs
//! during the install. None of the user's npm setup applies (see [`Npm::run`]). The registry's
//! binary entries are not used: their downloads redirect to hosts the entry does not name.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, Read as _, Write as _};
use std::net::{
    IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs as _,
};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::bufread::MultiGzDecoder;
use futures::AsyncReadExt as _;
use futures::future::BoxFuture;
use http_client::http::{HeaderValue, StatusCode, header};
use http_client::{
    AsyncBody, HttpClient, HttpRequestExt as _, RedirectPolicy, Request, Response, Url,
};
use serde::{Deserialize, Serialize};

/// The ACP registry's index.
pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// The npm registry every npm run is pinned to; its tarballs come from the same host.
pub const NPM_REGISTRY: &str = "https://registry.npmjs.org/";

/// Days a release must be public before npm installs it (npm's `min-release-age`).
pub const MIN_RELEASE_AGE_DAYS: u32 = 7;

/// Redirects followed per request, each to an allowed host.
const MAX_REDIRECTS: usize = 5;

/// Maximum registry response size, both on the wire and after decompression.
const MAX_REGISTRY_BYTES: usize = 4 * 1024 * 1024;

/// Hands out [`InstallWindow`]s over one upstream client. It sends nothing itself.
pub struct ScopedHttpClient {
    inner: Arc<dyn HttpClient>,
}

/// An [`HttpClient`] that refuses everything except HTTPS to its own hosts. Redirects are
/// followed here, one hop at a time, so each hop's host is checked too. Each install opens
/// its own, so one install never widens or closes another's; dropping it closes its hosts.
pub struct InstallWindow {
    inner: Arc<dyn HttpClient>,
    hosts: Arc<BTreeSet<String>>,
}

impl ScopedHttpClient {
    pub fn new(inner: Arc<dyn HttpClient>) -> Arc<Self> {
        Arc::new(Self { inner })
    }

    /// A window open to `hosts` alone.
    pub fn open(&self, hosts: impl IntoIterator<Item = String>) -> InstallWindow {
        InstallWindow {
            inner: self.inner.clone(),
            hosts: Arc::new(hosts.into_iter().collect()),
        }
    }
}

fn check(hosts: &BTreeSet<String>, url: &Url) -> Result<()> {
    match url.host_str() {
        Some(host)
            if url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.port_or_known_default() == Some(443)
                && hosts.contains(&host.to_ascii_lowercase()) =>
        {
            Ok(())
        }
        _ => bail!("acesso bloqueado: {}", url.origin().ascii_serialization()),
    }
}

/// Marker attached to a response that crossed at least one HTTP redirect hop.
#[derive(Clone, Copy, Debug)]
struct Redirected;

impl HttpClient for InstallWindow {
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
            check(&hosts, &url)?;
            parts.extensions.insert(RedirectPolicy::NoFollow);
            let accept_encoding = parts.headers.get(header::ACCEPT_ENCODING).cloned();
            let mut response = inner.send(Request::from_parts(parts, body)).await?;
            let mut hops = 0;
            while response.status().is_redirection()
                && response.status() != StatusCode::NOT_MODIFIED
            {
                if hops == MAX_REDIRECTS {
                    bail!("redirecionamentos demais");
                }
                hops += 1;
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .context("redirecionamento sem destino")?;
                url = url.join(location)?;
                check(&hosts, &url)?;
                // Build a fresh redirect request with Accept-Encoding only so conditional
                // validators (If-None-Match / If-Modified-Since) never cross redirect hops.
                let next = Request::get(url.as_str())
                    .when_some(accept_encoding.clone(), |request, value| {
                        request.header(header::ACCEPT_ENCODING, value)
                    })
                    .extension(RedirectPolicy::NoFollow)
                    .body(AsyncBody::empty())?;
                response = inner.send(next).await?;
            }
            if hops > 0 {
                response.extensions_mut().insert(Redirected);
            }
            Ok(response)
        })
    }
}

/// A CONNECT proxy on 127.0.0.1 for one npm run: it tunnels only `CONNECT <host>:443` to one
/// of its hosts, so every connection npm opens, each redirect hop included, is checked as an
/// [`InstallWindow`] checks its requests. Plain-HTTP proxying is refused, and so is a
/// connection past [`MAX_TUNNELS`]. Dropping it stops it and closes every tunnel it holds.
pub struct EgressProxy {
    addr: SocketAddr,
    token: String,
    open: Arc<Mutex<Open>>,
    accept: Option<JoinHandle<()>>,
}

/// Lifecycle of [`EgressProxy`]'s accept loop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ProxyPhase {
    #[default]
    Running,
    Stopping,
    Stopped,
}

/// The connections a proxy holds, each with its sockets (the client's, then the upstream's).
#[derive(Default)]
struct Open {
    phase: ProxyPhase,
    next: u64,
    sockets: HashMap<u64, Vec<TcpStream>>,
    /// Every accepted connection, tunnelled or still reading its request.
    live: usize,
}

struct AcceptGuard {
    open: Arc<Mutex<Open>>,
}

impl Drop for AcceptGuard {
    fn drop(&mut self) {
        lock(&self.open).phase = ProxyPhase::Stopped;
    }
}

fn lock(open: &Mutex<Open>) -> MutexGuard<'_, Open> {
    open.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The most a client may send before its request line and headers end.
const HEAD_LIMIT: usize = 8 * 1024;
const PROXY_TIMEOUT: Duration = Duration::from_secs(15);

/// The most connections a proxy holds open at once; npm is told to open no more.
pub const MAX_TUNNELS: usize = 16;

/// Every connection, tunnelled or still reading its request. npm opens at most [`MAX_TUNNELS`];
/// the rest is headroom for a request being read, so an unauthenticated local client cannot
/// starve the run of file descriptors.
const MAX_CONNECTIONS: usize = 32;

/// Opens the upstream connection for a tunnel to `host`.
pub(crate) type Connect = Arc<dyn Fn(&str) -> Option<TcpStream> + Send + Sync>;

/// Whether `ip` is globally routable under IANA Special-Purpose IP Registries (rejects loopback,
/// private, link-local, CGNAT, 6to4 relay, ULA, documentation, benchmarking, discard-only, Teredo,
/// ORCHID, SRv6, non-unicast, and embedded non-global IPv4/NAT64 addresses to prevent SSRF/DNS
/// rebinding through the install proxy).
pub fn is_global_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(a == 0
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99)
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_global_ip(IpAddr::V4(mapped));
            }
            let s = v6.segments();
            // NAT64 well-known prefix (64:ff9b::/96) embeds the IPv4 target in s[6..=7].
            if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
                let embedded = Ipv4Addr::from(((u32::from(s[6])) << 16) | u32::from(s[7]));
                return is_global_ip(IpAddr::V4(embedded));
            }
            // 6to4 (2002::/16) embeds the IPv4 target in s[1..=2].
            if s[0] == 0x2002 {
                let embedded = Ipv4Addr::from(((u32::from(s[1])) << 16) | u32::from(s[2]));
                return is_global_ip(IpAddr::V4(embedded));
            }
            // Default-deny anything outside IANA Global Unicast (2000::/3), rejecting ::/96, ::ffff:0:0:0/96,
            // 64:ff9b:1::/48, discard 100::/64, 5f00::/16 SRv6, ULA fc00::/7, fe80::/10, fec0::/10, ff00::/8.
            if (s[0] & 0xe000) != 0x2000 {
                return false;
            }
            // Within 2000::/3, deny non-global IANA special-purpose allocations:
            // 2001::/23 (Teredo, benchmarking 2001:2::/48, ORCHIDv1/v2), 2001:db8::/32, and 3fff::/20 (docs).
            let is_2001_special = s[0] == 0x2001 && s[1] < 0x0200;
            let is_doc_3849 = s[0] == 0x2001 && s[1] == 0x0db8;
            let is_doc_9637 = s[0] == 0x3fff && s[1] < 0x1000;
            !(is_2001_special || is_doc_3849 || is_doc_9637)
        }
    }
}

/// `host` on port 443, the first of its globally routable addresses that answers.
fn poll_listener_readable(listener: &TcpListener, timeout_ms: i32) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd as _;
        let mut pfd = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` points to one initialized stack `pollfd` holding `listener`'s open fd.
        unsafe { libc::poll(&mut pfd, 1, timeout_ms) > 0 && (pfd.revents & libc::POLLIN) != 0 }
    }
    #[cfg(not(unix))]
    {
        std::thread::sleep(Duration::from_millis(
            u64::try_from(timeout_ms).unwrap_or(100),
        ));
        let _ = listener;
        true
    }
}

fn connect_443(host: &str) -> Option<TcpStream> {
    (host, 443)
        .to_socket_addrs()
        .ok()?
        .filter(|addr| is_global_ip(addr.ip()))
        .find_map(|addr| TcpStream::connect_timeout(&addr, PROXY_TIMEOUT).ok())
}

impl EgressProxy {
    pub fn start(hosts: impl IntoIterator<Item = String>) -> io::Result<Self> {
        Self::start_with(hosts, Arc::new(connect_443))
    }

    /// [`Self::start`] with the upstream connection made by `connect`.
    pub(crate) fn start_with(
        hosts: impl IntoIterator<Item = String>,
        connect: Connect,
    ) -> io::Result<Self> {
        let hosts: Arc<BTreeSet<String>> = Arc::new(
            hosts
                .into_iter()
                .map(|host| host.to_ascii_lowercase())
                .collect(),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        // A local process can reach any loopback port; only the npm run this URL is given to
        // holds the token, so no other user's process can open a tunnel through it.
        let token = random_token()?;
        let expected: Arc<str> = Arc::from(format!(
            "Basic {}",
            STANDARD.encode(format!("tessera:{token}"))
        ));
        let open = Arc::new(Mutex::new(Open::default()));
        let accept = std::thread::Builder::new()
            .name("npm-egress".into())
            .spawn({
                let open = open.clone();
                move || {
                    let _stopped = AcceptGuard { open: open.clone() };
                    let listener = listener;
                    loop {
                        if lock(&open).phase != ProxyPhase::Running {
                            break;
                        }
                        if !poll_listener_readable(&listener, 100) {
                            continue;
                        }
                        let mut client = match listener.accept() {
                            Ok((stream, _)) => stream,
                            Err(err)
                                if matches!(
                                    err.kind(),
                                    io::ErrorKind::WouldBlock
                                        | io::ErrorKind::Interrupted
                                        | io::ErrorKind::ConnectionAborted
                                        | io::ErrorKind::ConnectionReset
                                ) =>
                            {
                                continue;
                            }
                            Err(_) => break,
                        };
                        let _ = client.set_nonblocking(false);
                        let mut held = lock(&open);
                        if held.phase != ProxyPhase::Running {
                            break;
                        }
                        if held.live >= MAX_CONNECTIONS {
                            drop(held);
                            let _ = client.set_write_timeout(Some(PROXY_TIMEOUT));
                            let _ = client.write_all(
                                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
                            );
                            continue;
                        }
                        held.live += 1;
                        let id = held.next;
                        held.next += 1;
                        drop(held);
                        let (hosts, connect, open, expected) = (
                            hosts.clone(),
                            connect.clone(),
                            open.clone(),
                            expected.clone(),
                        );
                        std::thread::spawn(move || {
                            tunnel(client, &hosts, &*connect, &open, id, &expected);
                            let mut held = lock(&open);
                            held.sockets.remove(&id);
                            held.live -= 1;
                        });
                    }
                }
            })?;
        Ok(Self {
            addr,
            token,
            open,
            accept: Some(accept),
        })
    }

    /// The proxy's URL with its token, for npm's `--https-proxy` and `--proxy` settings.
    pub fn url(&self) -> String {
        format!("http://tessera:{}@{}", self.token, self.addr)
    }

    /// The address npm's request must reach.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The `Proxy-Authorization` header npm sends for [`Self::url`].
    pub fn authorization(&self) -> String {
        format!(
            "Basic {}",
            STANDARD.encode(format!("tessera:{}", self.token))
        )
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        {
            let mut held = lock(&self.open);
            if held.phase == ProxyPhase::Running {
                held.phase = ProxyPhase::Stopping;
            }
            for socket in held.sockets.values().flatten() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
        // Wake the accept loop and unconditionally join so listener drops before `drop` returns.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

/// The host a proxy request may reach: `CONNECT <host>:443 HTTP/1.x` with `host` one of
/// `hosts` (already lowercase), and never an IP literal or `localhost`.
pub fn connect_target(head: &str, hosts: &BTreeSet<String>) -> Option<String> {
    let line = head.lines().next()?;
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "CONNECT" || !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return None;
    }
    let (host, port) = target.rsplit_once(':')?;
    let host = host.to_ascii_lowercase();
    let literal = host.starts_with('[') || host.parse::<IpAddr>().is_ok();
    (port == "443" && !literal && host != "localhost" && hosts.contains(&host)).then_some(host)
}

pub(crate) fn read_head(client: &mut TcpStream, within: Duration) -> Option<String> {
    // One deadline for the whole request, not one per read: a client that trickles a byte inside
    // each 15 s window must not hold a connection (and, authenticated, a tunnel slot) for hours.
    let deadline = Instant::now() + within;
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") {
        let left = deadline.checked_duration_since(Instant::now())?;
        client.set_read_timeout(Some(left)).ok()?;
        if head.len() == HEAD_LIMIT || client.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

/// Serves one connection, `id` in `open`; its upstream socket joins `open` so a drop closes it.
fn tunnel(
    mut client: TcpStream,
    hosts: &BTreeSet<String>,
    connect: &(dyn Fn(&str) -> Option<TcpStream> + Send + Sync),
    open: &Mutex<Open>,
    id: u64,
    expected: &str,
) {
    let _ = client.set_read_timeout(Some(PROXY_TIMEOUT));
    let Some(head) = read_head(&mut client, PROXY_TIMEOUT) else {
        return;
    };
    if !authorized(&head, expected) {
        refuse(&mut client, "407 Proxy Authentication Required");
        return;
    }
    let Some(host) = connect_target(&head, hosts) else {
        refuse(&mut client, "403 Forbidden");
        return;
    };
    // The slot is taken only after the request is authenticated and names an allowed host, so a
    // local client that never gets either cannot exhaust what npm needs.
    {
        let mut held = lock(open);
        if held.phase != ProxyPhase::Running {
            return;
        }
        if held.sockets.len() >= MAX_TUNNELS {
            drop(held);
            refuse(&mut client, "503 Service Unavailable");
            return;
        }
        let Ok(socket) = client.try_clone() else {
            return;
        };
        held.sockets.insert(id, vec![socket]);
    }
    let Some(mut upstream) = connect(&host) else {
        refuse(&mut client, "502 Bad Gateway");
        return;
    };
    {
        let mut held = lock(open);
        let Ok(socket) = upstream.try_clone() else {
            return;
        };
        if held.phase != ProxyPhase::Running {
            return;
        }
        held.sockets.entry(id).or_default().push(socket);
    }
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .is_err()
        || client.set_read_timeout(None).is_err()
    {
        return;
    }
    let (Ok(mut from_client), Ok(mut to_upstream)) = (client.try_clone(), upstream.try_clone())
    else {
        return;
    };
    let outgoing = std::thread::spawn(move || {
        let _ = io::copy(&mut from_client, &mut to_upstream);
        let _ = to_upstream.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut upstream, &mut client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = outgoing.join();
}

/// The status line and headers of a refusal, written without waiting on a client that stopped
/// reading.
fn refuse(client: &mut TcpStream, status: &str) {
    let _ = client.set_write_timeout(Some(PROXY_TIMEOUT));
    let response = if status.starts_with("407") {
        format!(
            "HTTP/1.1 {status}\r\nProxy-Authenticate: Basic realm=\"tessera\"\r\nContent-Length: 0\r\n\r\n"
        )
    } else {
        format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n")
    };
    let _ = client.write_all(response.as_bytes());
}

/// Whether `head` carries the proxy's own `Proxy-Authorization` header.
fn authorized(head: &str, expected: &str) -> bool {
    head.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("proxy-authorization")
                && constant_time_eq(value.trim().as_bytes(), expected.as_bytes())
        })
    })
}

/// Compares two secrets without returning early on the first different byte.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// A 128-bit token from the system's random device, as lowercase hex.
fn random_token() -> io::Result<String> {
    use std::io::Read as _;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The login shell's Node and npm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Npm {
    pub node: PathBuf,
    pub npm: PathBuf,
}

/// The folder in an npm run's `dir` that holds its blank configs, cache and home.
const NPM_STATE: &str = ".npm-run";

impl Npm {
    /// Runs `npm <args>` in `dir` (created if missing) with none of the user's npm setup: the
    /// environment is only `PATH` (Node's folder, then the system's) and `HOME`, a private
    /// folder, so no `npm_config_*` or proxy variable reaches it; the user and global configs
    /// are blank files, and the registry, cache, proxy, git and scripts are set on the command
    /// line. Its only way out is an [`EgressProxy`] open to the registry's host, alive for this
    /// run alone. The private folder is removed after.
    pub async fn run(&self, dir: &Path, args: &[&str]) -> Result<Output> {
        std::fs::create_dir_all(dir)?;
        let manifest = dir.join("package.json");
        if !manifest.exists() {
            std::fs::write(&manifest, "{\"private\":true}\n")?;
        }
        if std::fs::symlink_metadata(dir.join(".npmrc")).is_ok() {
            bail!("{} tem um .npmrc", dir.display());
        }
        let state = dir.join(NPM_STATE);
        if std::fs::symlink_metadata(&state).is_ok() {
            std::fs::remove_dir_all(&state)?;
        }
        std::fs::create_dir_all(state.join("home"))?;
        // Two files: npm refuses to load one file as both the user and the global config.
        let blank = [state.join("npmrc-user"), state.join("npmrc-global")];
        for config in &blank {
            std::fs::write(config, "")?;
        }
        let output = self.run_in(dir, &state, &blank, args).await;
        let removed = std::fs::remove_dir_all(&state);
        let output = output?;
        removed?;
        Ok(output)
    }

    async fn run_in(
        &self,
        dir: &Path,
        state: &Path,
        [user, global]: &[PathBuf; 2],
        args: &[&str],
    ) -> Result<Output> {
        let registry = Url::parse(NPM_REGISTRY)?;
        let proxy = EgressProxy::start(registry.host_str().map(str::to_owned))?;
        let node_dir = self.node.parent().context("Node sem pasta")?;
        let path = std::env::join_paths([node_dir, Path::new("/usr/bin"), Path::new("/bin")])?;
        let flag = |name: &str, value: &Path| format!("--{name}={}", value.display());
        let output = util::command::new_command(&self.npm)
            .args(args)
            .arg(flag("prefix", dir))
            .arg(format!("--registry={NPM_REGISTRY}"))
            .arg(flag("userconfig", user))
            .arg(flag("globalconfig", global))
            .arg(flag("cache", &state.join("cache")))
            .arg("--noproxy=")
            .arg(format!("--maxsockets={MAX_TUNNELS}"))
            .arg(flag("git", &state.join("no-git")))
            .args([
                "--allow-git=none",
                "--allow-remote=none",
                "--ignore-scripts",
            ])
            .arg(format!("--min-release-age={MIN_RELEASE_AGE_DAYS}"))
            .args(["--no-audit", "--no-fund", "--no-update-notifier"])
            .env_clear()
            .env("PATH", path)
            .env("HOME", state.join("home"))
            // npm reads these from its environment, which another local user cannot read; the
            // token in the URL must not show up in the process's argument list.
            .env("npm_config_https_proxy", proxy.url())
            .env("npm_config_proxy", proxy.url())
            .env("npm_config_noproxy", "")
            .current_dir(dir)
            .stdin(util::command::Stdio::null())
            .output()
            .await?;
        drop(proxy);
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            // npm's first line names the error; its last ones hold paths long enough to push
            // that line out of the tail.
            let code = stderr
                .lines()
                .find_map(|line| line.split_once(" code "))
                .map(|(_, code)| format!(", {}", code.trim()))
                .unwrap_or_default();
            let tail: String = stderr
                .chars()
                .rev()
                .take(600)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            bail!(
                "npm {} falhou ({}{code:.0}): {}",
                args.first().unwrap_or(&""),
                output.status,
                tail.trim()
            );
        }
        Ok(output)
    }
}

/// A registry agent installable through npm, at the exact version the registry pins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmAgent {
    pub id: String,
    pub name: String,
    /// The npm package name, without the version.
    pub package: String,
    pub version: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Persisted conditional-request cache entry for [`fetch_registry_cached`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryCacheEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    pub agents: Vec<NpmAgent>,
}

/// Outcome of a conditional registry fetch (`200 OK` or `304 Not Modified`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryFetch {
    pub agents: Vec<NpmAgent>,
    pub cache: RegistryCacheEntry,
    pub not_modified: bool,
    pub wire_bytes: usize,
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

const MAX_VALIDATOR_BYTES: usize = 512;

fn sanitize_http_validator(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_VALIDATOR_BYTES
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_control())
    {
        return None;
    }
    HeaderValue::from_str(trimmed).ok()?;
    Some(trimmed.to_owned())
}

fn header_validator(response: &Response<AsyncBody>, name: header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_http_validator)
}

fn has_valid_agents(entry: &RegistryCacheEntry) -> bool {
    !entry.agents.is_empty()
        && entry.agents.iter().all(|agent| {
            !agent.id.is_empty()
                && !agent.name.is_empty()
                && is_package_name(&agent.package)
                && is_exact_version(&agent.version)
        })
}

fn has_valid_optional_validators(entry: &RegistryCacheEntry) -> bool {
    entry
        .etag
        .as_deref()
        .is_none_or(|v| sanitize_http_validator(v).is_some())
        && entry
            .last_modified
            .as_deref()
            .is_none_or(|v| sanitize_http_validator(v).is_some())
}

fn has_valid_validator(entry: &RegistryCacheEntry) -> bool {
    entry
        .etag
        .as_deref()
        .and_then(sanitize_http_validator)
        .is_some()
        || entry
            .last_modified
            .as_deref()
            .and_then(sanitize_http_validator)
            .is_some()
}

/// Loads and validates a cached ACP registry index from disk (refusing symlinks and oversized or
/// tampered entries).
pub fn load_registry_cache(path: &Path) -> Option<RegistryCacheEntry> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let (bytes, _) = safe_save::read_bound_at_most(path, MAX_REGISTRY_BYTES as u64).ok()?;
    let mut entry: RegistryCacheEntry = serde_json::from_slice(&bytes).ok()?;
    entry.etag = entry.etag.as_deref().and_then(sanitize_http_validator);
    entry.last_modified = entry
        .last_modified
        .as_deref()
        .and_then(sanitize_http_validator);
    (has_valid_agents(&entry) && has_valid_validator(&entry)).then_some(entry)
}

/// Atomically persists a validated ACP registry cache entry to `path` via `safe_save`.
pub fn save_registry_cache(path: &Path, entry: &RegistryCacheEntry) -> Result<()> {
    if !has_valid_agents(entry) || !has_valid_optional_validators(entry) {
        bail!("cache do registro inválido");
    }
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        bail!("caminho do cache do registro não pode ser um atalho simbólico");
    }
    let bytes = serde_json::to_vec(entry)?;
    if bytes.len() > MAX_REGISTRY_BYTES {
        bail!("cache do registro excede o limite de tamanho");
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let binding = safe_save::FileBinding::destination(path)?;
    safe_save::write_atomically(path, &bytes, &binding)?;
    Ok(())
}

/// Fetches the registry with bounded gzip and optional conditional HTTP validators (`ETag` /
/// `Last-Modified`), returning 0 body bytes on `304 Not Modified`.
pub async fn fetch_registry_cached(
    client: &ScopedHttpClient,
    cached: Option<&RegistryCacheEntry>,
) -> Result<RegistryFetch> {
    let url = Url::parse(REGISTRY_URL)?;
    let window = client.open(url.host_str().map(str::to_owned));
    let valid_cache = cached.filter(|entry| has_valid_agents(entry) && has_valid_validator(entry));
    let etag = valid_cache
        .and_then(|entry| entry.etag.as_deref())
        .and_then(sanitize_http_validator);
    let last_modified = valid_cache
        .and_then(|entry| entry.last_modified.as_deref())
        .and_then(sanitize_http_validator);
    let has_validators = etag.is_some() || last_modified.is_some();

    let request = Request::get(REGISTRY_URL)
        .header(header::ACCEPT_ENCODING, "gzip")
        .when_some(etag.as_deref(), |request, value| {
            request.header(header::IF_NONE_MATCH, value)
        })
        .when_some(last_modified.as_deref(), |request, value| {
            request.header(header::IF_MODIFIED_SINCE, value)
        })
        .body(AsyncBody::empty())?;
    let mut response = window
        .send(request)
        .await
        .context("o registro não respondeu")?;

    if response.status() == StatusCode::NOT_MODIFIED {
        let Some(entry) = valid_cache else {
            bail!("o registro respondeu 304 sem cache válido");
        };
        if !has_validators || response.extensions().get::<Redirected>().is_some() {
            bail!("o registro respondeu 304 após redirecionamento sem validadores");
        }
        let next_etag = header_validator(&response, header::ETAG).or(etag);
        let next_last_modified =
            header_validator(&response, header::LAST_MODIFIED).or(last_modified);
        return Ok(RegistryFetch {
            agents: entry.agents.clone(),
            cache: RegistryCacheEntry {
                etag: next_etag,
                last_modified: next_last_modified,
                agents: entry.agents.clone(),
            },
            not_modified: true,
            wire_bytes: 0,
        });
    }

    if !response.status().is_success() {
        bail!("o registro respondeu {}", response.status());
    }
    let was_redirected = response.extensions().get::<Redirected>().is_some();
    let next_etag = (!was_redirected)
        .then(|| header_validator(&response, header::ETAG))
        .flatten();
    let next_last_modified = (!was_redirected)
        .then(|| header_validator(&response, header::LAST_MODIFIED))
        .flatten();

    let mut encodings = response.headers().get_all(header::CONTENT_ENCODING).iter();
    let gzip = match (
        encodings.next().map(HeaderValue::as_bytes),
        encodings.next(),
    ) {
        (None, _) => false,
        (Some(encoding), None) if encoding.eq_ignore_ascii_case(b"identity") => false,
        (Some(encoding), None) if encoding.eq_ignore_ascii_case(b"gzip") => true,
        _ => bail!("codificação da resposta do registro não suportada"),
    };
    let read_limit = (MAX_REGISTRY_BYTES + 1) as u64;
    let mut body = Vec::new();
    response
        .body_mut()
        .take(read_limit)
        .read_to_end(&mut body)
        .await?;
    if body.len() > MAX_REGISTRY_BYTES {
        bail!("a resposta do registro excede o limite de tamanho");
    }
    let wire_bytes = body.len();
    let agents = if !gzip {
        parse_registry(&body)?
    } else {
        let mut expanded = Vec::new();
        MultiGzDecoder::new(body.as_slice())
            .take(read_limit)
            .read_to_end(&mut expanded)
            .context("resposta gzip do registro inválida")?;
        if expanded.len() > MAX_REGISTRY_BYTES {
            bail!("a resposta descompactada do registro excede o limite de tamanho");
        }
        parse_registry(&expanded)?
    };
    Ok(RegistryFetch {
        cache: RegistryCacheEntry {
            etag: next_etag,
            last_modified: next_last_modified,
            agents: agents.clone(),
        },
        agents,
        not_modified: false,
        wire_bytes,
    })
}

/// Fetches the registry, with only its CDN open for the fetch.
pub async fn fetch_registry(client: &ScopedHttpClient) -> Result<Vec<NpmAgent>> {
    Ok(fetch_registry_cached(client, None).await?.agents)
}

/// An installed agent: run `script` with `node`, then `args`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub node: PathBuf,
    pub script: PathBuf,
    pub args: Vec<String>,
}

/// Installs `agent` into `dir` (one folder per agent and version) through `npm`, and checks
/// that the installed package is exactly the pinned version.
pub async fn install(npm: &Npm, dir: &Path, agent: &NpmAgent) -> Result<Installed> {
    let spec = format!("{}@{}", agent.package, agent.version);
    npm.run(dir, &["install", &spec, "--save-exact"]).await?;
    let installed = resolve(dir, agent)?;
    Ok(Installed {
        node: npm.node.clone(),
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
