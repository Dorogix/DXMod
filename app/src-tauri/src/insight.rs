//! What a mod needs and where it belongs (crate `doryx-insight`): `getModRequirements`,
//! `getAutoSections` / `setAutoSections`, and the hooks the install flow calls.
//!
//! Hooks for `install.rs` (all take the session briefly and do the file reads outside it):
//! * [`Core::analyze_insight`]: `analyzeArchive` / the FOMOD summary. `files` are the
//!   destination paths inside the new mod folder (`SKSE/Plugins/x.dll`, `Root/...`) with sizes,
//!   `read` returns a destination file's bytes (plugins may be only their header). Returns the
//!   requirements checked against the build and the automatic section (`SectionTarget`).
//! * [`Core::prepare_section`]: `installMod`, after the files are in place and before the mod
//!   is put into the lists, **while holding the guard of `begin_list_write`**. Resolves
//!   `InstallRequest.section` (`None` = automatic: classify the installed folder, settings,
//!   `""` = none, a name = that section, created if missing), creates the separator when needed
//!   (MO2 checked and the profile backed up first, then the folder, then `modlist.txt`; a
//!   folder made here is removed again if the list write fails) and returns the priority to
//!   insert the new mod at (`section_target` of `place_installed`: the end of the section,
//!   above the generator outputs). Smart sort's high-confidence rules then apply as usual. If
//!   the install then fails to place the mod, [`Core::undo_created_section`] takes the new
//!   separator out again.
//! * [`Core::analyze_plan`]: the same for an install plan read from an archive or an extracted
//!   FOMOD session (the files insight reads are prefetched in one `read_many`).
//! * [`Core::mod_requirements_now`]: `InstallResult.requirements` (re-checked after install,
//!   without waiting for the new conflict index).
//! * [`Core::apply_section`]: moves an existing mod to the end of a section (creating it).
//!
//! The auto-section settings are kept per instance in DXMod's `settings.json`.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use doryx_core::text::eq_fold;
use doryx_core::walk::WalkOptions;
use doryx_core::{ConflictIndex, ModKind};
pub use doryx_insight::{
    AutoSectionsSettings, NexusMeta, Requirement, SectionMapEntry, SectionTarget,
};
use doryx_insight::{BuildView, files, sections};
use doryx_sort::mods::ModsContext;

use crate::error::{AppError, AppResult};
use crate::state::{Core, Session};

/// How long `getModRequirements` waits for a conflict index of the current mod list before it
/// checks files on disk instead.
const INDEX_WAIT: Duration = Duration::from_secs(10);

/// What [`Core::prepare_section`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectionPlacement {
    /// Display name of the section the mod goes to (`InstallResult.section`).
    pub section: Option<String>,
    /// The separator was created now (`InstallResult.sectionCreated`).
    pub created: bool,
    /// Priority to insert the new mod at (before the item there), for `place_installed`.
    pub target: Option<usize>,
    /// The separator this call put into the list, to take it out again with
    /// [`Core::undo_created_section`] when a later install step fails.
    pub separator: Option<CreatedSeparator>,
}

/// A separator [`Core::prepare_section`] added to the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedSeparator {
    /// Folder name (`<Name>_separator`).
    pub folder: String,
    /// The folder did not exist before (only then may an undo delete it).
    pub folder_made: bool,
}

/// The build as `doryx-insight` sees it. The conflict index is used when it was built for the
/// current list, or with `stale_ok` also an older one (right after an install: the new mod is
/// missing from it, which is what an analysis of that mod wants anyway).
pub(crate) fn build_view(s: &Session, stale_ok: bool) -> BuildView {
    let index = s
        .index
        .clone()
        .filter(|_| stale_ok || s.index_generation == s.generation);
    BuildView::from_profile(
        &s.instance,
        &s.profile,
        &s.plugins,
        index,
        s.game_version.as_deref(),
    )
}

/// First item of the bottom block of generator outputs in the session's list.
fn output_block(s: &Session, locked: &[String]) -> Option<usize> {
    let empty;
    let index: &ConflictIndex = match &s.index {
        Some(ix) if s.index_generation == s.generation => ix,
        _ => {
            empty = ConflictIndex::build(Vec::new(), &WalkOptions::default());
            &empty
        }
    };
    let ctx = ModsContext {
        instance: &s.instance,
        profile: &s.profile,
        conflicts: index,
        plugins: Some(&s.plugins),
        locked,
        rules: &[],
    };
    doryx_sort::mods::shared::output_block_start(&ctx)
}

