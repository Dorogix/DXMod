//! What a mod needs to work («без каких модов этот мод работать не будет»), found from its
//! own files, and checked against the build.
//!
//! Detection (only small reads: plugin headers, `.pex` files, SKSE DLL strings, `.xml`
//! physics configs):
//! 1. **Masters** of every plugin at the mod root (TES4 header). Masters the mod itself
//!    ships are fine; the base game masters are listed only when the build lacks them.
//! 2. **SKSE plugins** (`SKSE/Plugins/*.dll` exporting `SKSEPlugin_Load`) need SKSE64; the
//!    ones that look for the Address Library database also need it (see [`crate::dll`]).
//! 3. **Scripts**: types referenced from the `.pex` files (see [`crate::pex`]) mapped to
//!    frameworks through `data/frameworks.json` (`scripts`); SKSE-only script types
//!    (`StringUtil`, `UI`, ...) mean SKSE64.
//! 4. **Content**: path globs of the table (`*_DISTR.ini` -> SPID, `MCM/Config/**` -> MCM
//!    Helper, FNIS lists / Nemesis patches -> a behaviour engine, ...) and SMP physics `.xml`
//!    files under `meshes/`.
//!
//! 5. **Declared** needs the caller knows from elsewhere ([`requirements_declared`]): DXMod's
//!    starter pack lists what its mods require.
//!
//! With [`requirements_in`] step 3 also reads the scripts inside the `.bsa` archives at the
//! mod root ([`crate::files::ModFiles`]): a need found only there carries the names of those
//! archives in [`Requirement::archives`], so a caller that knows which archives the game loads
//! can drop the needs of archives it does not load.
//!
//! A framework the mod itself provides (it contains one of the framework's `providedBy`
//! files) is not a requirement. A framework needed only by scripts that also check for it
//! at run time (a string literal with its plugin or DLL name, as passed to
//! `Game.GetModByName("SexLab.esm")` or `SKSE.GetPluginVersion("DbSkseFunctions")`) is an
//! optional integration (`severity: optional`). With the mod's name ([`requirements_for_mod`]),
//! masters of the mod's plugins that another enabled mod overrides are not listed (the
//! winning copy is what loads).
//!
//! Status in the build (see [`crate::BuildView`]): `ok` = an enabled mod or the game
//! provides it (`provider` = that mod), `disabled` = only a disabled mod has it (or the
//! plugin is unchecked), `missing`, `unknown` = cannot tell (no build, Address Library for
//! another game version).

use crate::buildview::{BuildView, Presence};
use crate::data::{Framework, framework, frameworks};
use crate::dll;
use crate::files::{FileSet, ModFile};
use crate::pex::{self, PexError};
use crate::plugin::{BASE_MASTERS, is_plugin_name, masters};
use crate::types::{ReqStatus, Requirement, Severity};

/// Why something is needed: kind and example (file path or script type).
#[derive(Debug, Clone)]
enum Source {
    Dll(String),
    AddressLib(String),
    /// `archive`: index of the root archive the script is in (`None`: a loose script).
    Script { script: String, ty: String, archive: Option<u32> },
    Content(String),
    Smp(String),
    /// A need the caller declared, with its Russian reason.
    Declared(String),
}

#[derive(Debug)]
struct Need {
    fw: &'static Framework,
    sources: Vec<Source>,
}

/// Up to `max` items joined with `, `, plus «и ещё N».
fn list(items: &[String], max: usize) -> String {
    let mut s = items
        .iter()
        .take(max)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > max {
        s.push_str(&format!(" и ещё {}", items.len() - max));
    }
    s
}

fn dedup(v: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| seen.insert(x.to_lowercase()));
}

