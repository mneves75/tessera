//! The one door every byte of a note goes through (KTD11, ADR 0018).
//!
//! [`NotesFs`] wraps Zed's `RealFs`. A read binds the file it read (`safe_save::read_bound_at_most`),
//! and the save hook Zed's vendored `project` calls ([`NotesFs::install`], `BufferWriter`) writes
//! the note with `safe_save::write_atomically` against that binding, so a file another program
//! replaced since the read is refused instead of overwritten. Zed's raw changes (create, rename,
//! remove, write) act only inside the app's data folder, which no vault may overlap, relative to
//! descriptors (`safe_save::within`); on a note they are refused. Notes are created, renamed and
//! trashed by Agents Notes itself, through `safe_save`.

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context as _, Result};
use async_tar::Archive;
use fs::{
    CopyOptions, CreateOptions, FileHandle, Fs, JobEventReceiver, Metadata, PathEvent, ReadSeek,
    RemoveOptions, RenameOptions, TrashId, TrashRestoreError, Watcher,
};
use futures::{AsyncRead, AsyncReadExt as _, Stream, StreamExt as _};
use git::repository::GitRepository;
use gpui::{App, Entity, Task};
use language::{Buffer, DiskState};
use project::{File, Worktree, buffer_store::BufferWriter};
use rope::Rope;
use safe_save::FileBinding;
use text::LineEnding;
use util::rel_path::RelPath;

/// What `BufferWriter` hands back: the saved file, and a value Zed drops after the save.
type Saved = (Arc<File>, Box<dyn std::any::Any>);

/// A note larger than this is refused instead of read into memory.
pub const MAX_NOTE_BYTES: u64 = 16 * 1024 * 1024;

fn is_stage_dir_name(component: &std::ffi::OsStr) -> bool {
    component
        .to_str()
        .and_then(|name| name.strip_prefix(".tessera-"))
        .filter(|name| name.len() == 36)
        .and_then(|name| uuid::Uuid::parse_str(name).ok())
        .is_some_and(|uuid| uuid.get_version_num() == 4)
}

/// `safe_save` stages a write in a `.tessera-<uuid>` folder next to the file; Zed never sees it.
fn in_save_stage(path: &Path) -> bool {
    path.iter().any(is_stage_dir_name)
}

/// True only when `current` is the exact transient swap path (`<parent>/.tessera-<v4-uuid>/doc`)
/// created by `safe_save` beside `last`. Evaluated independently of whether `last` still exists so
/// an external move or delete before staging cleanup never retargets the worktree onto the staging
/// file. A real user rename (even to `.tessera-drafts` or `.tessera-<v4-uuid>`) returns false.
fn is_save_stage_swap(current: &Path, last: &Path) -> bool {
    current.file_name() == Some(std::ffi::OsStr::new("doc"))
        && current.parent().is_some_and(|dir| {
            dir.file_name().is_some_and(is_stage_dir_name) && dir.parent() == last.parent()
        })
}

#[derive(Debug)]
struct StageHidingHandle {
    inner: Arc<dyn FileHandle>,
    last_known: std::sync::Mutex<PathBuf>,
}

impl FileHandle for StageHidingHandle {
    fn current_path(&self, fs: &Arc<dyn Fs>) -> Result<PathBuf> {
        let current = self.inner.current_path(fs)?;
        let mut last = self
            .last_known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_save_stage_swap(&current, &last) {
            return Ok(last.clone());
        }
        *last = current.clone();
        Ok(current)
    }
}

/// The data folder's folder of note versions.
pub const VERSIONS: &str = "versions";

#[derive(Clone)]
pub struct NotesFs {
    inner: Arc<dyn Fs>,
    /// Where Zed may change files itself: the data folder, as a real path.
    roots: Arc<[PathBuf]>,
    /// `roots` as the app spells them, in the same order: a save lands in a root only at a path
    /// spelled from here down, never through a link from a vault.
    spelled_roots: Arc<[PathBuf]>,
    /// The file each read bound, by its absolute path, until the next save replaces it.
    bindings: Arc<Mutex<HashMap<PathBuf, FileBinding>>>,
    /// The notes being saved now: what the watcher reports for them is the save's own write.
    saving: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    /// The vaults the windows opened, as real paths: a save lands in one of them or in `roots`.
    vaults: Arc<Mutex<Vec<PathBuf>>>,
    /// Where a saved note leaves a version (U18); none in a `NotesFs` built without it.
    versions: Option<Arc<notes_core::Versions>>,
}

