//! Math in notes (U4, spike S3): MathJax 4.1.3's SVG output, run in QuickJS. MathJax's files are
//! vendored in `crates/agentnotes/vendor/mathjax` (`tools/vendor_mathjax.py --check`) and embedded
//! by `build.rs`, so nothing is fetched. Only the formula comes from the note, and it reaches
//! MathJax as a function argument, never spliced into code.
//!
//! A QuickJS runtime is not `Send` (rquickjs without `parallel`), so one thread owns the engine
//! and [`MathRenderer`] sends it jobs. A formula that runs too long or takes too much memory is
//! stopped, the engine is rebuilt for the next one, and the caller shows the source instead.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use rquickjs::{CatchResultExt as _, Context, Ctx, Function, Promise, Runtime};

/// Maximum number of rendered MathJax SVGs kept in the process-wide LRU cache.
const MAX_MATH_CACHE_ENTRIES: usize = 256;

include!(concat!(env!("OUT_DIR"), "/mathjax_files.rs"));

/// How long one formula may run, and how long the engine may take to start.
const RENDER_LIMIT: Duration = Duration::from_secs(2);
const START_LIMIT: Duration = Duration::from_secs(60);
/// The engine's heap. MathJax with every font range loaded stays well under it.
const MEMORY_LIMIT: usize = 256 * 1024 * 1024;

const PRELUDE: &str = r#"
globalThis.console = { log() {}, warn() {}, error() {}, info() {}, debug() {} };
globalThis.setTimeout = (f, _ms, ...a) => { Promise.resolve().then(() => f(...a)); return 0; };
globalThis.clearTimeout = () => {};
globalThis.MathJax = {
  loader: {
    paths: { mathjax: 'mathjax', 'mathjax-newcm': '@mathjax/mathjax-newcm-font' },
    load: ['core', 'adaptors/liteDOM', 'input/tex', '[tex]/color', 'output/svg'],
    require: (file) => { if (!__mjload(String(file))) throw new Error('missing ' + file); return {}; },
    failed: (e) => { throw e; },
  },
  startup: { typeset: false },
  options: {
    enableMenu: false, enableSpeech: false, enableBraille: false,
    enableEnrichment: false, enableExplorer: false, enableAssistiveMml: false,
  },
  tex: {
    packages: { '[+]': ['color'], '[-]': ['noundefined', 'autoload', 'require', 'html', 'action'] },
    formatError: (_jax, err) => { throw new Error(err?.message ?? String(err)); },
  },
  output: { font: 'mathjax-newcm', linebreaks: { inline: false } },
  svg: { fontCache: 'none' },
};
"#;

const RENDER: &str = r#"
globalThis.__render = (tex, display) =>
  MathJax.tex2svgPromise(tex, { display }).then((node) => {
    const a = MathJax.startup.adaptor;
    return a.serializeXML(a.firstChild(node));
  });
"#;

/// One formula as SVG. The SVG paints in `currentColor`; [`Rendered::colored`] fixes the colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub svg: String,
    pub width_em: f32,
    pub height_em: f32,
    /// From the SVG's top down to the text baseline, so inline math sits on the line.
    pub baseline_em: f32,
}

