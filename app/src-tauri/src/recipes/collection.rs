//! «Коллекции Nexus», stage E1 «Открыть коллекцию» (design note `docs\notes\collections-import-design.md`):
//! `getCollectionInfo` — one public GraphQL request, no key, nothing written; `importCollection` —
//! the click is the consent: the revision again, its own archive (one file, with the stored key,
//! task «collection-import»), `collection.json`, the bundled files, INI tweaks and binary patches unpacked, the
//! recipe written ([`super::collection_recipe`]) into `<instance>\dxmod\collections\<slug>-r<n>\`
//! next to the archive; `cancelCollectionImport`.
//!
//! Nothing of the build is touched: no mod folder, profile, list or Downloads (MO2 may run). The
//! work goes on in a hidden folder next to the target, which replaces the target only at the end;
//! a cancel or an error removes it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

use doryx_core::text::eq_fold;
use doryx_install::archive::ArchiveSource;
use doryx_install::source::{ModSource, norm};
use doryx_nexus::collections::{self as nc, Fetched, Lookup, RevisionInfo};
use doryx_nexus::NexusError;

use super::collection_recipe::{self as conv, BUNDLED_DIR, INI_TWEAKS_DIR, Meta, PATCHES_DIR};
use super::export::safe_file_name;
use super::scan::runtime_of;
use crate::api::{
    CollectionImport, CollectionImportOptions, CollectionInfo, CollectionStatus, RecipeInstallGame,
    TaskOutcome,
};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Task of `importCollection`.
pub const TASK: &str = "collection-import";
/// The folder inside `<instance>\dxmod`.
pub const DIR: &str = "collections";
/// The collection's own archive inside its folder.
pub const ARCHIVE: &str = "collection.7z";
pub const NOT_COLLECTION: &str = nc::NOT_COLLECTION;
pub const OFFLINE: &str = "Nexus не отвечает: проверьте интернет и попробуйте ещё раз.";
pub const BUSY: &str = "Импорт коллекции уже идёт.";
pub const CANCELLED: &str = "Импорт коллекции отменён.";
pub const RETRACTED: &str = "Эту ревизию автор отозвал: Nexus её больше не отдаёт. Откройте последнюю ревизию коллекции.";
pub const NO_KEY: &str = "Чтобы скачать коллекцию, подключите аккаунт Nexus: вставьте личный ключ API в «Настройки → Nexus Mods».";
pub const NO_JSON: &str = "В архиве коллекции нет collection.json: это не коллекция Nexus или архив повреждён.";
pub const NO_ARCHIVE_LINK: &str = "Nexus не дал ссылку на архив этой ревизии. Попробуйте позже или откройте последнюю ревизию.";
/// Most bytes of `collection.json`.
const MAX_JSON: u64 = 64 << 20;

/// «Коллекция «x» не найдена на Nexus. Проверьте ссылку.»
pub fn not_found(slug: &str) -> String {
    format!("Коллекция «{slug}» не найдена на Nexus. Проверьте ссылку.")
}

/// «Это коллекция другой игры (x). …»
pub fn other_game(domain: &str) -> String {
    format!("Это коллекция другой игры ({domain}). DXMod открывает коллекции Skyrim Special Edition.")
}

/// The running import and the cancels asked for.
#[derive(Default)]
pub struct CollectionRuntime {
    busy: Mutex<()>,
    /// Cancels asked for so far: an import ends when one came after its command started.
    cancels: AtomicU64,
    /// The running import's flag.
    running: Mutex<Option<Arc<AtomicBool>>>,
}

/// A Nexus error as the window says it: no connection in the demo's words, the rest as they are.
fn nexus_err(e: NexusError) -> AppError {
    match e {
        NexusError::Offline | NexusError::Timeout => AppError::new(OFFLINE),
        e => AppError::from(e),
    }
}