impl gpui::Global for NotesFs {}

impl NotesFs {
    pub fn new(inner: Arc<dyn Fs>, roots: impl IntoIterator<Item = PathBuf>) -> Self {
        let spelled_roots: Arc<[PathBuf]> = roots.into_iter().collect();
        let roots = spelled_roots
            .iter()
            .map(|root| root.canonicalize().unwrap_or_else(|_| root.clone()))
            .collect();
        Self {
            inner,
            roots,
            spelled_roots,
            bindings: Arc::default(),
            saving: Arc::default(),
            vaults: Arc::default(),
            versions: None,
        }
    }

    /// Each save of a note in a vault also leaves a version in `versions`.
    pub fn with_versions(mut self, versions: notes_core::Versions) -> Self {
        self.versions = Some(Arc::new(versions));
        self
    }

    /// The version store attached to this filesystem, if any.
    pub fn versions(&self) -> Option<Arc<notes_core::Versions>> {
        self.versions.clone()
    }

    /// The canonical key under which `versions` stores snapshots for `target`.
    pub fn version_key(target: &Path) -> Option<String> {
        target
            .canonicalize()
            .ok()
            .map(|real| real.to_string_lossy().into_owned())
    }

    /// Keeps `bytes`, just saved to `target`, as a version when `target` is a note in a vault.
    /// A version that cannot be kept is logged: the save itself has already succeeded.
    fn record_version(&self, target: &Path, bytes: &[u8]) {
        let (Some(versions), Ok(real)) = (&self.versions, target.canonicalize()) else {
            return;
        };
        let in_vault = self
            .vaults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|vault| real.starts_with(vault));
        if !in_vault {
            return;
        }
        if let Err(error) =
            versions.record(&real.to_string_lossy(), bytes, std::time::SystemTime::now())
        {
            log::warn!("{error}");
        }
    }

    /// [`NotesFs::check_vault`], then records `vault` as a place saves may land.
    pub fn admit_vault(&self, vault: &Path) -> Result<()> {
        self.check_vault(vault)?;
        let real = vault.canonicalize()?;
        let mut vaults = self.vaults.lock().unwrap_or_else(PoisonError::into_inner);
        if !vaults.contains(&real) {
            vaults.push(real);
        }
        Ok(())
    }

    /// Refuses a save to `target` unless `target` itself is not a link and its real folder is
    /// inside an admitted vault, or is a root's folder reached as the app spells it (a link from
    /// a vault into the data folder is no way in). Real paths make every spelling of a vault
    /// path (`..`, a lone-file worktree, a linked folder) give one answer; a link above a vault,
    /// such as a synced folder, is fine. Blocking.
    pub(crate) fn check_save_place(&self, target: &Path) -> Result<()> {
        let is_link = target
            .symlink_metadata()
            .is_ok_and(|found| found.is_symlink());
        anyhow::ensure!(
            !is_link,
            "{}: a nota é um link e não é salva por ele",
            target.display()
        );
        let parent = target.parent().unwrap_or(target);
        let real = parent.canonicalize().ok();
        let vaults = self
            .vaults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let inside = real.is_some_and(|real| {
            vaults.iter().any(|vault| real.starts_with(vault))
                || self
                    .spelled_roots
                    .iter()
                    .zip(self.roots.iter())
                    .any(|(spelled, root)| {
                        parent.strip_prefix(spelled).is_ok_and(|below| {
                            below
                                .components()
                                .all(|part| matches!(part, std::path::Component::Normal(_)))
                        }) && real.starts_with(root)
                    })
        });
        anyhow::ensure!(
            inside,
            "{}: o Agents Notes só salva notas dentro do cofre, e este lugar fica fora do cofre",
            target.display()
        );
        Ok(())
    }

    /// Refuses a vault that holds a raw root or sits inside one: there Zed could change notes
    /// without `safe_save`.
    pub fn check_vault(&self, vault: &Path) -> Result<()> {
        let vault = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
        for root in self.roots.iter() {
            anyhow::ensure!(
                !vault.starts_with(root) && !root.starts_with(&vault),
                "{}: o cofre não pode conter a pasta de dados do Agents Notes ({}) nem estar nela",
                vault.display(),
                root.display()
            );
        }
        Ok(())
    }

    /// Sets the save hook: every buffer Zed saves comes to [`NotesFs::write_note`].
    pub fn install(&self, cx: &mut App) {
        cx.set_global(self.clone());
        let this = self.clone();
        cx.set_global(BufferWriter(Arc::new(
            move |buffer, worktree, path, save_as, cx| {
                this.write_note(buffer, worktree, path, save_as, cx)
            },
        )));
    }

    /// Whether the file at `path` is the one the last read or save bound, or a save of it is
    /// under way: then a change Zed reports is Agents Notes' own. Blocking; call off the main thread.
    pub fn holds_bound_file(&self, path: &Path) -> bool {
        if self
            .saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(path)
        {
            return true;
        }
        let (Some(bound), Ok(found)) = (self.binding_of(path), FileBinding::destination(path))
        else {
            return false;
        };
        match (bound, found) {
            (
                FileBinding::File { file, revision, .. },
                FileBinding::File {
                    file: found_file,
                    revision: found_revision,
                    ..
                },
            ) => file == found_file && revision == found_revision,
            _ => false,
        }
    }

    /// The binding an operation on `path` must hold: the one the last read or save made, so a
    /// note changed on disk since is refused; else the file there now. Blocking.
    pub fn binding_for(&self, path: &Path) -> Result<FileBinding, safe_save::SaveError> {
        match self.binding_of(path) {
            Some(binding @ FileBinding::File { .. }) => Ok(binding),
            _ => FileBinding::destination(path),
        }
    }

    /// Records that the file bound at `from` (if any) is now `binding` at `to`.
    pub fn rebind(&self, from: Option<&Path>, to: &Path, binding: FileBinding) {
        let mut bindings = self.bindings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(from) = from {
            bindings.remove(from);
        }
        bindings.insert(to.to_path_buf(), binding);
    }

    fn binding_of(&self, path: &Path) -> Option<FileBinding> {
        self.bindings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .cloned()
    }

    fn bind(&self, path: PathBuf, binding: FileBinding) {
        self.bindings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path, binding);
    }

    async fn read_bound(&self, path: &Path) -> Result<Vec<u8>> {
        let target = path.to_path_buf();
        let (bytes, binding) =
            smol::unblock(move || safe_save::read_bound_at_most(&target, MAX_NOTE_BYTES))
                .await
                .map_err(|error| anyhow::anyhow!("{error}"))?;
        self.bind(path.to_path_buf(), binding);
        Ok(bytes)
    }

    fn check_raw(&self, path: &Path) -> Result<()> {
        let roots: Vec<&Path> = self.roots.iter().map(PathBuf::as_path).collect();
        anyhow::ensure!(
            safe_save::within::is_inside(&roots, path),
            "{}: o Agents Notes não deixa o Zed mudar notas",
            path.display()
        );
        Ok(())
    }

    async fn raw_change<T: Send + 'static>(
        &self,
        paths: Vec<PathBuf>,
        change: impl FnOnce(&[&Path]) -> std::io::Result<T> + Send + 'static,
    ) -> Result<T> {
        for path in &paths {
            self.check_raw(path)?;
        }
        let roots = self.roots.clone();
        smol::unblock(move || {
            let roots: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
            change(&roots)
        })
        .await
        .map_err(Into::into)
    }

    /// A raw write: only inside the roots, relative to the walked folder.
    async fn write_raw(&self, path: &Path, bytes: Vec<u8>) -> Result<()> {
        let target = path.to_path_buf();
        self.raw_change(vec![target.clone()], move |roots| {
            let within = safe_save::within::within(roots, &target, true)?;
            let binding = within.binding().map_err(std::io::Error::other)?;
            within
                .write(&bytes, &binding)
                .map(drop)
                .map_err(std::io::Error::other)
        })
        .await
    }

    /// Zed's save of one note, in place of `Worktree::write_file` (ADR 0018). The text is taken in
    /// this turn, the turn Zed takes the version it marks saved.
    fn write_note(
        &self,
        buffer: &Entity<Buffer>,
        worktree: &Entity<Worktree>,
        path: Arc<RelPath>,
        save_as: bool,
        cx: &mut App,
    ) -> Task<Result<Saved>> {
        let Some(local) = worktree.read(cx).as_local() else {
            return Task::ready(Err(anyhow::anyhow!("a nota não é local")));
        };
        let abs_path = local.absolutize(&path);
        let is_private = local.is_path_private(&path);
        let fs = local.fs().clone();
        let buffer = buffer.read(cx);
        if buffer.encoding().name() != "UTF-8" {
            return Task::ready(Err(anyhow::anyhow!(
                "{}: o Agents Notes só salva notas em UTF-8",
                abs_path.display()
            )));
        }
        let bytes = note_bytes(buffer.as_rope(), buffer.line_ending(), buffer.has_bom());
        let bound = if save_as {
            None
        } else {
            self.binding_of(&abs_path)
        };
        let this = self.clone();
        let worktree = worktree.downgrade();
        cx.spawn(async move |cx| {
            let target = abs_path.clone();
            let saving = this.saving.clone();
            saving
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(abs_path.clone());
            let place = this.clone();
            let written = smol::unblock(move || -> Result<FileBinding> {
                // In a vault from anyone, a link in a note could name any file of the user's:
                // a save lands only in the vault, never through a link to outside it.
                place.check_save_place(&target)?;
                let binding = match bound {
                    Some(binding) => binding,
                    None => FileBinding::destination(&target)?,
                };
                // The revision catches a rewrite in place, which keeps the file's identity.
                let revision = binding.revision();
                let written = safe_save::write_atomically_checking_revision(
                    &target, &bytes, &binding, revision,
                )?;
                place.record_version(&target, &bytes);
                Ok(written.binding)
            })
            .await;
            saving
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&abs_path);
            let written = written?;
            this.bind(abs_path.clone(), written);
            let file = refreshed_file(worktree, path, abs_path, is_private, fs, cx).await?;
            Ok((file, Box::new(()) as Box<dyn std::any::Any>))
        })
    }
}