fn reason_of(sources: &[Source]) -> String {
    let mut dlls = Vec::new();
    let mut addr = Vec::new();
    let mut types = Vec::new();
    let mut scripts = Vec::new();
    let mut content = Vec::new();
    let mut smp = Vec::new();
    let mut declared = Vec::new();
    for s in sources {
        match s {
            Source::Dll(p) => dlls.push(p.clone()),
            Source::AddressLib(p) => addr.push(p.clone()),
            Source::Script { script, ty, .. } => {
                types.push(ty.clone());
                scripts.push(script.clone());
            }
            Source::Content(p) => content.push(p.clone()),
            Source::Smp(p) => smp.push(p.clone()),
            Source::Declared(r) => declared.push(r.clone()),
        }
    }
    for v in [
        &mut dlls,
        &mut addr,
        &mut types,
        &mut scripts,
        &mut content,
        &mut smp,
        &mut declared,
    ] {
        dedup(v);
    }
    let mut parts = Vec::new();
    if !dlls.is_empty() {
        parts.push(format!("плагин SKSE: {}", list(&dlls, 2)));
    }
    if !addr.is_empty() {
        parts.push(format!("плагин SKSE ищет базу адресов: {}", list(&addr, 2)));
    }
    if !types.is_empty() {
        parts.push(format!(
            "скрипты используют {} ({})",
            list(&types, 3),
            list(&scripts, 1)
        ));
    }
    if !content.is_empty() {
        parts.push(format!("файлы: {}", list(&content, 2)));
    }
    if !smp.is_empty() {
        parts.push(format!("настройки физики SMP: {}", list(&smp, 1)));
    }
    parts.extend(declared);
    parts.join("; ")
}

/// The mod contains one of the framework's own files: it is (or bundles) the framework.
fn provides_self(fw: &Framework, fs: &FileSet) -> bool {
    if !fw.any_of.is_empty() {
        return fw
            .any_of
            .iter()
            .filter_map(|m| framework(m))
            .any(|m| provides_self(m, fs));
    }
    let p = &fw.provided_by;
    if p.special.as_deref() == Some("address-library") {
        return fs.files.iter().any(|f| {
            f.norm.starts_with("skse/plugins/")
                && f.depth() == 2
                && (f.name().starts_with("versionlib-") || f.name().starts_with("version-"))
                && f.ext() == "bin"
        });
    }
    p.data.iter().any(|d| fs.contains(d))
        || p.root.iter().any(|r| fs.contains(&format!("root/{r}")))
}

/// Where the build provides a framework.
fn presence(fw: &Framework, build: &BuildView) -> (Presence, Option<String>) {
    if !fw.any_of.is_empty() {
        let mut best = Presence::Unknown;
        for m in fw.any_of.iter().filter_map(|m| framework(m)) {
            let (p, _) = presence(m, build);
            best = best.best(p);
            if matches!(best, Presence::Enabled(_)) {
                break;
            }
        }
        return (best, None);
    }
    let p = &fw.provided_by;
    if p.special.as_deref() == Some("address-library") {
        return build.address_library();
    }
    let mut best = Presence::Unknown;
    for d in &p.data {
        best = best.best(build.data_file(d));
        if matches!(best, Presence::Enabled(_)) {
            return (best, None);
        }
    }
    for r in &p.root {
        best = best.best(build.root_file(r));
        if matches!(best, Presence::Enabled(_)) {
            return (best, None);
        }
    }
    for e in &p.exe {
        if build.executable(e).is_some() {
            return (Presence::Enabled(None), None);
        }
    }
    // A shim answering the framework's script API (the shim-provider rule).
    for s in &p.shims {
        best = best.best(build.data_file(s));
        if matches!(best, Presence::Enabled(_)) {
            return (best, None);
        }
    }
    (best, None)
}

/// The mod that provides framework `fw` only through a shim (one of `providedBy.shims` is in
/// the build, none of its own files is): «У вас его роль играет «…» — переходник».
pub fn shim_provider(fw: &Framework, build: &BuildView) -> Option<String> {
    let p = &fw.provided_by;
    let own = p.data.iter().any(|d| matches!(build.data_file(d), Presence::Enabled(_)))
        || p.root.iter().any(|r| matches!(build.root_file(r), Presence::Enabled(_)));
    if own {
        return None;
    }
    p.shims.iter().find_map(|s| match build.data_file(s) {
        Presence::Enabled(m) => m,
        _ => None,
    })
}

/// [`framework_status`] for any entry of the table (pending ones too).
pub fn framework_status_of(fw: &Framework, build: &BuildView) -> (ReqStatus, Option<String>) {
    status_of(presence(fw, build).0)
}

fn status_of(p: Presence) -> (ReqStatus, Option<String>) {
    match p {
        Presence::Enabled(m) => (ReqStatus::Ok, m),
        Presence::Disabled(m) => (ReqStatus::Disabled, m),
        Presence::Missing => (ReqStatus::Missing, None),
        Presence::Unknown => (ReqStatus::Unknown, None),
    }
}

