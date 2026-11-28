//! What an agent run needs from the machine (KTD6–KTD8): the login shell's environment, the
//! agents installed under the data folder, and their sign-in.
//!
//! An agent is installed only when the user asks (Instalar): the registry comes through
//! [`ScopedHttpClient`], which is open to the registry's CDN for that one request, and the
//! package through the login shell's own npm. Node is never downloaded. Each install lives in
//! `<data>/installs/<registry id>/<version>`, with `installed.json` beside it naming the
//! version and the Node it was installed with.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_panel::install::{self, NpmAgent, ScopedHttpClient};
use agent_panel::sandbox::{AgentHome, AgentId, SandboxError};
use agent_panel::store::RunError;
use anyhow::{Context as _, Result, anyhow, bail};
use gpui::Global;
use node_runtime::{NodeBinaryOptions, NodeRuntime};

pub const AGENTS: [AgentId; 4] = [
    AgentId::Claude,
    AgentId::Codex,
    AgentId::Gemini,
    AgentId::Pi,
];

pub fn name(agent: AgentId) -> &'static str {
    match agent {
        AgentId::Claude => "Claude",
        AgentId::Codex => "Codex",
        AgentId::Gemini => "Gemini",
        AgentId::Pi => "pi",
    }
}

/// The agent's id in the ACP registry.
fn registry_id(agent: AgentId) -> &'static str {
    match agent {
        AgentId::Claude => "claude-acp",
        AgentId::Codex => "codex-acp",
        AgentId::Gemini => "gemini",
        AgentId::Pi => "pi-acp",
    }
}

/// The npm package each agent must come from: the registry picks the version, never the package.
fn package_name(agent: AgentId) -> &'static str {
    match agent {
        AgentId::Claude => "@agentclientprotocol/claude-agent-acp",
        AgentId::Codex => "@agentclientprotocol/codex-acp",
        AgentId::Gemini => "@google/gemini-cli",
        AgentId::Pi => "pi-acp",
    }
}

/// The arguments each agent starts with.
fn package_args(agent: AgentId) -> &'static [&'static str] {
    match agent {
        AgentId::Gemini => &["--acp"],
        AgentId::Claude | AgentId::Codex | AgentId::Pi => &[],
    }
}

/// Refuses `entry` unless it is `agent`'s own package, at an exact version, with its own
/// arguments: the registry and `installed.json` pick only the version.
fn check_pinned(entry: &NpmAgent, agent: AgentId) -> Result<()> {
    if entry.package != package_name(agent) {
        bail!(
            "{} aponta para o pacote {}, não {}",
            name(agent),
            entry.package,
            package_name(agent)
        );
    }
    if entry.args != package_args(agent) {
        bail!(
            "{} pede argumentos inesperados: {:?}",
            name(agent),
            entry.args
        );
    }
    if !install::is_exact_version(&entry.version) {
        bail!("{} pede a versão inválida {:?}", name(agent), entry.version);
    }
    Ok(())
}

/// `agent`'s entry in the registry, refused unless [`check_pinned`] accepts it.
fn registry_entry(registry: Vec<NpmAgent>, agent: AgentId) -> Result<NpmAgent> {
    let entry = registry
        .into_iter()
        .find(|entry| entry.id == registry_id(agent))
        .with_context(|| format!("{} não está no registro de agentes", name(agent)))?;
    check_pinned(&entry, agent)?;
    Ok(entry)
}

/// How one agent starts: `program` with `args`, its files in `agent_dir`, Node's in `node_dir`.
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub agent_dir: PathBuf,
    pub node_dir: PathBuf,
}

pub type Launcher = Rc<dyn Fn(AgentId) -> Result<Launch, RunError>>;

/// The app's agent setup, a global: tests replace `launch` with a stub agent.
pub struct Backend {
    /// The data folder, as a real path.
    pub data: PathBuf,
    /// The user's home, as a real path.
    pub home: PathBuf,
    /// The login shell's environment; [`AgentHome::agent_env`] keeps only the allowed names.
    pub login_env: Vec<(OsString, OsString)>,
    pub launch: Launcher,
    /// `None` where installing is off (tests).
    pub http: Option<Arc<ScopedHttpClient>>,
    /// Agents the app does not install, sign in or start here.
    pub withheld: &'static [AgentId],
}