/// This build's game against the collection's versions (any of them matching is the same game).
pub fn game_check(this: Option<&str>, versions: &[String]) -> RecipeInstallGame {
    let this = this.map(str::trim).filter(|s| !s.is_empty());
    let theirs: Vec<String> = versions.iter().filter_map(|v| runtime_of(Some(v))).collect();
    let same_version = |a: &str, b: &str| match (crate::starter::version_triplet(a), crate::starter::version_triplet(b)) {
        (Some(x), Some(y)) => x == y,
        _ => eq_fold(a, b),
    };
    let (same, note) = match (this, theirs.is_empty()) {
        (_, true) => (None, Some("Автор не указал версию игры.".to_string())),
        (None, false) => (
            None,
            Some(format!(
                "Версия вашей игры не определена: сверить с коллекцией ({}) нельзя.",
                theirs.join(", ")
            )),
        ),
        (Some(t), false) => {
            let same = theirs.iter().any(|v| same_version(t, v));
            (
                Some(same),
                (!same).then(|| {
                    format!(
                        "Коллекция сделана на игре {}, у вас {t}: DLL-моды (SKSE) могут не заработать.",
                        theirs.join(", ")
                    )
                }),
            )
        }
    };
    RecipeInstallGame {
        runtime: this.map(str::to_string),
        same,
        note,
    }
}

fn status_of(s: &str) -> CollectionStatus {
    match s {
        "published" => CollectionStatus::Published,
        "draft" => CollectionStatus::Draft,
        "retracted" => CollectionStatus::Retracted,
        _ => CollectionStatus::Unknown,
    }
}

/// Removes a folder of the import's own (the work folder, an old copy) unless disarmed.
struct DirGuard(Option<PathBuf>);

impl Drop for DirGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Forgets the running import's flag at the end.
struct Running<'a>(&'a CollectionRuntime);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) = None;
    }
}

static WORK: AtomicU64 = AtomicU64::new(0);

/// `12,3 МБ`.
fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0)).replace('.', ",")
}

impl Core {
    /// The domain, slug and revision of a link; a bare slug is of the open build's game
    /// (Skyrim Special Edition). Rejects a text that is no collection link, another game.
    fn collection_ref(&self, link: &str) -> AppResult<(String, String, Option<u32>)> {
        let r = nc::parse_collection_link(link).ok_or_else(|| AppError::new(NOT_COLLECTION))?;
        let domain = r.domain.unwrap_or_else(|| doryx_nexus::GAME_DOMAIN.to_string());
        if !domain.eq_ignore_ascii_case(doryx_nexus::GAME_DOMAIN) {
            return Err(AppError::new(other_game(&domain)));
        }
        Ok((domain, r.slug, r.revision))
    }

    /// The revision through the public query; rejects an unknown slug or revision, no network.
    fn collection_lookup(&self, domain: &str, slug: &str, revision: Option<u32>) -> AppResult<RevisionInfo> {
        let cfg = self.nexus.client_config();
        match nc::collection_revision(&cfg, domain, slug, revision).map_err(nexus_err)? {
            Lookup::Found(i) => Ok(*i),
            Lookup::NotFound => {
                // An unknown revision of a known collection says so.
                if let Some(n) = revision
                    && let Ok(Lookup::Found(latest)) = nc::collection_revision(&cfg, domain, slug, None)
                {
                    let name = if latest.name.is_empty() { slug } else { &latest.name };
                    return Err(AppError::new(format!("У коллекции «{name}» нет ревизии {n}.")));
                }
                Err(AppError::new(not_found(slug)))
            }
        }
    }

    fn collection_info_of(&self, domain: &str, slug: &str, asked: Option<u32>, i: &RevisionInfo) -> CollectionInfo {
        let runtime = self
            .with_session(|s| Ok(runtime_of(crate::starter::session_runtime(s).game_version.as_deref())))
            .ok()
            .flatten();
        CollectionInfo {
            domain: domain.to_string(),
            slug: slug.to_string(),
            revision: asked.unwrap_or(i.revision),
            latest_revision: i.latest,
            status: status_of(&i.status),
            name: if i.name.is_empty() { slug.to_string() } else { i.name.clone() },
            author: i.author.clone(),
            summary: i.summary.clone(),
            url: nc::page_url(domain, slug),
            adult: i.adult,
            game_versions: i.game_versions.clone(),
            game: game_check(runtime.as_deref(), &i.game_versions),
            mods: i.mods,
            optional_mods: i.optional_mods,
            total_bytes: i.total_size,
            install_notes: i.install_notes.clone(),
            premium: self.nexus_premium_known(),
        }
    }

    /// `getCollectionInfo`: read-only, one public GraphQL request (two when a revision is not
    /// found: the latest names the collection), no key.
    pub fn get_collection_info(&self, link: &str) -> AppResult<CollectionInfo> {
        self.wait_ready();
        let (domain, slug, revision) = self.collection_ref(link)?;
        let i = self.collection_lookup(&domain, &slug, revision)?;
        self.log(&format!(
            "collections: {domain}/{slug} revision {} ({}, {} + {} optional mods)",
            i.revision, i.status, i.mods, i.optional_mods
        ));
        Ok(self.collection_info_of(&domain, &slug, revision, &i))
    }