impl Core {
    /// The auto-section settings of the session's instance (defaults: on, create missing).
    fn auto_sections_of(&self, s: &Session) -> AutoSectionsSettings {
        self.settings
            .read(|st| {
                st.instance(&s.instance.dir)
                    .and_then(|i| i.auto_sections.clone())
            })
            .unwrap_or_default()
    }

    /// `getAutoSections`: one map entry per category, the user's choices kept.
    pub fn get_auto_sections(&self) -> AppResult<AutoSectionsSettings> {
        self.wait_ready();
        self.with_session(|s| Ok(self.auto_sections_of(s).normalized()))
    }

    /// `setAutoSections`.
    pub fn set_auto_sections(&self, settings: AutoSectionsSettings) -> AppResult<()> {
        self.wait_ready();
        let dir = self.with_session(|s| Ok(s.instance.dir.clone()))?;
        let normalized = settings.normalized();
        self.settings
            .update(|st| st.instance_mut(&dir).auto_sections = Some(normalized))
    }

    /// `getModRequirements`: what the mod needs, checked against the active build. Separators
    /// and game files have none. Waits up to 10 s for the conflict index of the current list,
    /// then checks files on disk.
    pub fn get_mod_requirements(&self, id: u32) -> AppResult<Vec<Requirement>> {
        self.wait_ready();
        let name = self.with_session(|s| {
            s.ids
                .name(id)
                .map(str::to_owned)
                .ok_or_else(|| AppError::new("Мод не найден (список устарел, обновите его)"))
        })?;
        self.mod_requirements(&name)
    }