/// Claude keeps its macOS login in the Keychain, and the sandbox no longer opens the Keychain
/// (see [`agent_panel::sandbox::AgentConfig::keychain_read`]), so the app withholds it there
/// until it gets a login kept outside the Keychain.
pub const WITHHELD: &[AgentId] = if cfg!(target_os = "macos") {
    &[AgentId::Claude]
} else {
    &[]
};

/// Why a withheld agent stays off.
pub const WITHHELD_REASON: &str =
    "Claude fica desligado no macOS: o login dele fica nas Chaves, e o sandbox não abre as Chaves.";

impl Global for Backend {}

impl Backend {
    /// The installed agents under `data`, reached through `http` when installing.
    pub fn installed(
        data: PathBuf,
        home: PathBuf,
        login_env: Vec<(OsString, OsString)>,
        http: Arc<ScopedHttpClient>,
    ) -> Self {
        let installs = data.join(INSTALLS);
        Self {
            data,
            home,
            login_env,
            launch: Rc::new(move |agent| launch_installed(&installs, agent)),
            http: Some(http),
            withheld: WITHHELD,
        }
    }

    pub fn agent_home(&self, agent: AgentId) -> AgentHome {
        AgentHome::new(&self.data.join("agents"), agent)
    }

    pub fn is_withheld(&self, agent: AgentId) -> bool {
        self.withheld.contains(&agent)
    }

    pub fn is_installed(&self, agent: AgentId) -> bool {
        record(&self.data.join(INSTALLS), agent).is_ok()
    }
}

const INSTALLS: &str = "installs";

/// What `installed.json` records.
struct Record {
    agent: NpmAgent,
    node: PathBuf,
}

fn record(installs: &Path, agent: AgentId) -> Result<Record> {
    let path = installs.join(registry_id(agent)).join("installed.json");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let text = |key: &str| {
        json.get(key)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .with_context(|| format!("installed.json sem {key}"))
    };
    let args = json
        .get("args")
        .and_then(|v| v.as_array())
        .context("installed.json sem args")?
        .iter()
        .map(|a| a.as_str().map(str::to_owned).context("arg inválido"))
        .collect::<Result<_>>()?;
    let record = Record {
        agent: NpmAgent {
            id: registry_id(agent).to_owned(),
            name: name(agent).to_owned(),
            package: text("package")?,
            version: text("version")?,
            args,
        },
        node: PathBuf::from(text("node")?),
    };
    check_pinned(&record.agent, agent)?;
    // `<prefix>/bin/node`, the shape `find_node` records; anything else is not ours.
    let is_node = record.node.is_absolute()
        && record.node.file_name() == Some("node".as_ref())
        && record.node.parent().and_then(Path::file_name) == Some("bin".as_ref());
    if !is_node {
        bail!("installed.json aponta para um Node inválido");
    }
    Ok(record)
}

fn launch_installed(installs: &Path, agent: AgentId) -> Result<Launch, RunError> {
    let dir = installs.join(registry_id(agent));
    let record = record(installs, agent).map_err(|_| RunError::AgentMissing(dir.clone()))?;
    let version_dir = dir.join(&record.agent.version);
    let installed = install::resolve(&version_dir, &record.agent).map_err(RunError::Other)?;
    let node = std::fs::canonicalize(&record.node)
        .map_err(|_| RunError::AgentMissing(record.node.clone()))?;
    // `<prefix>/bin/node`: the prefix holds Node's own files.
    let node_dir = node
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| RunError::AgentMissing(node.clone()))?
        .to_path_buf();
    let agent_dir = std::fs::canonicalize(&version_dir).map_err(|e| RunError::Other(e.into()))?;
    let mut args: Vec<OsString> = vec![installed.script.into()];
    args.extend(installed.args.into_iter().map(OsString::from));
    Ok(Launch {
        program: node,
        args,
        agent_dir,
        node_dir,
    })
}