impl Rendered {
    /// The SVG painted in `rgb`, for a rasterizer that has no surrounding text colour.
    pub fn colored(&self, [r, g, b]: [u8; 3]) -> String {
        self.svg
            .replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MathError {
    /// MathJax rejected the TeX: the message says why.
    #[error("TeX inválido: {0}")]
    Tex(String),
    /// The formula ran past the time or memory limit.
    #[error("a fórmula passou do limite de tempo ou memória")]
    Limit,
    /// The engine could not start or answer.
    #[error("o motor de fórmulas falhou: {0}")]
    Engine(String),
}

enum Job {
    Render {
        tex: String,
        display: bool,
        reply: mpsc::SyncSender<Result<Rendered, MathError>>,
    },
    #[cfg(test)]
    Script {
        code: String,
        reply: mpsc::SyncSender<Result<Rendered, MathError>>,
    },
}

#[derive(Default)]
struct MathCache {
    entries: HashMap<(bool, String), Rendered>,
    order: VecDeque<(bool, String)>,
    generation: u64,
}

impl MathCache {
    fn invalidate(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    fn get(&mut self, display: bool, tex: &str) -> Option<Rendered> {
        let key = (display, tex.to_owned());
        let hit = self.entries.get(&key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == &key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
        Some(hit)
    }

    fn insert(&mut self, display: bool, tex: String, rendered: Rendered) {
        let key = (display, tex);
        if self.entries.contains_key(&key) {
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
            self.order.push_back(key.clone());
            self.entries.insert(key, rendered);
            return;
        }
        while self.entries.len() >= MAX_MATH_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, rendered);
    }
}

/// A handle on the math thread; clones share it and its bounded rendered-SVG cache.
/// The thread ends with the last handle.
#[derive(Clone)]
pub struct MathRenderer {
    jobs: mpsc::Sender<Job>,
    cache: Arc<Mutex<MathCache>>,
}

impl MathRenderer {
    /// Starts the thread. The engine starts with the first formula, so a note without math
    /// costs nothing.
    pub fn start() -> Self {
        let (jobs, inbox) = mpsc::channel();
        let cache = Arc::new(Mutex::new(MathCache::default()));
        let worker_cache = Arc::clone(&cache);
        let spawned = std::thread::Builder::new()
            .name("matematica".into())
            .spawn(move || serve(inbox, worker_cache));
        if let Err(error) = spawned {
            log::error!("o motor de fórmulas não pôde iniciar: {error}");
        }
        Self { jobs, cache }
    }

    /// Renders `tex` (no `$` delimiters), as a display block or inline. Blocks the calling
    /// thread on a cache miss, so call it off the UI thread.
    pub fn render(&self, tex: &str, display: bool) -> Result<Rendered, MathError> {
        let start_gen = {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(cached) = cache.get(display, tex) {
                return Ok(cached);
            }
            cache.generation
        };
        let (reply, answer) = mpsc::sync_channel(1);
        if let Err(err) = self.send(Job::Render {
            tex: tex.to_owned(),
            display,
            reply,
        }) {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate();
            return Err(err);
        }
        let result = match answer.recv() {
            Ok(res) => res,
            Err(_) => {
                self.cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .invalidate();
                return Err(gone());
            }
        };
        match &result {
            Ok(rendered) => {
                let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
                if cache.generation == start_gen {
                    cache.insert(display, tex.to_owned(), rendered.clone());
                }
            }
            Err(MathError::Limit | MathError::Engine(_)) => {
                self.cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .invalidate();
            }
            Err(MathError::Tex(_)) => {}
        }
        result
    }

    fn send(&self, job: Job) -> Result<(), MathError> {
        self.jobs.send(job).map_err(|_| gone())
    }

    /// Runs `code` in the engine as a formula would run, to test the limits.
    #[cfg(test)]
    fn script(&self, code: &str) -> Result<Rendered, MathError> {
        let (reply, answer) = mpsc::sync_channel(1);
        if let Err(err) = self.send(Job::Script {
            code: code.to_owned(),
            reply,
        }) {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate();
            return Err(err);
        }
        let result = match answer.recv() {
            Ok(res) => res,
            Err(_) => {
                self.cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .invalidate();
                return Err(gone());
            }
        };
        if matches!(result, Err(MathError::Limit | MathError::Engine(_))) {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate();
        }
        result
    }
}

fn gone() -> MathError {
    MathError::Engine("a linha do motor terminou".into())
}

fn serve(inbox: mpsc::Receiver<Job>, cache: Arc<Mutex<MathCache>>) {
    let mut engine: Option<Engine> = None;
    for job in inbox {
        if engine.is_none() {
            match Engine::new() {
                Ok(started) => engine = Some(started),
                Err(error) => {
                    cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .invalidate();
                    reply(job, Err(error));
                    continue;
                }
            }
        }
        let Some(running) = engine.as_mut() else {
            continue;
        };
        let result = match &job {
            Job::Render { tex, display, .. } => running.render(tex, *display),
            #[cfg(test)]
            Job::Script { code, .. } => running.script(code),
        };
        // After a stop the heap may be half-built: invalidate the shared cache BEFORE replying
        // so no earlier in-flight render can populate under the old generation, then reset.
        if matches!(result, Err(MathError::Limit | MathError::Engine(_))) {
            engine = None;
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate();
        }
        reply(job, result);
    }
}

fn reply(job: Job, result: Result<Rendered, MathError>) {
    let to = match job {
        Job::Render { reply, .. } => reply,
        #[cfg(test)]
        Job::Script { reply, .. } => reply,
    };
    // The asker may have stopped waiting; nothing is lost.
    let _ = to.send(result);
}

struct Engine {
    runtime: Runtime,
    context: Context,
    deadline: Rc<Cell<Option<Instant>>>,
}

impl Engine {
    fn new() -> Result<Self, MathError> {
        let runtime = Runtime::new().map_err(engine_error)?;
        runtime.set_max_stack_size(4 * 1024 * 1024);
        runtime.set_memory_limit(MEMORY_LIMIT);
        let deadline = Rc::new(Cell::new(Some(Instant::now() + START_LIMIT)));
        let watch = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            watch.get().is_some_and(|at| Instant::now() > at)
        })));
        let context = Context::full(&runtime).map_err(engine_error)?;
        let engine = Self {
            runtime,
            context,
            deadline,
        };
        engine.run(START_LIMIT, |ctx| {
            let load = Function::new(
                ctx.clone(),
                |ctx: Ctx<'_>, path: String| -> rquickjs::Result<bool> {
                    const BLOCKED_EXTENSIONS: &[&str] = &[
                        "extensions/html.js",
                        "extensions/require.js",
                        "extensions/autoload.js",
                        "extensions/action.js",
                    ];
                    let path = path.trim_start_matches("./");
                    if BLOCKED_EXTENSIONS
                        .iter()
                        .any(|suffix| path.ends_with(suffix))
                    {
                        return Ok(false);
                    }
                    let Some((_, source)) = MATHJAX_FILES.iter().find(|(name, _)| *name == path)
                    else {
                        return Ok(false);
                    };
                    ctx.eval::<(), _>(*source)?;
                    Ok(true)
                },
            )?;
            ctx.globals().set("__mjload", load)?;
            ctx.eval::<(), _>(PRELUDE)?;
            ctx.eval::<(), _>("__mjload('mathjax/startup.js')")?;
            let started: Promise = ctx.eval("MathJax.startup.promise")?;
            started.finish::<()>()?;
            ctx.eval::<(), _>(RENDER)?;
            Ok(String::new())
        })?;
        Ok(engine)
    }

    fn render(&mut self, tex: &str, display: bool) -> Result<Rendered, MathError> {
        let svg = self.run(RENDER_LIMIT, |ctx| {
            let render: Function = ctx.globals().get("__render")?;
            let promise: Promise = render.call((tex, display))?;
            promise.finish::<String>()
        })?;
        parse(svg)
    }

    #[cfg(test)]
    fn script(&mut self, code: &str) -> Result<Rendered, MathError> {
        self.run(RENDER_LIMIT, |ctx| ctx.eval::<String, _>(code))
            .and_then(parse)
    }

    /// Runs `f` under the time limit, sorting what went wrong into the three kinds.
    fn run(
        &self,
        limit: Duration,
        f: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<String>,
    ) -> Result<String, MathError> {
        let started = Instant::now();
        self.deadline.set(Some(started + limit));
        let result = self.context.with(|ctx| match f(ctx.clone()).catch(&ctx) {
            Ok(value) => Ok(value),
            Err(caught) => Err(caught.to_string()),
        });
        self.deadline.set(None);
        result.map_err(|message| {
            let stopped = started.elapsed() >= limit || message.contains("interrupted");
            if stopped || message.contains("out of memory") {
                MathError::Limit
            } else if message.contains("Error") || !message.is_empty() {
                MathError::Tex(first_line(&message))
            } else {
                MathError::Engine(message)
            }
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.runtime.set_interrupt_handler(None);
    }
}

fn engine_error(error: rquickjs::Error) -> MathError {
    MathError::Engine(error.to_string())
}

fn first_line(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default().trim();
    line.strip_prefix("Error: ").unwrap_or(line).to_owned()
}

fn contains_forbidden_svg_markup(svg: &str) -> bool {
    let lower = svg.to_ascii_lowercase();
    if lower.contains("<image")
        || lower.contains("<foreignobject")
        || lower.contains("<script")
        || lower.contains("href=")
        || lower.contains("xlink:href")
    {
        return true;
    }
    let bytes = lower.as_bytes();
    bytes.windows(3).any(|w| {
        w[0] == b'<' && w[1] == b'a' && (w[2].is_ascii_whitespace() || w[2] == b'/' || w[2] == b'>')
    })
}

/// Reads the size and baseline from the SVG's `viewBox`: MathJax puts the baseline at y = 0,
/// with 1000 units to the em.
fn parse(svg: String) -> Result<Rendered, MathError> {
    if svg.contains("data-mjx-error") || svg.contains("<merror") {
        return Err(MathError::Tex("MathJax marcou um erro".into()));
    }
    if contains_forbidden_svg_markup(&svg) {
        return Err(MathError::Tex(
            "o SVG gerado contém elemento ou atributo não permitido".into(),
        ));
    }
    let view_box =
        attribute(&svg, "viewBox=\"").ok_or_else(|| MathError::Engine("SVG sem viewBox".into()))?;
    let numbers: Vec<f32> = view_box
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let [_, top, width, height] = numbers[..] else {
        return Err(MathError::Engine(format!("viewBox inesperado: {view_box}")));
    };
    Ok(Rendered {
        width_em: width / 1000.0,
        height_em: height / 1000.0,
        baseline_em: -top / 1000.0,
        svg,
    })
}

fn attribute<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let len = text[from..].find('"')?;
    Some(&text[from..from + len])
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORPUS: &str = include_str!("../../../../docs/specs/agentnotes/spikes/s3/formulas.txt");

    fn renderer() -> MathRenderer {
        static RENDERER: std::sync::OnceLock<MathRenderer> = std::sync::OnceLock::new();
        RENDERER.get_or_init(MathRenderer::start).clone()
    }

    /// Non-transparent pixels of `rendered` painted black at 32 px to the em.
    fn inked(rendered: &Rendered) -> usize {
        let svg = rendered.colored([0, 0, 0]);
        let tree = resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default())
            .expect("the SVG parses");
        let size = tree.size().to_int_size();
        let scale = 32.0 * rendered.width_em / size.width() as f32;
        let (w, h) = (
            (size.width() as f32 * scale).ceil() as u32,
            (size.height() as f32 * scale).ceil() as u32,
        );
        let mut pixmap = resvg::tiny_skia::Pixmap::new(w.max(1), h.max(1)).expect("pixmap");
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        pixmap.pixels().iter().filter(|p| p.alpha() > 0).count()
    }

    /// The S3 corpus (40 formulas in KaTeX's test style) renders, each with ink and a size.
    #[test]
    fn the_corpus_renders_with_ink() {
        let math = renderer();
        let formulas: Vec<&str> = CORPUS.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(formulas.len(), 40);
        for tex in formulas {
            let rendered = math
                .render(tex, true)
                .unwrap_or_else(|e| panic!("{tex}: {e}"));
            assert!(rendered.width_em > 0.0 && rendered.height_em > 0.0, "{tex}");
            assert!(
                !rendered.colored([1, 2, 3]).contains("currentColor"),
                "{tex}"
            );
            assert!(inked(&rendered) > 20, "{tex} is blank");
        }
    }

    /// Inline math keeps its baseline inside the box, so it can sit on the text line; a
    /// fraction's baseline sits lower than a plain letter's.
    #[test]
    fn inline_math_reports_its_baseline() {
        let math = renderer();
        let x = math.render("x", false).expect("x");
        let frac = math.render(r"\frac{a}{b}", false).expect("frac");
        for r in [&x, &frac] {
            assert!(r.baseline_em > 0.0 && r.baseline_em <= r.height_em, "{r:?}");
        }
        assert!(frac.baseline_em > x.baseline_em);
        assert!(frac.height_em > x.height_em);
    }

    /// Inline math with operators (`=`, `+`) renders the complete equation in a single SVG rather
    /// than breaking at operators and dropping every sibling SVG after the first.
    #[test]
    fn inline_math_renders_complete_formula_without_linebreaks() {
        let math = renderer();
        let e_only = math.render("E", false).expect("E");
        let e_mc2 = math.render("E = mc^2", false).expect("E = mc^2");
        assert!(
            e_mc2.width_em > e_only.width_em * 3.0,
            "inline E = mc^2 was truncated: width_em={} vs E={}",
            e_mc2.width_em,
            e_only.width_em
        );
        assert!(
            inked(&e_mc2) > inked(&e_only) * 3,
            "inline E = mc^2 ink was truncated: {} vs {}",
            inked(&e_mc2),
            inked(&e_only)
        );
        let a_sq = math.render("a^2", false).expect("a^2");
        let pythag = math.render("a^2 + b^2 = c^2", false).expect("pythag");
        assert!(
            pythag.width_em > a_sq.width_em * 4.0,
            "inline a^2 + b^2 = c^2 was truncated: width_em={} vs a^2={}",
            pythag.width_em,
            a_sq.width_em
        );
    }

    /// Bad TeX is an error with MathJax's reason, not red text in the SVG, and the engine
    /// keeps working after it.
    #[test]
    fn bad_tex_is_an_error_with_a_reason() {
        let math = renderer();
        match math.render(r"\naoexiste{x}", true) {
            Err(MathError::Tex(reason)) => assert!(reason.contains("naoexiste"), "{reason}"),
            other => panic!("expected a TeX error, got {other:?}"),
        }
        assert!(matches!(
            math.render(r"\frac{1}{", true),
            Err(MathError::Tex(_))
        ));
        // Quotes and code in the formula are TeX text, never script.
        let quoted = math.render(r#"\text{'); throw 1; ("}"#, true);
        assert!(
            quoted.is_ok() || matches!(quoted, Err(MathError::Tex(_))),
            "{quoted:?}"
        );
        assert!(math.render("a+b", true).is_ok());
    }

    /// A macro that expands itself is stopped by MathJax's own count, quickly.
    #[test]
    fn a_self_expanding_macro_stops() {
        let math = renderer();
        let started = Instant::now();
        let result = math.render(r"\def\a{\a\a}\a", true);
        assert!(
            matches!(result, Err(MathError::Tex(_) | MathError::Limit)),
            "{result:?}"
        );
        assert!(started.elapsed() < RENDER_LIMIT + Duration::from_secs(5));
        assert!(
            math.render("y", true).is_ok(),
            "the engine answers after it"
        );
    }

    /// The time and memory limits stop runaway work, and the next formula gets a fresh engine.
    #[test]
    fn runaway_work_hits_the_limits_and_the_engine_recovers() {
        let math = MathRenderer::start();
        assert!(math.render("z", true).is_ok(), "positive control");
        let started = Instant::now();
        assert_eq!(math.script("while (true) {}"), Err(MathError::Limit));
        assert!(started.elapsed() < RENDER_LIMIT + Duration::from_secs(5));
        assert!(math.render("z", true).is_ok(), "after the time limit");
        let grow = "const a = []; while (true) a.push(new Array(1e6).fill(1));";
        assert_eq!(math.script(grow), Err(MathError::Limit));
        assert!(math.render("z", true).is_ok(), "after the memory limit");
    }

    /// Handles on other threads share the one engine.
    #[test]
    fn many_threads_share_the_engine() {
        let math = renderer();
        let threads: Vec<_> = (0..4)
            .map(|i| {
                let math = math.clone();
                std::thread::spawn(move || math.render(&format!("x^{{{i}}}"), false))
            })
            .collect();
        for thread in threads {
            assert!(thread.join().expect("thread").is_ok());
        }
    }

    #[test]
    fn cache_returns_identical_svg_and_never_caches_errors() {
        let math = MathRenderer::start();
        let first = math.render("a^2 + b^2 = c^2", false).expect("first");
        let second = math.render("a^2 + b^2 = c^2", false).expect("cached");
        assert_eq!(first, second);
        let display = math.render("a^2 + b^2 = c^2", true).expect("display");
        assert_ne!(
            first.svg, display.svg,
            "inline and display keys must not collide"
        );
        assert!(math.render(r"\unknowncmd", false).is_err());
        let len = math
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len();
        assert_eq!(len, 2, "only successful renders are cached");
    }
}