    /// Requirements of the mod folder `name` (case-insensitive), e.g. right after an install.
    pub fn mod_requirements(&self, name: &str) -> AppResult<Vec<Requirement>> {
        self.wait_ready();
        let start = Instant::now();
        let (build, dir, folder, nexus_id) = loop {
            let got = self.with_session(|s| {
                let m = s
                    .profile
                    .mods
                    .iter()
                    .find(|m| eq_fold(&m.name, name))
                    .ok_or_else(|| AppError::new(format!("Мод «{name}» не найден в списке")))?;
                let fresh = s.index.is_some() && s.index_generation == s.generation;
                let ready = fresh || start.elapsed() > INDEX_WAIT;
                let dir = match (m.kind, &m.path) {
                    (ModKind::Regular, Some(p)) => Some(p.clone()),
                    _ => None,
                };
                Ok(ready.then(|| (build_view(s, !fresh), dir, m.name.clone(), skyrim_mod_id(m))))
            })?;
            match got {
                Some(v) => break v,
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let Some(dir) = dir else {
            return Ok(Vec::new());
        };
        // Loose files plus the scripts inside the mod's root archives (every one: the mod may
        // not be enabled yet).
        let mf = files::ModFiles::open(&dir, files::list_mod_files(&dir));
        let read = |rel: &str| files::read_mod_file(&dir, rel);
        Ok(doryx_insight::requirements_in(
            &mf,
            &read,
            &build,
            Some(&folder),
            &declared_needs(nexus_id),
        ))
    }

    /// Requirements of the mod folder `name` right now: the latest conflict index is used even
    /// when it predates the last list change (for `InstallResult.requirements`).
    pub fn mod_requirements_now(&self, name: &str) -> AppResult<Vec<Requirement>> {
        self.wait_ready();
        let (build, dir, folder, nexus_id) = self.with_session(|s| {
            let m = s
                .profile
                .mods
                .iter()
                .find(|m| eq_fold(&m.name, name))
                .ok_or_else(|| AppError::new(format!("Мод «{name}» не найден в списке")))?;
            let dir = match (m.kind, &m.path) {
                (ModKind::Regular, Some(p)) => Some(p.clone()),
                _ => None,
            };
            Ok((build_view(s, true), dir, m.name.clone(), skyrim_mod_id(m)))
        })?;
        let Some(dir) = dir else {
            return Ok(Vec::new());
        };
        // Loose files plus the scripts inside the mod's root archives (every one: the mod may
        // not be enabled yet).
        let mf = files::ModFiles::open(&dir, files::list_mod_files(&dir));
        let read = |rel: &str| files::read_mod_file(&dir, rel);
        Ok(doryx_insight::requirements_in(
            &mf,
            &read,
            &build,
            Some(&folder),
            &declared_needs(nexus_id),
        ))
    }

    /// [`Core::analyze_insight`] for an install plan read from `src` (an archive or an
    /// extracted FOMOD session): the planned destinations with their sizes, and the contents
    /// insight reads (`doryx_insight::files::content_limit`) prefetched in one `read_many`
    /// when `read_contents` (cheap for zip / non-solid 7z / extracted folders). Without it only
    /// paths are used (masters and scripts are then checked after the install). Never fails:
    /// a problem is logged and gives no requirements and no section.
    pub fn analyze_plan(
        &self,
        src: &dyn doryx_install::source::ModSource,
        plan: &doryx_install::plan::InstallPlan,
        mod_name: &str,
        nexus: Option<NexusMeta>,
        read_contents: bool,
    ) -> (Vec<Requirement>, Option<SectionTarget>) {
        use doryx_install::source::norm;
        let sizes: std::collections::HashMap<String, u64> = src
            .files()
            .iter()
            .map(|e| (norm(&e.path), e.size))
            .collect();
        let resolved = plan.resolved();
        let files: Vec<(String, u64)> = resolved
            .iter()
            .map(|f| {
                (
                    f.dest.clone(),
                    sizes.get(&norm(&f.source)).copied().unwrap_or(0),
                )
            })
            .collect();
        let mut contents: std::collections::HashMap<String, Vec<u8>> =
            std::collections::HashMap::new();
        if read_contents {
            let wanted: Vec<(&str, &str)> = resolved
                .iter()
                .zip(&files)
                .filter(|(_, (dest, size))| {
                    files::content_limit(dest).is_some_and(|max| *size <= max)
                })
                .map(|(f, _)| (f.dest.as_str(), f.source.as_str()))
                .collect();
            let sources: Vec<&str> = wanted.iter().map(|w| w.1).collect();
            for ((dest, _), data) in wanted.iter().zip(src.read_many(&sources)) {
                if let Ok(d) = data {
                    contents.insert(norm(dest), d);
                }
            }
        }
        let read = |rel: &str| contents.get(&norm(rel)).cloned();
        match self.analyze_insight(&files, &read, mod_name, nexus) {
            Ok(v) => v,
            Err(e) => {
                self.log(&format!("insight: analysis of «{mod_name}» failed: {e}"));
                (Vec::new(), None)
            }
        }
    }

    /// Install analysis: requirements of the files about to be installed as `mod_name` and
    /// the automatic section (`None` when auto sections are off or the category is never
    /// sectioned). `files`: destination paths inside the mod folder with sizes; `read`: their
    /// bytes. `nexus`: the download's `.meta` (`category`, `modID`).
    pub fn analyze_insight(
        &self,
        files: &[(String, u64)],
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        mod_name: &str,
        nexus: Option<NexusMeta>,
    ) -> AppResult<(Vec<Requirement>, Option<SectionTarget>)> {
        self.wait_ready();
        let (build, sections, settings) = self.with_session(|s| {
            Ok((
                build_view(s, true),
                sections::sections_of(&s.profile.mods),
                self.auto_sections_of(s),
            ))
        })?;
        let declared = declared_needs(nexus.as_ref().and_then(|n| n.mod_id));
        let reqs =
            doryx_insight::requirements_declared(files, read, &build, Some(mod_name), &declared);
        let category = doryx_insight::classify(files, read, nexus, mod_name);
        let target = doryx_insight::match_section(&category, &sections, &settings);
        Ok((reqs, target))
    }

    /// Install hook (see the module docs): the section for the freshly installed `mod_name`
    /// (folder `mod_dir`, not in the session's list yet) and the priority to insert it at.
    /// `request` is `InstallRequest.section`. A mod already in the list (replace / merge)
    /// keeps its place. Call while holding the guard of `begin_list_write`.
    pub fn prepare_section(
        self: &Arc<Self>,
        mod_name: &str,
        mod_dir: &Path,
        request: Option<&str>,
        nexus: Option<NexusMeta>,
    ) -> AppResult<SectionPlacement> {
        self.wait_ready();
        let (exists, settings) = self.with_session(|s| {
            Ok((
                s.profile.mods.iter().any(|m| eq_fold(&m.name, mod_name)),
                self.auto_sections_of(s),
            ))
        })?;
        if exists {
            return Ok(SectionPlacement::default());
        }
        let wanted = match request.map(str::trim) {
            Some("") => return Ok(SectionPlacement::default()),
            Some(name) => name.to_owned(),
            None => {
                if !settings.enabled {
                    return Ok(SectionPlacement::default());
                }
                let mut list = files::list_mod_files(mod_dir);
                list.extend(files::archive_entries(mod_dir, &list));
                let read = |rel: &str| files::read_mod_file(mod_dir, rel);
                let category = doryx_insight::classify(&list, &read, nexus, mod_name);
                let sections = self.with_session(|s| Ok(sections::sections_of(&s.profile.mods)))?;
                match doryx_insight::match_section(&category, &sections, &settings) {
                    Some(t) => t.section,
                    None => return Ok(SectionPlacement::default()),
                }
            }
        };
        self.place_section(&wanted, None)
    }

    /// Takes the separator [`Core::prepare_section`] just created for `mod_name` out of the
    /// list again (and its folder, when that call made it and it still holds only MO2's new
    /// `meta.ini`) after a later install step failed, so the failed install leaves no empty
    /// section behind. Nothing is undone when the list already holds the mod (it sits in that
    /// section) or MO2 runs; then list and folder stay consistent. Call while holding the guard
    /// of `begin_list_write`. Returns whether the separator was taken out.
    pub(crate) fn undo_created_section(
        self: &Arc<Self>,
        mod_name: &str,
        sep: &CreatedSeparator,
    ) -> bool {
        let undone = self.with_session_mut(|s| {
            if s.profile.mods.iter().any(|m| eq_fold(&m.name, mod_name)) {
                return Ok(false);
            }
            let Some(at) = s
                .profile
                .mods
                .iter()
                .position(|m| m.is_separator && eq_fold(&m.name, &sep.folder))
            else {
                return Ok(false);
            };
            s.instance.ensure_mo2_not_running()?;
            let mut mods = s.profile.mods.clone();
            mods.remove(at);
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.instance.write_modlist(&s.profile.name, &mods)?;
            s.profile.mods = mods;
            s.generation += 1;
            s.rebuild_plugins();
            Ok(true)
        });
        match undone {
            Ok(true) => {
                if sep.folder_made {
                    let mods_dir = self.with_session(|s| Ok(s.instance.paths.mods.clone()));
                    if let Ok(dir) = mods_dir
                        && !sections::remove_section_folder(&dir, &sep.folder)
                    {
                        self.log(&format!(
                            "auto sections: folder of «{}» kept (not empty)",
                            sep.folder
                        ));
                    }
                }
                self.log(&format!("auto sections: «{}» taken out again", sep.folder));
                self.events.mods_changed();
                self.request_rebuild();
                true
            }
            Ok(false) => false,
            Err(e) => {
                self.log(&format!(
                    "auto sections: «{}» kept after a failed install: {e}",
                    sep.folder
                ));
                false
            }
        }
    }

    /// Moves the existing mod `mod_name` to the end of a section: `request` `None` =
    /// automatic (classification + settings), `""` = nothing, a name = that section (created
    /// if missing). A mod locked in DXMod stays where it is. Returns `(section, created)`.
    pub fn apply_section(
        self: &Arc<Self>,
        mod_name: &str,
        request: Option<&str>,
    ) -> AppResult<(Option<String>, bool)> {
        self.wait_ready();
        let _guard = self.begin_list_write()?;
        let (dir, meta, settings, locked) = self.with_session(|s| {
            let m = s
                .profile
                .mods
                .iter()
                .find(|m| eq_fold(&m.name, mod_name) && m.kind == ModKind::Regular)
                .ok_or_else(|| AppError::new(format!("Мод «{mod_name}» не найден в списке")))?;
            let locked = self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name)
                    .is_some_and(|p| p.locked_mods.iter().any(|l| eq_fold(l, mod_name)))
            });
            Ok((
                m.path.clone(),
                m.meta.as_ref().map(nexus_meta_of),
                self.auto_sections_of(s),
                locked,
            ))
        })?;
        if locked {
            return Ok((None, false));
        }
        let wanted = match request.map(str::trim) {
            Some("") => return Ok((None, false)),
            Some(name) => name.to_owned(),
            None => {
                let Some(dir) = dir.filter(|_| settings.enabled) else {
                    return Ok((None, false));
                };
                let mut list = files::list_mod_files(&dir);
                list.extend(files::archive_entries(&dir, &list));
                let read = |rel: &str| files::read_mod_file(&dir, rel);
                let category = doryx_insight::classify(&list, &read, meta, mod_name);
                let sections = self.with_session(|s| Ok(sections::sections_of(&s.profile.mods)))?;
                match doryx_insight::match_section(&category, &sections, &settings) {
                    Some(t) => t.section,
                    None => return Ok((None, false)),
                }
            }
        };
        let placed = self.place_section(&wanted, Some(mod_name))?;
        Ok((placed.section, placed.created))
    }

    /// Makes sure the section `wanted` exists (creating the separator above the generator
    /// outputs) and, with `move_mod`, moves that mod to its end. Writes `modlist.txt` (after a
    /// profile backup) when something changed and updates the session.
    ///
    /// Order on disk: everything is decided in memory first; then MO2 is checked and the
    /// profile backed up, and only then is a new separator folder created, right before the
    /// list that names it is written. If that write fails, a folder made here is removed
    /// again: MO2 never finds a separator folder that is not in the list.
    fn place_section(
        self: &Arc<Self>,
        wanted: &str,
        move_mod: Option<&str>,
    ) -> AppResult<SectionPlacement> {
        let locked: Vec<String> = self.with_session(|s| {
            Ok(self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name)
                    .map(|p| p.locked_mods.clone())
                    .unwrap_or_default()
            }))
        })?;
        let (placement, changed, folder) = self.with_session_mut(|s| {
            let block = output_block(s, &locked);
            let mut mods = s.profile.mods.clone();
            let mods_dir = s.instance.paths.mods.clone();
            let made = sections::plan_section(&mods_dir, &mut mods, wanted, block)
                .map_err(AppError::new)?;
            // The block moved down by one when the separator went in above it.
            let block = block.map(|b| {
                if made.created && made.index <= b {
                    b + 1
                } else {
                    b
                }
            });
            let mut changed = made.created;
            let target = match move_mod {
                Some(name) => {
                    let before: Vec<String> = mods.iter().map(|m| m.name.clone()).collect();
                    sections::place_in_section(&mut mods, name, made.index, block)
                        .ok_or_else(|| AppError::new(format!("Мод «{name}» не найден в списке")))?;
                    changed |= mods.iter().map(|m| &m.name).ne(before.iter());
                    None
                }
                None => Some(sections::section_end(&mods, made.index, block)),
            };
            let mut folder_made = false;
            if changed {
                s.instance.ensure_mo2_not_running()?;
                self.backup_profile(s, false, crate::backup::reason::SECTION);
                if made.created {
                    folder_made = sections::create_section_folder(&mods_dir, &made.folder)
                        .map_err(AppError::new)?;
                }
                if let Err(e) = s.instance.write_modlist(&s.profile.name, &mods) {
                    if folder_made {
                        sections::remove_section_folder(&mods_dir, &made.folder);
                    }
                    return Err(e.into());
                }
                s.profile.mods = mods;
                s.generation += 1;
                s.rebuild_plugins();
                s.ids.assign(&made.folder);
            }
            let folder = made.created.then(|| {
                (
                    s.instance.dir.clone(),
                    s.profile.name.clone(),
                    made.folder.clone(),
                )
            });
            Ok((
                SectionPlacement {
                    section: Some(made.name),
                    created: made.created,
                    target,
                    separator: made.created.then(|| CreatedSeparator {
                        folder: made.folder.clone(),
                        folder_made,
                    }),
                },
                changed,
                folder,
            ))
        })?;
        if let Some((dir, profile, folder)) = folder {
            // A separator DXMod created is not a "new mod" for the auto sort.
            self.sort_note_installed(&dir, &profile, &[folder], &[]);
            self.log(&format!(
                "auto sections: created «{}»",
                placement.section.as_deref().unwrap_or("")
            ));
        }
        if changed {
            self.events.mods_changed();
            self.request_rebuild();
            if move_mod.is_some() {
                self.sort_list_changed();
            }
        }
        Ok(placement)
    }
}

/// The Nexus page of a Skyrim SE mod of the list ([`crate::nexus::sse_meta_page_id`]: `modid`,
/// unless the archive name and the page URL agree on another id; `gameName` SkyrimSE or empty).
fn skyrim_mod_id(m: &doryx_core::ModEntry) -> Option<i64> {
    m.meta.as_ref().and_then(crate::nexus::sse_meta_page_id)
}

/// [`NexusMeta::from_meta_ini`] of an installed mod with its Nexus page
/// ([`crate::nexus::meta_page_id`]) as the id, not the raw `modid`.
pub(crate) fn nexus_meta_of(meta: &doryx_core::MetaIni) -> NexusMeta {
    NexusMeta {
        mod_id: crate::nexus::meta_page_id(meta),
        ..NexusMeta::from_meta_ini(meta)
    }
}

/// Needs the starter pack declares for Nexus mod `mod_id` (see
/// [`crate::starter::pack_requires`]): what the mod's packed scripts would tell.
fn declared_needs(mod_id: Option<i64>) -> Vec<(String, String)> {
    match mod_id.filter(|&id| id > 0) {
        Some(id) => crate::starter::pack_requires(&crate::starter::Manifest::load(), id),
        None => Vec::new(),
    }
}