    /// The moment an import's command starts: a cancel after it stops that import.
    pub fn collection_import_ticket(&self) -> u64 {
        self.recipes.collection.cancels.load(Ordering::SeqCst)
    }

    /// `cancelCollectionImport`: a running import stops (at the next chunk); nothing half-made stays.
    pub fn cancel_collection_import(&self) {
        let rt = &self.recipes.collection;
        rt.cancels.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = lock(&rt.running).as_ref() {
            f.store(true, Ordering::SeqCst);
        }
    }

    /// `importCollection`.
    pub fn import_collection(&self, opts: &CollectionImportOptions) -> AppResult<CollectionImport> {
        self.import_collection_since(opts, self.collection_import_ticket())
    }

    /// [`Core::import_collection`] whose command started at `ticket`.
    pub fn import_collection_since(&self, opts: &CollectionImportOptions, ticket: u64) -> AppResult<CollectionImport> {
        self.wait_ready();
        let rt = &self.recipes.collection;
        if rt.cancels.load(Ordering::SeqCst) != ticket {
            return Err(AppError::new(CANCELLED));
        }
        let _busy = match rt.busy.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(AppError::new(BUSY)),
        };
        let flag = Arc::new(AtomicBool::new(false));
        *lock(&rt.running) = Some(flag.clone());
        let _running = Running(rt);
        if rt.cancels.load(Ordering::SeqCst) != ticket {
            flag.store(true, Ordering::SeqCst);
        }
        let cancelled = || flag.load(Ordering::SeqCst);
        let task = self
            .events
            .task_with_outcome(TASK, "Скачивание коллекции", TaskOutcome::Failed)
            .cancelled_by(&flag);
        let done = self.import_collection_into(opts, &task, &flag);
        match &done {
            Ok(r) => {
                task.set_final_detail(Some(r.recipe.clone()));
                task.set_outcome(Some(TaskOutcome::Done));
            }
            Err(_) if cancelled() => task.set_outcome(Some(TaskOutcome::Cancelled)),
            Err(_) => {}
        }
        match done {
            Err(_) if cancelled() => Err(AppError::new(CANCELLED)),
            other => other,
        }
    }

    fn import_collection_into(
        &self,
        opts: &CollectionImportOptions,
        task: &crate::events::TaskGuard<'_>,
        flag: &AtomicBool,
    ) -> AppResult<CollectionImport> {
        let cancelled = || flag.load(Ordering::SeqCst);
        let stop = || if cancelled() { Err(AppError::new(CANCELLED)) } else { Ok(()) };
        let (domain, slug, _) = self.collection_ref(&opts.link)?;
        let dxmod = self.with_session(|s| Ok(crate::recovery::instance_data_dir(&s.instance)))?;
        // The key first: without it the archive cannot be had.
        let client = match self.nexus_client_raw() {
            Ok(c) => c,
            Err(NexusError::NoKey) => return Err(AppError::new(NO_KEY)),
            Err(e) => return Err(e.into()),
        };
        // What earlier imports left behind (a crash): no import of this process runs now.
        let root = dxmod.join(DIR);
        let swept = sweep_work_folders(&root);
        if swept > 0 {
            self.log(&format!("collections: removed {swept} folder(s) left by earlier imports in {}", root.display()));
        }
        task.progress(Some(0.0), Some("Сведения о коллекции".into()));
        let i = self.collection_lookup(&domain, &slug, Some(opts.revision))?;
        let info = self.collection_info_of(&domain, &slug, Some(opts.revision), &i);
        if info.status == CollectionStatus::Retracted {
            return Err(AppError::new(RETRACTED));
        }
        let link = i.download_link.clone().ok_or_else(|| AppError::new(NO_ARCHIVE_LINK))?;
        stop()?;
        let uri = client.collection_archive_uri(&link).map_err(nexus_err)?;
        stop()?;

        // The work folder, next to the target.
        std::fs::create_dir_all(&root)
            .map_err(|e| AppError::new(format!("Папка коллекций не создана: {} — {e}", root.display())))?;
        let folder = format!("{slug}-r{}", opts.revision);
        let target = root.join(&folder);
        let work = root.join(format!(".{folder}.dxmod-tmp.{}.{}", std::process::id(), WORK.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&work)
            .map_err(|e| AppError::new(format!("Папка коллекции не создана: {} — {e}", work.display())))?;
        let mut work_guard = DirGuard(Some(work.clone()));

        // The archive.
        let part = work.join(format!("{ARCHIVE}.part"));
        let agent = self.nexus.client_config().user_agent();
        let mut last = std::time::Instant::now();
        let fetched = nc::download_archive(&agent, &uri, &part, &cancelled, &mut |done, total| {
            if last.elapsed().as_millis() < 100 && total.is_none_or(|t| done < t) {
                return;
            }
            last = std::time::Instant::now();
            let f = total.map(|t| 0.7 * done as f64 / t.max(1) as f64);
            let detail = match total {
                Some(t) => format!("{} из {} МБ", mb(done), mb(t)),
                None => format!("{} МБ", mb(done)),
            };
            task.progress(f, Some(detail));
        })
        .map_err(nexus_err)?;
        if fetched == Fetched::Cancelled {
            return Err(AppError::new(CANCELLED));
        }
        let archive = work.join(ARCHIVE);
        std::fs::rename(&part, &archive)
            .map_err(|e| AppError::new(format!("Архив коллекции не сохранён: {} — {e}", archive.display())))?;
        stop()?;

        // What the recipe needs from it.
        task.progress(Some(0.72), Some("Перевод в рецепт: чтение collection.json".into()));
        let src = ArchiveSource::open(&archive).map_err(|e| AppError::new(format!("Архив коллекции не открылся: {e}")))?;
        let lower = |p: &str, dir: &str| norm(p).starts_with(&format!("{}/", dir.to_lowercase()));
        let mut only: HashSet<String> = HashSet::new();
        let mut json_path = None;
        let mut patch_files = 0usize;
        for f in src.files() {
            let n = norm(&f.path);
            if n == "collection.json" {
                if f.size > MAX_JSON {
                    return Err(AppError::new("Архив коллекции повреждён: collection.json слишком большой."));
                }
                json_path = Some(f.path.clone());
                only.insert(n);
            } else if lower(&f.path, BUNDLED_DIR) || lower(&f.path, INI_TWEAKS_DIR) {
                only.insert(n);
            } else if lower(&f.path, PATCHES_DIR) {
                // E4: carried into the recipe with their mods.
                patch_files += 1;
                only.insert(n);
            }
        }
        let json_path = json_path.ok_or_else(|| AppError::new(NO_JSON))?;
        let staging = work.join("unpacked");
        src.extract(
            &staging,
            Some(&only),
            &|done, total| task.progress(Some(0.72 + 0.08 * done as f64 / total.max(1) as f64), Some("Перевод в рецепт: распаковка".into())),
            flag,
        )
        .map_err(|e| if cancelled() { AppError::new(CANCELLED) } else { AppError::new(format!("Архив коллекции не распакован: {e}")) })?;
        drop(src);
        let original = std::fs::read(staging.join(&json_path))
            .map_err(|e| AppError::new(format!("collection.json не прочитан: {e}")))?;
        let coll: serde_json::Value = serde_json::from_slice(original.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&original))
            .map_err(|e| AppError::new(format!("Архив коллекции повреждён: collection.json не читается ({e}).")))?;
        stop()?;

        let meta = Meta {
            domain: domain.clone(),
            slug: slug.clone(),
            revision: opts.revision,
            url: info.url.clone(),
            adult: i.adult,
            name: info.name.clone(),
            author: info.author.clone(),
            game_versions: i.game_versions.clone(),
        };
        let converted = conv::convert(&coll, &meta, &staging, opts.optional, patch_files).map_err(AppError::new)?;
        let file_name = safe_file_name(&converted.json.name);
        task.progress(Some(0.82), Some("Запись рецепта".into()));
        conv::write(&converted, &original, &work.join(&file_name), &cancelled, &|f| {
            task.progress(Some(0.82 + 0.16 * f), Some("Запись рецепта".into()));
        })
        .map_err(|e| if cancelled() { AppError::new(CANCELLED) } else { AppError::new(e) })?;
        let _ = std::fs::remove_dir_all(&staging);
        stop()?;

        // The work folder becomes the collection's folder (an older import of it is replaced).
        let old = root.join(format!(".{folder}.dxmod-old.{}.{}", std::process::id(), WORK.fetch_add(1, Ordering::Relaxed)));
        let had = target.exists();
        if had {
            crate::timeline::store::durable_rename_dir(&target, &old)
                .map_err(|e| AppError::new(format!("Папка прежнего импорта этой ревизии занята другой программой: {} — {e}", target.display())))?;
        }
        let old_guard = DirGuard(had.then(|| old.clone()));
        if let Err(e) = crate::timeline::store::durable_rename_dir(&work, &target) {
            if had {
                let _ = crate::timeline::store::durable_rename_dir(&old, &target);
                std::mem::forget(old_guard);
            }
            return Err(AppError::new(format!("Папка коллекции не записана: {} — {e}", target.display())));
        }
        work_guard.0 = None;
        drop(old_guard);
        let recipe = target.join(&file_name);
        self.log(&format!(
            "collections: imported {domain}/{slug} r{} ({} lines, {} rules, {} cycles) into {}",
            opts.revision,
            converted.converted.mods,
            converted.converted.rules,
            converted.converted.cycles.len(),
            recipe.display()
        ));
        Ok(CollectionImport {
            info,
            recipe: recipe.display().to_string(),
            archive: target.join(ARCHIVE).display().to_string(),
            converted: converted.converted,
            warnings: converted.warnings,
        })
    }

}