/// Status of the framework `id` (of `data/frameworks.json`) in `build`, as
/// [`requirements_declared`] fills `status` and `provider`. For needs found once against
/// [`BuildView::unknown`] (cached per mod) and checked against the live build later.
pub fn framework_status(id: &str, build: &BuildView) -> Option<(ReqStatus, Option<String>)> {
    let fw = framework(id)?;
    Some(status_of(presence(fw, build).0))
}

/// Short display path (as given, `/` separators).
fn show(f: &ModFile) -> String {
    f.path.replace('\\', "/")
}

/// Script types worth matching when a `.pex` body could not be parsed: only the string
/// table is known, so short names (`UI`, `MCM`) that may be variable names are skipped.
fn distinctive(s: &str) -> bool {
    (s.len() >= 8 || s.contains('_')) && !s.contains(' ') && !s.starts_with(':')
}

/// Names a script may test at run time to see whether a framework is installed: its plugin
/// file names and DLL names (with and without `.dll`), lower case.
fn presence_tokens(fw: &Framework) -> Vec<String> {
    let mut out = Vec::new();
    for d in &fw.provided_by.data {
        let name = d.rsplit(['/', '\\']).next().unwrap_or(d).to_lowercase();
        if let Some(stem) = name.strip_suffix(".dll") {
            out.push(stem.to_owned());
            out.push(name.clone());
        } else if is_plugin_name(&name) {
            out.push(name);
        }
    }
    out
}

/// What the mod (its files, paths relative to the mod folder) needs, checked against
/// `build`. `read` returns a file's bytes (`None` when unreadable); it is called for root
/// plugins, `SKSE/Plugins/*.dll`, `*.pex` and `meshes/**/*.xml` only.
pub fn requirements(
    files: &[(String, u64)],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
) -> Vec<Requirement> {
    requirements_for_mod(files, read, build, None)
}

/// [`requirements`] of a mod that is (or will be) in the build under `mod_name`: masters of
/// its plugins that another enabled mod overrides are skipped.
pub fn requirements_for_mod(
    files: &[(String, u64)],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
    mod_name: Option<&str>,
) -> Vec<Requirement> {
    requirements_declared(files, read, build, mod_name, &[])
}

/// [`requirements_for_mod`] plus needs the caller knows from elsewhere: (framework id of
/// `data/frameworks.json`, Russian reason). Unknown ids are ignored; a framework the mod
/// provides itself is still dropped.
pub fn requirements_declared(
    files: &[(String, u64)],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
    mod_name: Option<&str>,
    declared: &[(String, String)],
) -> Vec<Requirement> {
    compute(files, None, read, build, mod_name, declared, &|_, _| {})
}

/// [`requirements_declared`] over [`crate::files::ModFiles`]: the loose files (read with
/// `read_loose`) plus the scripts inside the mod's root archives (read by `files`). A need found
/// only in archived scripts lists those archives in [`Requirement::archives`].
pub fn requirements_in(
    files: &crate::files::ModFiles,
    read_loose: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
    mod_name: Option<&str>,
    declared: &[(String, String)],
) -> Vec<Requirement> {
    compute(&files.loose, Some(files), read_loose, build, mod_name, declared, &|_, _| {})
}

/// [`requirements_declared`] (`archived` = `None`) or [`requirements_in`] (`Some`) that also
/// hands every script it reads to `on_script` (its path relative to the mod with `/`, as listed
/// or as stored in the archive, and its bytes): «Карта клавиш» takes the key flags of the
/// scripts from the same reads (no second walk).
#[allow(clippy::too_many_arguments)]
pub fn requirements_observed(
    files: &[(String, u64)],
    archived: Option<&crate::files::ModFiles>,
    read_loose: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
    mod_name: Option<&str>,
    declared: &[(String, String)],
    on_script: &dyn Fn(&str, &[u8]),
) -> Vec<Requirement> {
    match archived {
        Some(mf) => compute(&mf.loose, Some(mf), read_loose, build, mod_name, declared, on_script),
        None => compute(files, None, read_loose, build, mod_name, declared, on_script),
    }
}