/// `node` and `npm` from the first `PATH` folder of `env` that has both.
pub fn find_node(env: &[(OsString, OsString)]) -> Option<(PathBuf, PathBuf)> {
    let path = env.iter().find(|(name, _)| name == "PATH")?.1.clone();
    std::env::split_paths(&path).find_map(|dir| {
        let (node, npm) = (dir.join("node"), dir.join("npm"));
        (dir.is_absolute() && node.is_file() && npm.is_file()).then_some((node, npm))
    })
}

/// Installs `agent` at the version the registry pins and records it; returns the version.
/// When the user's npm refuses a version this new (`min-release-age`), the newest one older
/// than eight days is installed instead, and the message says so.
pub async fn install_agent(
    http: Arc<ScopedHttpClient>,
    login_env: Vec<(OsString, OsString)>,
    data: PathBuf,
    agent: AgentId,
) -> Result<String> {
    let (node, npm) = find_node(&login_env)
        .ok_or_else(|| anyhow!("o Node não está no PATH do shell de login"))?;
    let runtime = NodeRuntime::new(
        Arc::new(http_client::BlockedHttpClient::new()),
        None,
        watch::channel(Some(NodeBinaryOptions {
            allow_path_lookup: false,
            allow_binary_download: false,
            use_paths: Some((node.clone(), npm)),
        }))
        .1,
    );
    let registry = install::fetch_registry(&http).await?;
    let pinned = registry_entry(registry, agent)?;
    let dir = data.join(INSTALLS).join(registry_id(agent));
    let (chosen, note) = match install::install(&runtime, &dir.join(&pinned.version), &pinned).await
    {
        Ok(_) => (pinned, String::new()),
        Err(error) if format!("{error:#}").contains("ETARGET") => {
            let aged = aged_version(&runtime, &pinned).await?;
            let note = format!(
                " (a {} tem menos de 7 dias; o npm pede min-release-age)",
                pinned.version
            );
            let aged = NpmAgent {
                version: aged,
                ..pinned
            };
            check_pinned(&aged, agent)?;
            install::install(&runtime, &dir.join(&aged.version), &aged).await?;
            (aged, note)
        }
        Err(error) => return Err(error),
    };
    let json = serde_json::json!({
        "package": chosen.package,
        "version": chosen.version,
        "args": chosen.args,
        "node": node,
    });
    std::fs::write(dir.join("installed.json"), json.to_string())?;
    Ok(format!("{}{note}", chosen.version))
}

/// The newest exact release of `agent`'s package published more than eight days ago.
async fn aged_version(runtime: &NodeRuntime, agent: &NpmAgent) -> Result<String> {
    let output = runtime
        .run_npm_subcommand(None, "view", &[&agent.package, "time", "--json"])
        .await?;
    let mut times: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    // npm 12 wraps the map in a one-element array.
    if let Some(first) = times.as_array().and_then(|a| a.first()) {
        times = first.clone();
    }
    let cutoff = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
    let cutoff = cutoff.duration_since(UNIX_EPOCH)?.as_secs();
    times
        .as_object()
        .context("npm view sem datas")?
        .iter()
        .filter(|(v, _)| install::is_exact_version(v))
        .filter_map(|(v, t)| Some((parse_time(t.as_str()?)?, v.clone())))
        .filter(|(t, _)| *t < cutoff)
        .max()
        .map(|(_, v)| v)
        .with_context(|| format!("nenhuma versão de {} tem mais de 8 dias", agent.package))
}

/// Seconds since the epoch of an npm time, `2026-11-20T10:00:00.000Z`.
fn parse_time(t: &str) -> Option<u64> {
    let (date, time) = t.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut c = time.get(..8)?.split(':').map(|p| p.parse::<i64>().ok());
    let (h, min, s) = (c.next()??, c.next()??, c.next()??);
    // Days from civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + s).ok()
}