/// The hidden work and old-copy folders an import leaves only while it runs.
pub fn is_work_folder(p: &Path) -> bool {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .is_some_and(|n| n.starts_with('.') && (n.contains(".dxmod-tmp.") || n.contains(".dxmod-old.")))
}

/// The process that made a work folder (`.<folder>.dxmod-tmp.<pid>.<n>`).
fn work_folder_pid(p: &Path) -> Option<u32> {
    let name = p.file_name()?.to_string_lossy().into_owned();
    let mut parts = name.rsplit('.');
    parts.next()?;
    parts.next()?.parse().ok()
}

/// Another process that is still running (another DXMod's import may be going on).
fn other_process_running(pid: u32) -> bool {
    pid != std::process::id() && crate::pulse::tail::GameProcess::open(pid).is_some_and(|p| p.exited().is_none())
}

/// Removes the work / old-copy folders earlier imports left behind (a crash, a killed DXMod):
/// only folders directly inside `root` (`<instance>\dxmod\collections`) that [`is_work_folder`]
/// knows, one by one, never through a link; a folder of another process still running is left.
/// Called while this process runs no import (the import lock is held, the new work folder not made
/// yet). Errors are ignored. Returns how many were removed.
pub fn sweep_work_folders(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    let mut removed = 0;
    for e in entries.flatten() {
        let p = e.path();
        if p.parent() != Some(root) || !is_work_folder(&p) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        if work_folder_pid(&p).is_some_and(other_process_running) {
            continue;
        }
        if std::fs::remove_dir_all(&p).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_of_a_collection() {
        let g = game_check(Some("1.6.1170"), &["1.6.1170.0".into()]);
        assert_eq!((g.same, g.note), (Some(true), None));
        let g = game_check(Some("1.6.1170"), &["1.6.640.0".into()]);
        assert_eq!(g.same, Some(false));
        assert_eq!(g.note.as_deref(), Some("Коллекция сделана на игре 1.6.640, у вас 1.6.1170: DLL-моды (SKSE) могут не заработать."));
        let g = game_check(Some("1.6.1170"), &["1.6.640".into(), "1.6.1170".into()]);
        assert_eq!(g.same, Some(true));
        let g = game_check(Some("1.6.1170"), &[]);
        assert_eq!((g.same, g.note.as_deref()), (None, Some("Автор не указал версию игры.")));
        let g = game_check(None, &["1.6.1170.0".into()]);
        assert_eq!(g.same, None);
        assert!(g.note.unwrap().starts_with("Версия вашей игры не определена"));
        assert_eq!(status_of("retracted"), CollectionStatus::Retracted);
        assert_eq!(status_of("under_moderation"), CollectionStatus::Unknown);
        assert_eq!(mb(1_887_437), "1,8");
        assert!(is_work_folder(Path::new(r"D:\i\dxmod\collections\.abc-r1.dxmod-tmp.12.0")));
        assert!(!is_work_folder(Path::new(r"D:\i\dxmod\collections\abc-r1")));
    }
}