pub(crate) fn note_bytes(text: &Rope, line_ending: LineEnding, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + 3);
    if bom {
        bytes.extend_from_slice(b"\xEF\xBB\xBF");
    }
    for chunk in text::chunks_with_line_ending(text, line_ending) {
        bytes.extend_from_slice(chunk.as_bytes());
    }
    bytes
}

/// `Worktree::write_file`'s tail (`worktree.rs:1885-1917`), once the bytes landed.
async fn refreshed_file(
    worktree: gpui::WeakEntity<Worktree>,
    path: Arc<RelPath>,
    abs_path: PathBuf,
    is_private: bool,
    fs: Arc<dyn Fs>,
    cx: &mut gpui::AsyncApp,
) -> Result<Arc<File>> {
    let refresh = worktree
        .update(cx, |worktree, cx| {
            worktree
                .as_local_mut()
                .map(|local| local.refresh_entry(path.clone(), None, cx))
        })?
        .context("not a local worktree")?;
    let entry = refresh.await?;
    let worktree = worktree.upgrade().context("worktree dropped")?;
    if let Some(entry) = entry {
        return Ok(File::for_entry(entry, worktree));
    }
    let metadata = fs
        .metadata(&abs_path)
        .await?
        .with_context(|| format!("{abs_path:?} sumiu depois de salvo"))?;
    Ok(Arc::new(File {
        worktree,
        path,
        disk_state: DiskState::Present {
            mtime: metadata.mtime,
            size: metadata.len,
        },
        entry_id: None,
        is_local: true,
        is_private,
    }))
}