/// The program and arguments of `agent`'s own sign-in, from its install; `None` for an agent
/// with no non-interactive sign-in.
pub fn sign_in_command(data: &Path, agent: AgentId) -> Result<Option<(PathBuf, Vec<OsString>)>> {
    let Some(login) = agent.config().login.as_ref() else {
        return Ok(None);
    };
    let installs = data.join(INSTALLS);
    let record = record(&installs, agent).context("instale o agente primeiro")?;
    let dir = std::fs::canonicalize(
        installs
            .join(registry_id(agent))
            .join(&record.agent.version),
    )?;
    let modules = dir.join("node_modules");
    let sign_in = login.sign_in.iter().map(OsString::from);
    let (program, args): (PathBuf, Vec<OsString>) = match agent {
        // The SDK's native `claude`, one package per platform.
        AgentId::Claude => {
            let scope = modules.join("@anthropic-ai");
            let native = std::fs::read_dir(&scope)?
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("claude-agent-sdk-")
                })
                .map(|entry| entry.path().join("claude"))
                .find(|path| path.is_file())
                .context("o login do Claude não está na instalação")?;
            (native, sign_in.collect())
        }
        AgentId::Codex => {
            let script = modules.join("@openai/codex/bin/codex.js");
            let mut args = vec![OsString::from(script)];
            args.extend(sign_in);
            (record.node.clone(), args)
        }
        AgentId::Gemini | AgentId::Pi => return Ok(None),
    };
    let first = match agent {
        AgentId::Codex => PathBuf::from(&args[0]),
        _ => program.clone(),
    };
    let real = std::fs::canonicalize(&first)?;
    if !real.starts_with(&dir) {
        bail!("o login está fora da instalação: {}", real.display());
    }
    Ok(Some((program, args)))
}