/// Type names of a script and how sure they are.
enum ScriptTypes {
    /// `pex::parse` read the script: the types it really refers to (prefixes apply).
    Parsed(Vec<String>),
    /// Only the string table was readable: any of its strings may be a variable or function
    /// name (`sSliderFormats`), so only a framework's EXACT script names count, never its
    /// prefixes (`ssl*` would make that variable a SexLab script).
    Guessed(Vec<String>),
}

impl ScriptTypes {
    /// `(type, framework)` pairs this script ties to frameworks.
    fn owners(&self) -> Vec<(String, &'static Framework)> {
        let (types, exact) = match self {
            ScriptTypes::Parsed(t) => (t, false),
            ScriptTypes::Guessed(t) => (t, true),
        };
        let mut out = Vec::new();
        for ty in types {
            for fw in frameworks() {
                let owns = if exact { fw.owns_script_exactly(ty) } else { fw.owns_script(ty) };
                if owns {
                    out.push((ty.clone(), fw));
                }
            }
        }
        out
    }
}

/// Types a script refers to (its literals go to `literals`, lower case); `None`: not a script.
fn script_types(data: &[u8], literals: &mut std::collections::HashSet<String>) -> Option<ScriptTypes> {
    match pex::parse(data) {
        Ok(info) => {
            literals.extend(info.literals.iter().map(|l| l.to_lowercase()));
            Some(ScriptTypes::Parsed(info.types))
        }
        Err(PexError::Body { strings }) => Some(ScriptTypes::Guessed(strings.into_iter().filter(|s| distinctive(s)).collect())),
        Err(PexError::NotPex) => None,
    }
}