#[async_trait::async_trait]
impl Fs for NotesFs {
    async fn open_sync(&self, path: &Path) -> Result<Box<dyn ReadSeek + Send + Sync>> {
        Ok(Box::new(Cursor::new(self.read_bound(path).await?)))
    }
    async fn load_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        self.read_bound(path).await
    }
    async fn load(&self, path: &Path) -> Result<String> {
        Ok(String::from_utf8(self.read_bound(path).await?)?)
    }
    async fn save(&self, path: &Path, text: &Rope, line_ending: LineEnding) -> Result<()> {
        self.write_raw(path, note_bytes(text, line_ending, false))
            .await
    }
    async fn write(&self, path: &Path, content: &[u8]) -> Result<()> {
        self.write_raw(path, content.to_vec()).await
    }
    async fn atomic_write(&self, path: PathBuf, text: String) -> Result<()> {
        self.write_raw(&path, text.into_bytes()).await
    }
    async fn create_dir(&self, path: &Path) -> Result<()> {
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_dir_all(roots, &path)
        })
        .await
    }
    async fn create_symlink(&self, path: &Path, target: PathBuf) -> Result<()> {
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_symlink(roots, &path, &target)
        })
        .await
    }
    async fn create_file(&self, path: &Path, options: CreateOptions) -> Result<()> {
        if options.overwrite {
            return self.write_raw(path, Vec::new()).await;
        }
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_file(roots, &path, options.ignore_if_exists)
        })
        .await
    }
    async fn create_file_with(
        &self,
        path: &Path,
        mut content: Pin<&mut (dyn AsyncRead + Send)>,
    ) -> Result<()> {
        self.check_raw(path)?;
        let mut bytes = Vec::new();
        content.read_to_end(&mut bytes).await?;
        self.write_raw(path, bytes).await
    }
    async fn extract_tar_file(
        &self,
        path: &Path,
        _content: Archive<Pin<&mut (dyn AsyncRead + Send)>>,
    ) -> Result<()> {
        anyhow::bail!(
            "{}: o Agents Notes não descompacta arquivos",
            path.display()
        )
    }
    async fn copy_file(&self, source: &Path, target: &Path, options: CopyOptions) -> Result<()> {
        let (source, target) = (source.to_path_buf(), target.to_path_buf());
        self.raw_change(vec![source.clone(), target.clone()], move |roots| {
            let bytes = std::fs::read(&source)?;
            safe_save::within::copy_into(
                roots,
                &target,
                &bytes,
                options.overwrite,
                options.ignore_if_exists,
            )
        })
        .await
    }
    async fn rename(&self, source: &Path, target: &Path, options: RenameOptions) -> Result<()> {
        let (source, target) = (source.to_path_buf(), target.to_path_buf());
        self.raw_change(vec![source.clone(), target.clone()], move |roots| {
            safe_save::within::rename(
                roots,
                &source,
                &target,
                options.overwrite,
                options.ignore_if_exists,
                options.create_parents,
            )
        })
        .await
    }
    async fn remove_dir(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        let folder = path.to_path_buf();
        self.raw_change(
            vec![folder.clone()],
            move |roots| match safe_save::within::remove_dir(roots, &folder, options.recursive) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && options.ignore_if_not_exists =>
                {
                    Ok(())
                }
                other => other,
            },
        )
        .await
    }
    async fn remove_file(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        let file = path.to_path_buf();
        self.raw_change(
            vec![file.clone()],
            move |roots| match safe_save::within::remove_file(roots, &file) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && options.ignore_if_not_exists =>
                {
                    Ok(())
                }
                other => other,
            },
        )
        .await
    }
    /// Refused: `RealFs::open_lock_file` creates a lock file by path; only Zed's agent-install
    /// lease calls it, which Agents Notes does not use.
    async fn lock_file(&self, path: &Path, _kind: ::fs::FileLockKind) -> Result<::fs::FileLock> {
        anyhow::bail!(
            "{}: o Agents Notes não deixa o Zed travar arquivos",
            path.display()
        )
    }
    async fn try_lock_file(
        &self,
        path: &Path,
        _kind: ::fs::FileLockKind,
    ) -> Result<Option<::fs::FileLock>> {
        anyhow::bail!(
            "{}: o Agents Notes não deixa o Zed travar arquivos",
            path.display()
        )
    }
    /// Refused: the system's Trash takes a path. Agents Notes trashes notes itself.
    async fn trash(&self, path: &Path, _options: RemoveOptions) -> Result<TrashId> {
        anyhow::bail!(
            "{}: o Agents Notes não deixa o Zed usar o Lixo",
            path.display()
        )
    }
    async fn open_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>> {
        let inner = self.inner.open_handle(path).await?;
        let initial = match inner.current_path(&self.inner) {
            Ok(resolved) => resolved,
            Err(_) => self
                .inner
                .canonicalize(path)
                .await
                .unwrap_or_else(|_| path.to_path_buf()),
        };
        Ok(Arc::new(StageHidingHandle {
            inner,
            last_known: std::sync::Mutex::new(initial),
        }))
    }
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf> {
        self.inner.canonicalize(path).await
    }
    async fn is_file(&self, path: &Path) -> bool {
        self.inner.is_file(path).await
    }
    async fn is_dir(&self, path: &Path) -> bool {
        self.inner.is_dir(path).await
    }
    async fn metadata(&self, path: &Path) -> Result<Option<Metadata>> {
        self.inner.metadata(path).await
    }
    async fn is_symlink(&self, path: &Path) -> Result<bool> {
        self.inner.is_symlink(path).await
    }
    async fn read_link(&self, path: &Path) -> Result<PathBuf> {
        self.inner.read_link(path).await
    }
    async fn read_dir(
        &self,
        path: &Path,
    ) -> Result<Pin<Box<dyn Send + Stream<Item = Result<PathBuf>>>>> {
        let entries = self.inner.read_dir(path).await?;
        Ok(Box::pin(entries.filter(|entry| {
            std::future::ready(!entry.as_ref().is_ok_and(|path| in_save_stage(path)))
        })))
    }
    fn start_native_watcher(&self) -> Result<()> {
        self.inner.start_native_watcher()
    }
    fn record_watcher_diagnostics(&self) -> Option<fs::fs_watcher::WatchRecording> {
        self.inner.record_watcher_diagnostics()
    }
    fn path_exists(&self, path: &Path) -> bool {
        self.inner.path_exists(path)
    }
    fn is_path_case_sensitive(&self, path: &Path) -> bool {
        self.inner.is_path_case_sensitive(path)
    }
    fn requires_poll_watcher(&self, path: &Path) -> bool {
        self.inner.requires_poll_watcher(path)
    }
    async fn watch(
        &self,
        path: &Path,
        latency: Duration,
    ) -> (
        Pin<Box<dyn Send + Stream<Item = Vec<PathEvent>>>>,
        Arc<dyn Watcher>,
    ) {
        let (events, watcher) = self.inner.watch(path, latency).await;
        let events = events.filter_map(|mut batch| {
            batch.retain(|event| !in_save_stage(&event.path));
            std::future::ready((!batch.is_empty()).then_some(batch))
        });
        (Box::pin(events), watcher)
    }
    fn open_repo(
        &self,
        abs_dot_git: &Path,
        system_git_binary_path: Option<&Path>,
    ) -> Result<Arc<dyn GitRepository>> {
        self.inner.open_repo(abs_dot_git, system_git_binary_path)
    }
    async fn git_init(&self, path: &Path, _fallback_branch_name: String) -> Result<()> {
        anyhow::bail!("{}: o Agents Notes não roda git", path.display())
    }
    async fn git_clone(&self, path: &Path, _repo_url: &str) -> Result<()> {
        anyhow::bail!("{}: o Agents Notes não roda git", path.display())
    }
    async fn git_config(&self, path: &Path, _args: Vec<String>) -> Result<String> {
        anyhow::bail!("{}: o Agents Notes não roda git", path.display())
    }
    async fn git_command(
        &self,
        _git_binary_path: &Path,
        path: &Path,
        _args: Vec<String>,
    ) -> Result<String> {
        anyhow::bail!("{}: o Agents Notes não roda git", path.display())
    }
    fn is_fake(&self) -> bool {
        self.inner.is_fake()
    }
    async fn is_case_sensitive(&self) -> bool {
        self.inner.is_case_sensitive().await
    }
    fn subscribe_to_jobs(&self) -> JobEventReceiver {
        self.inner.subscribe_to_jobs()
    }
    fn original_path_for_trash_id(&self, _trash_id: TrashId) -> Option<PathBuf> {
        None
    }
    async fn restore(&self, _trash_id: TrashId) -> std::result::Result<PathBuf, TrashRestoreError> {
        Err(TrashRestoreError::Unknown {
            description: "o Agents Notes não pôs isso no Lixo".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The conflict guard's test of "is this change our own": the bound file, unchanged, or a
    /// save under way is ours; a replacement or a rewrite in place is another program's.
    #[gpui::test]
    fn only_the_bound_file_or_a_save_under_way_is_ours(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let note = dir.path().canonicalize().expect("real").join("Nota.md");
        std::fs::write(&note, "um\n").expect("note");
        let fs = NotesFs::new(::fs::RealFs::new(None, cx.executor()), []);
        assert!(!fs.holds_bound_file(&note), "nothing was read yet");

        fs.bind(note.clone(), FileBinding::destination(&note).expect("bind"));
        assert!(fs.holds_bound_file(&note));

        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&note, "dois\n").expect("rewrite in place");
        assert!(
            !fs.holds_bound_file(&note),
            "a rewrite in place is not ours"
        );

        fs.bind(note.clone(), FileBinding::destination(&note).expect("bind"));
        let other = note.with_file_name("outro.tmp");
        std::fs::write(&other, "três\n").expect("other");
        std::fs::rename(&other, &note).expect("replace");
        assert!(!fs.holds_bound_file(&note), "a replacement is not ours");

        fs.saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(note.clone());
        assert!(fs.holds_bound_file(&note), "a save under way is ours");
    }
}