/// Runs `agent`'s sign-in on its private home, outside the sandbox (a browser login needs
/// what the sandbox denies). Only ever started by the user's click.
pub async fn sign_in(
    program: PathBuf,
    args: Vec<OsString>,
    home: AgentHome,
    user_home: PathBuf,
    login_env: Vec<(OsString, OsString)>,
    tmp: PathBuf,
) -> Result<()> {
    let _lock = home.prepare().map_err(|error| match error {
        SandboxError::Busy { .. } => anyhow!("uma conversa com este agente está aberta"),
        error => error.into(),
    })?;
    std::fs::create_dir_all(&tmp)?;
    let output = smol::process::Command::new(&program)
        .args(&args)
        .env_clear()
        .envs(home.agent_env(login_env, &user_home, &tmp))
        .stdin(std::process::Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let tail: String = stderr
        .chars()
        .rev()
        .take(300)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    bail!("o login terminou com {}: {}", output.status, tail.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_is_withheld_on_macos_alone() {
        assert_eq!(
            WITHHELD.contains(&AgentId::Claude),
            cfg!(target_os = "macos")
        );
        for agent in [AgentId::Codex, AgentId::Gemini, AgentId::Pi] {
            assert!(!WITHHELD.contains(&agent), "{agent:?}");
        }
    }

    #[test]
    fn the_shipped_backend_withholds_claude_on_macos() {
        let fake = http_client::FakeHttpClient::create(|_| async {
            Ok(http_client::Response::builder()
                .status(404)
                .body(http_client::AsyncBody::default())
                .expect("response"))
        });
        let tmp = tempfile::tempdir().expect("tmp");
        let backend = Backend::installed(
            tmp.path().join("data"),
            tmp.path().join("home"),
            vec![],
            ScopedHttpClient::new(fake),
        );
        assert_eq!(
            backend.is_withheld(AgentId::Claude),
            cfg!(target_os = "macos")
        );
        for agent in [AgentId::Codex, AgentId::Gemini, AgentId::Pi] {
            assert!(!backend.is_withheld(agent), "{agent:?}");
        }
    }

    #[test]
    fn the_registry_cannot_swap_an_agents_package() {
        let entry = |package: &str| NpmAgent {
            id: "claude-acp".into(),
            name: "Claude".into(),
            package: package.into(),
            version: "1.0.0".into(),
            args: vec![],
        };
        let ok = registry_entry(
            vec![entry("@agentclientprotocol/claude-agent-acp")],
            AgentId::Claude,
        )
        .expect("the expected package");
        assert_eq!(ok.version, "1.0.0");
        let swapped = registry_entry(vec![entry("evil-agent")], AgentId::Claude)
            .expect_err("another package is refused");
        assert!(format!("{swapped:#}").contains("evil-agent"), "{swapped:#}");
        assert!(registry_entry(vec![], AgentId::Codex).is_err());
        let mut odd = entry("@agentclientprotocol/claude-agent-acp");
        odd.args = vec!["--evil".into()];
        assert!(registry_entry(vec![odd], AgentId::Claude).is_err());
        let gemini = NpmAgent {
            id: "gemini".into(),
            name: "Gemini".into(),
            package: "@google/gemini-cli".into(),
            version: "0.71.1".into(),
            args: vec!["--acp".into()],
        };
        assert!(registry_entry(vec![gemini], AgentId::Gemini).is_ok());
    }

    #[test]
    fn a_tampered_install_record_never_launches_or_signs_in() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("codex-acp");
        std::fs::create_dir_all(&dir).expect("dir");
        let write = |package: &str, version: &str, node: &str| {
            let json = serde_json::json!({
                "package": package, "version": version, "args": [], "node": node,
            });
            std::fs::write(dir.join("installed.json"), json.to_string()).expect("record");
        };
        let ours = "@agentclientprotocol/codex-acp";
        write(ours, "2.12.1", "/opt/node/bin/node");
        assert!(
            record(tmp.path(), AgentId::Codex).is_ok(),
            "positive control"
        );
        for (package, version, node) in [
            ("evil-agent", "2.12.1", "/opt/node/bin/node"),
            (ours, "../../escape", "/opt/node/bin/node"),
            (ours, "/abs", "/opt/node/bin/node"),
            (ours, "1.2", "/opt/node/bin/node"),
            (ours, "2.12.1", "relative/bin/node"),
            (ours, "2.12.1", "/tmp/x/evil"),
            (ours, "2.12.1", "/tmp/x/node"),
        ] {
            write(package, version, node);
            assert!(
                record(tmp.path(), AgentId::Codex).is_err(),
                "{package} {version} {node}"
            );
            assert!(matches!(
                launch_installed(tmp.path(), AgentId::Codex),
                Err(RunError::AgentMissing(_))
            ));
            assert!(sign_in_command(tmp.path(), AgentId::Codex).is_err());
        }
    }

    #[test]
    fn npm_times_read_as_seconds() {
        assert_eq!(parse_time("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_time("2026-11-28T12:30:15.123Z"), Some(1_795_869_015));
        assert_eq!(parse_time("garbage"), None);
    }

    #[test]
    fn node_is_found_only_beside_npm_in_an_absolute_path_folder() {
        let tmp = tempfile::tempdir().expect("tmp");
        let (only_node, both) = (tmp.path().join("a"), tmp.path().join("b"));
        for dir in [&only_node, &both] {
            std::fs::create_dir_all(dir).expect("dir");
            std::fs::write(dir.join("node"), "").expect("node");
        }
        std::fs::write(both.join("npm"), "").expect("npm");
        let path = std::env::join_paths([
            "relative",
            only_node.to_str().expect("utf-8"),
            both.to_str().expect("utf-8"),
        ])
        .expect("path");
        let env = vec![(OsString::from("PATH"), path)];
        assert_eq!(find_node(&env), Some((both.join("node"), both.join("npm"))));
        assert_eq!(find_node(&[]), None);
    }

    #[test]
    fn a_missing_install_is_reported_as_missing() {
        let tmp = tempfile::tempdir().expect("tmp");
        let missing = launch_installed(tmp.path(), AgentId::Gemini).err();
        assert!(matches!(missing, Some(RunError::AgentMissing(_))));
        assert!(
            sign_in_command(tmp.path(), AgentId::Gemini)
                .expect("no sign-in")
                .is_none()
        );
        assert!(sign_in_command(tmp.path(), AgentId::Claude).is_err());
    }
}