fn compute(
    files: &[(String, u64)],
    archived: Option<&crate::files::ModFiles>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    build: &BuildView,
    mod_name: Option<&str>,
    declared: &[(String, String)],
    on_script: &dyn Fn(&str, &[u8]),
) -> Vec<Requirement> {
    let fs = FileSet::new(files);
    // What the mod provides itself: its loose files and its archived scripts.
    let with_archived: Vec<(String, u64)> = match archived {
        Some(mf) => files
            .iter()
            .cloned()
            .chain(mf.archived().map(|(p, _)| (p.to_string(), 0)))
            .collect(),
        None => Vec::new(),
    };
    let own = if archived.is_some() { FileSet::new(&with_archived) } else { FileSet::new(files) };
    let mut literals: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut needs: Vec<Need> = Vec::new();
    let mut add = |id: &str, src: Source| {
        let Some(fw) = framework(id) else { return };
        match needs.iter_mut().find(|n| n.fw.id == id) {
            Some(n) => {
                if n.sources.len() < 64 {
                    n.sources.push(src);
                }
            }
            None => needs.push(Need {
                fw,
                sources: vec![src],
            }),
        }
    };

    for f in &fs.files {
        let ext = f.ext();
        // SKSE plugins: directly in SKSE/Plugins.
        if ext == "dll" && f.depth() == 2 && f.norm.starts_with("skse/plugins/") {
            match read(f.path) {
                Some(data) => {
                    let info = dll::scan(&data);
                    if info.skse_plugin {
                        add("skse", Source::Dll(show(f)));
                    }
                    if info.address_library {
                        add("address-library", Source::AddressLib(show(f)));
                    }
                }
                None => add("skse", Source::Dll(show(f))),
            }
        } else if ext == "pex" {
            let Some(data) = read(f.path) else { continue };
            on_script(f.path, &data);
            let script = show(f);
            let Some(types) = script_types(&data, &mut literals) else { continue };
            for (ty, fw) in types.owners() {
                add(
                    &fw.id,
                    Source::Script {
                        script: script.clone(),
                        ty,
                        archive: None,
                    },
                );
            }
        }
    }
    // Scripts inside the mod's root archives (a loose copy of the same path was read above).
    let archive_names: Vec<String> = archived
        .map(|mf| mf.archive_names().into_iter().map(str::to_string).collect())
        .unwrap_or_default();
    if let Some(mf) = archived {
        let names: Vec<(String, String)> = mf.archived().map(|(p, a)| (p.to_string(), a.to_string())).collect();
        for (k, (path, archive)) in names.iter().enumerate() {
            let Some(data) = mf.read_archived(k) else { continue };
            on_script(path, &data);
            let Some(types) = script_types(&data, &mut literals) else { continue };
            let ai = archive_names.iter().position(|n| n == archive).map(|i| i as u32);
            let script = format!("{path} в {archive}");
            for (ty, fw) in types.owners() {
                add(
                    &fw.id,
                    Source::Script {
                        script: script.clone(),
                        ty,
                        archive: ai,
                    },
                );
            }
        }
    }
    for (id, reason) in declared {
        add(id, Source::Declared(reason.clone()));
    }
    for fw in frameworks() {
        for g in &fw.content {
            if let Some(f) = fs.matching(g).next() {
                add(&fw.id, Source::Content(show(f)));
                break;
            }
        }
        if !fw.smp_xml.is_empty() {
            let hit = fs
                .files
                .iter()
                .filter(|f| f.ext() == "xml" && f.norm.starts_with("meshes/"))
                .find(|f| {
                    read(f.path).is_some_and(|d| {
                        let text = String::from_utf8_lossy(&d).to_ascii_lowercase();
                        fw.smp_xml.iter().any(|m| text.contains(m.as_str()))
                    })
                });
            if let Some(f) = hit {
                add(&fw.id, Source::Smp(show(f)));
            }
        }
    }

    // Frameworks in table order; what the mod provides itself is dropped.
    let mut out: Vec<Requirement> = Vec::new();
    for fw in frameworks() {
        let Some(n) = needs.iter().find(|n| n.fw.id == fw.id) else {
            continue;
        };
        if provides_self(fw, &own) {
            continue;
        }
        let (p, note) = presence(fw, build);
        let (status, provider) = status_of(p);
        let mut reason = reason_of(&n.sources);
        if let Some(note) = note {
            reason.push_str(&format!("; {note}"));
        }
        let only_scripts = n.sources.iter().all(|s| matches!(s, Source::Script { .. }));
        let soft = only_scripts && presence_tokens(fw).iter().any(|t| literals.contains(t));
        if soft {
            reason.push_str(
                "; скрипты сами проверяют, установлен ли он: это необязательная интеграция",
            );
        }
        // Found only in archived scripts: the archives it depends on.
        let mut only_in: Vec<String> = Vec::new();
        if n.sources.iter().all(|s| matches!(s, Source::Script { archive: Some(_), .. })) {
            for s in &n.sources {
                if let Source::Script { archive: Some(a), .. } = s
                    && let Some(name) = archive_names.get(*a as usize)
                    && !only_in.contains(name)
                {
                    only_in.push(name.clone());
                }
            }
        }
        out.push(Requirement {
            id: fw.id.clone(),
            name: fw.name.clone(),
            reason,
            status,
            provider,
            url: fw.url.clone(),
            severity: if soft {
                Severity::Optional
            } else {
                fw.severity
            },
            archives: only_in,
        });
    }

    // Masters of the root plugins.
    let own: Vec<String> = fs
        .files
        .iter()
        .filter(|f| f.depth() == 0 && is_plugin_name(f.name()))
        .map(|f| f.name().to_owned())
        .collect();
    let mut masters_of: Vec<(String, Vec<String>)> = Vec::new();
    for f in fs
        .files
        .iter()
        .filter(|f| f.depth() == 0 && is_plugin_name(f.name()))
    {
        if let Some(me) = mod_name
            && build.overridden_by_other(f.name(), me)
        {
            continue;
        }
        let Some(data) = read(f.path) else { continue };
        let Ok(ms) = masters(f.path, &data) else {
            continue;
        };
        for m in ms {
            let key = m.to_lowercase();
            if own.contains(&key) {
                continue;
            }
            match masters_of.iter_mut().find(|(n, _)| n.to_lowercase() == key) {
                Some((_, by)) => by.push(show(f)),
                None => masters_of.push((m, vec![show(f)])),
            }
        }
    }
    for (master, by) in masters_of {
        let p = build.plugin(&master);
        if BASE_MASTERS.contains(&master.to_lowercase().as_str())
            && matches!(p, Presence::Enabled(_))
        {
            continue;
        }
        let (status, provider) = status_of(p);
        let reason = if by.len() == 1 {
            format!("мастер плагина {}", by[0])
        } else {
            format!("мастер плагинов {}", list(&by, 3))
        };
        out.push(Requirement {
            id: format!("master:{master}"),
            name: master,
            reason,
            status,
            provider,
            url: None,
            severity: Severity::Required,
            archives: Vec::new(),
        });
    }
    out
}
