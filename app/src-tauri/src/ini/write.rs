//! INI writes (design note §3.5, §3.6): `planIniEdits`, `saveIniEdits`, `undoIniEdit`.
//!
//! **Refused** while a DXMod launch or tool, a restore (or its pending repair), «Склад», a held
//! try-on or an extraction into a new mod runs (`ensure_not_busy`, `archives_writes_allowed`),
//! while MO2 or the game runs, and — for every file that is not a profile INI — while a hunt or
//! try-on guard restore is due (it would put the old file back over the edit). A file is
//! refused when it is not editable in v1 (a plugin INI, a distributor file, ENB, a losing copy,
//! a test profile), is read-only by its content (UTF-16, NUL bytes, > 8 MiB…), is a hard link
//! («Склад без дублей») or has the read-only attribute.
//!
//! **Optimistic concurrency**: the UI sends the SHA-256 of the bytes `getIniFile` gave it; a
//! save of a file that changed meanwhile rejects with `INI_CHANGED: …`, and the plan then shows
//! the edits re-applied to the new file («theirs» / «yours»). Never decided by modification
//! times. The last compare comes after everything slow — the profile backup, the timeline
//! blobs, the temp file's flush — right before the rename (`write_durable_if_unchanged`), so a
//! save by Notepad++ / BethINI meanwhile is neither overwritten nor kept as the «before» copy.
//!
//! **The write**: only the edited values' bytes change (`doryx_insight::ini`), then
//! `write_durable_if_unchanged` (temp next to the file, flush, compare, write-through rename)
//! and a read back that must give exactly the new bytes. DXMod's own INI writers (the launch's
//! missing keys, «Пульс Papyrus», the preflight fix) take the same lock (`IniRuntime::write`).
//!
//! **«Машина времени» off** (only in tests: `timeline::allowed`): a profile INI is still saved
//! (the profile backup keeps the old file; the plan says it cannot be undone), any other INI is
//! refused — it would have no copy anywhere. A written file whose event was not recorded gives
//! the owner a notice in the task list, not only a log line.
//!
//! **Undo** (§3.6): every save stores the bytes before and after as blobs of the timeline store
//! (content-addressed: a profile INI's are the very objects its snapshots hold) and records an
//! `ini` event with `fileEdits`; retention keeps those events and their blobs. A profile INI's
//! save is also a snapshot (profile backup + `TimelineOp`), so «Откатить сюда» brings it back
//! too. `undoIniEdit` writes the «before» bytes back only while the file still hashes to the
//! «after» ones; otherwise it refuses and names what changed since.

use std::path::Path;
use std::sync::Arc;

use doryx_core::text::eq_fold;
use doryx_insight::ini::{Edit, IniDoc, same_value};

use super::chain::{GameInis, LinkFrom};
use super::files::{self, Target};
use super::model::*;
use super::{Ctx, hint_of, overridden_by, sha256_hex, validate};
use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};
use crate::timeline::model::FileEditRec;

/// The prefix of the «file changed since it was read» rejection (contract: `INI_CHANGED`).
pub const INI_CHANGED: &str = "INI_CHANGED: ";

/// Reads an existing file (≤ 32 MiB) with Russian errors.
pub(crate) fn read_existing(path: &Path) -> AppResult<Vec<u8>> {
    match files::read_capped(path) {
        Ok(Some(d)) => Ok(d),
        Ok(None) => Err(AppError::new("Файл больше 32 МБ — DXMod его не открывает.")),
        Err(e) if doryx_dedup::fsops::is_not_found(&e) => {
            Err(AppError::new(format!("Файла больше нет: {}. Обновите список INI.", path.display())))
        }
        Err(e) if doryx_dedup::fsops::is_in_use(&e) => {
            Err(AppError::new(format!("Файл {} занят другой программой.", path.display())))
        }
        Err(e) => Err(AppError::new(format!("Не удалось прочитать {}: {e}", path.display()))),
    }
}

fn changed_text(n: usize) -> String {
    format!(
        "{INI_CHANGED}Файл изменился после того, как вы его открыли (MO2, игра или другой редактор). Ваши правки ({n}) \
         DXMod наложит на новую версию — проверьте отмеченные ключи и сохраните ещё раз."
    )
}

/// (section, key, value) of one edit.
type KeyValue = (String, String, String);

/// The edits as the model's, with their target values: (edits, (section, key, value) per edit).
fn model_edits(t: &Target, edits: &[IniEdit], g: &GameInis) -> Result<(Vec<Edit>, Vec<KeyValue>), String> {
    if edits.is_empty() {
        return Err("Нет правок для сохранения.".into());
    }
    let mut out = Vec::new();
    let mut targets = Vec::new();
    for e in edits {
        let (section, key) = (e.section().trim(), e.key().trim());
        if section.is_empty() {
            // A key before any section: set in place in a mod INI («Карта клавиш»:
            // `UnsearchedCorpsesIndicator.ini`); never added, never in the game's INIs.
            match e {
                IniEdit::Set { value, .. } if !t.kind.is_game() && t.kind != IniFileKind::PluginIni => {
                    out.push(Edit::SetTop { key: key.to_string(), value: value.clone() });
                    targets.push((String::new(), key.to_string(), value.clone()));
                    continue;
                }
                _ => return Err(format!("{key}: ключи вне раздела DXMod не правит.")),
            }
        }
        let value = match e {
            IniEdit::Set { value, .. } | IniEdit::Add { value, .. } => value.clone(),
            IniEdit::Reset { .. } => {
                if !t.kind.is_game() {
                    return Err(format!("{key}: «Сбросить к стандартному» есть только у ключей игры."));
                }
                super::default_of(g, section, key)
                    .map(|d| d.value)
                    .ok_or_else(|| format!("Стандартное значение {key} неизвестно — сбросить нельзя."))?
            }
        };
        if t.kind.is_game() {
            if let Some(need) = validate::protected(section, key)
                && !same_value(need, &value)
            {
                return Err(format!(
                    "{key} нужен для запуска через DXMod и MO2 (значение {need}) — DXMod его не меняет."
                ));
            }
            if let Some((IniIssueKind::Type, text)) = validate::type_problem(key, &value, hint_of(section, key)) {
                return Err(text);
            }
        }
        out.push(Edit::Ensure { section: section.to_string(), key: key.to_string(), value: value.clone() });
        targets.push((section.to_string(), key.to_string(), value));
    }
    Ok((out, targets))
}

/// The last value of `[section] key` (`""`: a key before any section).
fn value_of(doc: &IniDoc, section: &str, key: &str) -> Option<String> {
    doc.values_in((!section.is_empty()).then_some(section), key).pop()
}

/// Russian: «fShadowDistance: 8000 → 10000; …» (at most 6, then «…»).
fn change_list(doc: &IniDoc, targets: &[KeyValue]) -> String {
    let mut parts: Vec<String> = targets
        .iter()
        .take(6)
        .map(|(s, k, v)| match value_of(doc, s, k) {
            Some(old) => format!("{k}: {old} → {v}"),
            None => format!("{k}: добавлен, {v}"),
        })
        .collect();
    if targets.len() > 6 {
        parts.push("…".into());
    }
    parts.join("; ")
}

/// Russian timeline title of a save.
fn save_title(t: &Target, n: usize) -> String {
    let keys = crate::ru::count(n, ["ключ", "ключа", "ключей"]);
    let name = t.name();
    match (t.scope, &t.mod_name) {
        (IniScope::Profile, _) => format!(
            "INI: {name} — {} {keys}",
            crate::ru::plural(n, ["изменён", "изменено", "изменено"])
        ),
        (IniScope::MyGames, _) => format!("INI в «Документах»: {name} — {keys}"),
        (IniScope::Mod, Some(m)) => format!("INI мода «{m}»: {name} — {keys}"),
        (IniScope::Overwrite, _) => format!("INI в overwrite: {name} — {keys}"),
        _ => format!("INI: {name} — {keys}"),
    }
}

/// A short key-level difference of two versions (Russian; at most 8 items).
fn diff_text(old: &[u8], new: &[u8]) -> String {
    let (a, b) = (IniDoc::parse(old), IniDoc::parse(new));
    let (ea, eb) = (a.entries(), b.entries());
    let mut parts = Vec::new();
    let same_key = |x: &doryx_insight::ini::Entry, y: &doryx_insight::ini::Entry| {
        x.section.as_deref().unwrap_or("").eq_ignore_ascii_case(y.section.as_deref().unwrap_or(""))
            && eq_fold(&x.key, &y.key)
    };
    for y in &eb {
        let sec = y.section.clone().unwrap_or_default();
        match ea.iter().find(|x| same_key(x, y)) {
            Some(x) if x.value != y.value => parts.push(format!("[{sec}] {}: {} → {}", y.key, x.value, y.value)),
            None => parts.push(format!("добавлен [{sec}] {}={}", y.key, y.value)),
            _ => {}
        }
    }
    for x in &ea {
        if !eb.iter().any(|y| same_key(x, y)) {
            parts.push(format!("убран [{}] {}", x.section.clone().unwrap_or_default(), x.key));
        }
    }
    if parts.is_empty() {
        return "ключи те же, изменились пробелы, комментарии или порядок строк".into();
    }
    let more = parts.len() > 8;
    parts.truncate(8);
    let mut s = parts.join("; ");
    if more {
        s.push_str("; …");
    }
    s
}

/// Why [`write_checked`] did not finish: the error, and whether the new bytes reached the file.
struct WriteFail {
    err: AppError,
    written: bool,
}

/// The new bytes, only while the file still holds `before`: the temp file is flushed first,
/// then the file is read and compared, then renamed over (`write_durable_if_unchanged`), and
/// read back — it must give exactly `after`. `changed`: the error when another program saved
/// the file meanwhile (nothing written).
fn write_checked(path: &Path, before: &[u8], after: &[u8], changed: &str) -> Result<(), WriteFail> {
    let fail = |err: String, written: bool| WriteFail { err: AppError::new(err), written };
    match crate::timeline::store::write_durable_if_unchanged(path, before, after) {
        Ok(true) => {}
        Ok(false) => return Err(fail(changed.to_string(), false)),
        Err(e) => return Err(fail(format!("Не удалось записать {}: {e}", path.display()), false)),
    }
    let back = std::fs::read(path).map_err(|e| fail(format!("Не удалось перечитать {}: {e}", path.display()), true))?;
    if back != after {
        return Err(fail(
            format!("После записи {} читается не то, что DXMod записал — проверьте файл вручную.", path.display()),
            true,
        ));
    }
    Ok(())
}

/// A non-profile INI cannot be written without its copy in «Машина времени».
const NO_TIMELINE_COPY: &str =
    "«Машина времени» выключена: копию файла сохранить негде, поэтому DXMod его не меняет (отменить правку было бы нельзя).";
/// `IniSavePlan.undo` while the timeline is off.
const NO_UNDO: &str = "отменить будет нельзя (Машина времени выключена)";
/// The id of the notice of a save whose timeline event was not recorded.
const INI_NOTICE: &str = "ini-notice";

impl Core {
    /// Why INIs of `scope` cannot be written now (Russian), or `None`.
    pub(crate) fn ini_write_refusal(&self, ctx: &Ctx, scope: IniScope) -> Option<String> {
        if let Err(e) = self.ensure_not_busy() {
            return Some(e.0);
        }
        if let Err(e) = self.archives_writes_allowed() {
            return Some(e.0);
        }
        if let Ok(Some(pid)) = ctx.inst.mo2_process() {
            return Some(format!("Mod Organizer 2 запущен (процесс {pid}). Закройте MO2 — он тоже пишет INI профиля."));
        }
        if crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty()) {
            return Some(
                "Игра запущена — INI читаются при её запуске, и плагины переписывают свои файлы. Закройте игру.".into(),
            );
        }
        if scope != IniScope::Profile {
            for (pending, what) in [
                (crate::hunt::guard_pending(&ctx.dxmod), "охоты"),
                (crate::tryon::guard_pending(&ctx.dxmod), "примерки"),
            ] {
                if pending {
                    return Some(format!(
                        "Идёт возврат файлов после {what}: правка настроек модов сейчас была бы отменена. Дождитесь его окончания."
                    ));
                }
            }
        }
        None
    }

    /// Why this file cannot be written (by what it is and its bytes / links), or `None`.
    fn ini_file_refusal(&self, ctx: &Ctx, t: &Target, data: &[u8], check_winner: bool) -> Option<String> {
        let over = if check_winner { overridden_by(ctx, t) } else { None };
        if let Some(r) = files::kind_refusal(t, over.as_deref(), ctx) {
            return Some(r);
        }
        let mut f = files::facts_of(data, data.len() as u64, 0);
        match doryx_dedup::fsops::stat(&t.path) {
            Ok(st) => {
                f.linked = st.nlink > 1;
                f.ro_attr = st.attrs & doryx_dedup::fsops::ATTR_READONLY != 0;
            }
            Err(e) => return Some(format!("Не удалось проверить {}: {e}", t.path.display())),
        }
        files::content_refusal(&f)
    }

    /// `planIniEdits`: what a save would do (read-only).
    pub fn plan_ini_edits(&self, file_id: &str, sha256: &str, edits: &[IniEdit]) -> AppResult<IniSavePlan> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        let t = files::resolve(&ctx, file_id)?;
        let data = read_existing(&t.path)?;
        let changed_on_disk = !sha256_hex(&data).eq_ignore_ascii_case(sha256.trim());
        let g = GameInis::load(&ctx);
        let doc = IniDoc::parse(&data);
        let mut blocked = self.ini_file_refusal(&ctx, &t, &data, true).or_else(|| self.ini_write_refusal(&ctx, t.scope));
        let mut warnings = Vec::new();
        let mut changes = Vec::new();
        let mut no_effect = Vec::new();
        let mut rebased = Vec::new();
        match model_edits(&t, edits, &g) {
            Err(e) => {
                blocked.get_or_insert(e);
            }
            Ok((model, targets)) => {
                let after = match doc.apply_doc(&model) {
                    Ok(d) => Some(d),
                    Err(e) => {
                        blocked.get_or_insert(e.to_string());
                        None
                    }
                };
                // What the UI's version said, when the file changed since.
                let theirs_base = if changed_on_disk { self.ini_served(sha256.trim()).map(|d| IniDoc::parse(&d)) } else { None };
                for (section, key, value) in &targets {
                    let from = value_of(&doc, section, key);
                    let effective_after = match (&after, t.kind.is_game()) {
                        (Some(a), true) => g.chain_with(section, key, Some((t.kind, a))).and_then(|c| {
                            if let Some(d) = c.decider() {
                                if d.from != LinkFrom::Game(t.kind) {
                                    no_effect.push(format!("{key}: не повлияет — в игре {} из {}", d.value, d.of));
                                } else if d.uncertain {
                                    // This file decides only by STEP's unverified rule.
                                    for l in c.links.iter().filter(|l| matches!(l.from, LinkFrom::Plugin(_))) {
                                        warnings.push(format!(
                                            "{key}: {} тоже задаёт этот ключ ({}). По описанию STEP значения из SkyrimPrefs.ini важнее INI плагинов, но DXMod этого на вашей игре не проверял.",
                                            l.of, l.value
                                        ));
                                    }
                                }
                            }
                            c.value().map(str::to_string)
                        }),
                        _ => None,
                    };
                    if changed_on_disk {
                        let base = theirs_base.as_ref().map(|b| value_of(b, section, key));
                        let theirs_changed = match &base {
                            Some(old) => *old != from,
                            None => from.is_some(),
                        };
                        if theirs_changed {
                            rebased.push(IniRebased {
                                section: section.clone(),
                                key: key.clone(),
                                theirs: from.clone().unwrap_or_else(|| "(ключа нет)".into()),
                                yours: value.clone(),
                            });
                        }
                    }
                    if t.kind.is_game()
                        && let Some((IniIssueKind::Range, text)) = validate::type_problem(key, value, hint_of(section, key))
                    {
                        warnings.push(text);
                    }
                    if validate::value_type(key, hint_of(section, key)) == Some(doryx_insight::ini_keys::ValueType::String)
                        && after.as_ref().is_some_and(|a| {
                            a.entries().iter().any(|e| {
                                e.section.as_deref().is_some_and(|s| eq_fold(s, section))
                                    && eq_fold(&e.key, key)
                                    && e.inline_comment.is_some()
                            })
                        })
                    {
                        warnings.push(format!("{key}: комментарий в той же строке может стать частью значения."));
                    }
                    changes.push(IniChange {
                        section: section.clone(),
                        key: key.clone(),
                        from,
                        to: value.clone(),
                        effective_after,
                    });
                }
            }
        }
        // «Машина времени» off: a profile INI still goes into the profile backup, nothing else
        // has a copy anywhere — refused (see `ini_commit`).
        let timeline_on = crate::timeline::allowed(&ctx.inst.dir);
        if !timeline_on {
            if t.scope == IniScope::Profile {
                warnings.push(
                    "«Машина времени» выключена: отменить правку из DXMod будет нельзя, прежний файл останется только в резервной копии профиля."
                        .into(),
                );
            } else {
                blocked.get_or_insert(NO_TIMELINE_COPY.into());
            }
        }
        if t.scope == IniScope::MyGames {
            warnings.push("Эти файлы общие для всех профилей без своих INI.".into());
        }
        if files::row(&t, None, None, &ctx, 0).rewritten_by_game {
            warnings.push("Мод переписывает этот файл при запуске игры. Правьте его, когда игра закрыта.".into());
        }
        if changed_on_disk && blocked.is_none() {
            warnings.push(
                "Файл изменился после того, как вы его открыли (MO2, игра или другой редактор): правки наложены на новую версию."
                    .into(),
            );
        }
        Ok(IniSavePlan {
            file_id: file_id.to_string(),
            changes,
            no_effect,
            undo: match (timeline_on, t.scope) {
                (false, _) => NO_UNDO.into(),
                (true, IniScope::Profile) => "снимок «Машины времени»".into(),
                (true, _) => "копия в истории DXMod".into(),
            },
            changed_on_disk,
            rebased,
            blocked,
            warnings,
        })
    }

    /// `saveIniEdits`: the edits written, a timeline event recorded; the new document. When the
    /// file is written but its event is not, the owner gets a notice (the task list) besides
    /// the log line.
    pub fn save_ini_edits(self: &Arc<Self>, file_id: &str, sha256: &str, edits: &[IniEdit]) -> AppResult<IniDocument> {
        self.save_ini_edits_as(file_id, sha256, edits, None)
    }

    /// [`Core::save_ini_edits`] with the timeline title and detail of the caller («Карта
    /// клавиш»: «Клавиша «…» (…): F1 → F6»); the same lock, refusals, hash check and undo.
    pub(crate) fn save_ini_edits_as(
        self: &Arc<Self>,
        file_id: &str,
        sha256: &str,
        edits: &[IniEdit],
        titled: Option<(String, String)>,
    ) -> AppResult<IniDocument> {
        self.wait_ready();
        let _one = lock(&self.ini.write);
        let ctx = self.ini_ctx()?;
        let t = files::resolve(&ctx, file_id)?;
        let data = read_existing(&t.path)?;
        if let Some(r) = self.ini_file_refusal(&ctx, &t, &data, true) {
            return Err(AppError::new(r));
        }
        if let Some(r) = self.ini_write_refusal(&ctx, t.scope) {
            return Err(AppError::new(r));
        }
        if !sha256_hex(&data).eq_ignore_ascii_case(sha256.trim()) {
            return Err(AppError::new(changed_text(edits.len())));
        }
        let g = GameInis::load(&ctx);
        let doc = IniDoc::parse(&data);
        let (model, targets) = model_edits(&t, edits, &g).map_err(AppError::new)?;
        let new = doc.apply(&model).map_err(|e| AppError::new(e.to_string()))?;
        if new == data {
            return self.ini_document(&ctx, &t);
        }
        let (title, detail) = titled.unwrap_or_else(|| (save_title(&t, targets.len()), change_list(&doc, &targets)));
        let warning = self.ini_commit(&ctx, &t, &data, &new, title, Some(detail), &changed_text(edits.len()))?;
        self.log(&format!("ini: saved {} ({} keys)", t.path.display(), targets.len()));
        self.ini_warn(warning);
        // «Карта клавиш» reads the same files.
        self.keymap_request_rebuild();
        self.ini_document(&ctx, &t)
    }

    /// A warning of [`Core::ini_commit`] for the owner: a notice in the task list (and the log).
    fn ini_warn(self: &Arc<Self>, warning: Option<String>) {
        if let Some(w) = warning {
            self.log(&format!("ini: {w}"));
            self.announce_done(INI_NOTICE, "Вкладка «INI»: правка не записана в «Машину времени»", Some(w), TaskOutcome::Failed);
        }
    }

    /// Stores the before / after blobs, writes `after` (profile INIs after a profile backup, in
    /// a `TimelineOp`), records the `ini` event. The file is compared with `before` for the last
    /// time AFTER the profile backup and the blobs, right before the rename
    /// (`write_durable_if_unchanged`): a save by another program meanwhile is never overwritten
    /// and never mistaken for the «before» copy; then the error is `changed`. `Ok(Some(w))`: the
    /// file is written, but its event is not.
    #[allow(clippy::too_many_arguments)]
    fn ini_commit(
        &self,
        ctx: &Ctx,
        t: &Target,
        before: &[u8],
        after: &[u8],
        title: String,
        detail: Option<String>,
        changed: &str,
    ) -> AppResult<Option<String>> {
        let timeline_on = crate::timeline::allowed(&ctx.inst.dir);
        if !timeline_on && t.scope != IniScope::Profile {
            return Err(AppError::new(NO_TIMELINE_COPY));
        }
        let edit = if timeline_on {
            let store = crate::timeline::store::Store::new(crate::timeline::timeline_dir(&ctx.inst));
            let put = |d: &[u8]| {
                store
                    .put_blob(d)
                    .map(|r| r.0)
                    .map_err(|e| AppError::new(format!("«Машина времени»: копия INI не сохранена: {e}. Файл не изменён.")))
            };
            Some(FileEditRec {
                path: t.path.display().to_string(),
                label: t.label(),
                scope: match t.scope {
                    IniScope::Profile => "profile",
                    IniScope::MyGames => "my-games",
                    IniScope::Mod => "mod",
                    IniScope::Overwrite => "overwrite",
                    IniScope::GameData => "game-data",
                }
                .into(),
                before: put(before)?,
                after: put(after)?,
                after_sha256: sha256_hex(after),
            })
        } else {
            None
        };
        let label = t.label();
        let mut warning = None;
        match t.scope {
            IniScope::Profile => {
                let mut op = self.timeline_op(TimelineEventKind::Ini);
                op.always();
                op.set_title(title);
                op.set_detail(detail);
                op.set_file_edits(edit.into_iter().collect());
                // The snapshot first, then the last compare: what it holds is what was there.
                let r = self
                    .with_session(|s| {
                        if !crate::launch::same_dir(&s.profile.dir, &ctx.profile_dir) {
                            return Err(AppError::new("Профиль сменился — откройте вкладку «INI» заново."));
                        }
                        self.backup_profile_strict(s, crate::backup::reason::INI).map(|_| ())
                    })
                    .map_err(|err| WriteFail { err, written: false })
                    .and_then(|()| write_checked(&t.path, before, after, changed));
                match r {
                    Ok(()) => {
                        if op.finish().is_none() && timeline_on {
                            warning = Some(format!(
                                "{label}: файл сохранён, но «Машина времени» не записала событие — отменить правку из DXMod нельзя. Прежний файл есть в резервной копии профиля."
                            ));
                        }
                    }
                    Err(f) => {
                        // Nothing written: no event (the backup has already noted the profile).
                        if f.written {
                            op.finish();
                        } else {
                            op.discard();
                        }
                        return Err(f.err);
                    }
                }
            }
            _ => {
                let read_back = match write_checked(&t.path, before, after, changed) {
                    Ok(()) => None,
                    Err(f) if !f.written => return Err(f.err),
                    Err(f) => Some(f.err),
                };
                // Written (also when the read back differs: the event lets «Вернуть» compare).
                let rec = crate::timeline::Rec {
                    title: Some(title),
                    detail,
                    always: true,
                    file_edits: edit.into_iter().collect(),
                    ..crate::timeline::Rec::new(TimelineEventKind::Ini)
                };
                if self.timeline_record_now(rec).is_none() {
                    warning = Some(format!(
                        "{label}: файл сохранён, но «Машина времени» не записала событие — отменить правку из DXMod нельзя."
                    ));
                }
                if let Some(e) = read_back {
                    return Err(e);
                }
            }
        }
        lock(&self.ini.facts).remove(doryx_core::text::fold_case(&t.path.to_string_lossy()).as_ref());
        Ok(warning)
    }

    /// `undoIniEdit`: the file of an `ini` event back to its bytes before that event, while it
    /// still holds what the event wrote. `file`: its path or name (needed when the event changed
    /// several files).
    pub fn undo_ini_edit(self: &Arc<Self>, event_id: &str, file: Option<&str>) -> AppResult<IniDocument> {
        self.wait_ready();
        let _one = lock(&self.ini.write);
        let ctx = self.ini_ctx()?;
        let ev = self
            .timeline_all_events()
            .into_iter()
            .find(|e| e.id == event_id)
            .ok_or_else(|| AppError::new("Событие не найдено: обновите ленту."))?;
        if ev.kind != TimelineEventKind::Ini || ev.file_edits.is_empty() {
            return Err(AppError::new("Это событие не правка INI — его отменяет «Откатить сюда» в «Машине времени»."));
        }
        let fe = match file {
            Some(f) => ev.file_edits.iter().find(|x| {
                eq_fold(&x.path, f)
                    || Path::new(&x.path).file_name().is_some_and(|n| eq_fold(&n.to_string_lossy(), f))
            }),
            None if ev.file_edits.len() == 1 => ev.file_edits.first(),
            None => None,
        }
        .ok_or_else(|| AppError::new("Укажите, какой файл этой правки вернуть."))?
        .clone();
        let t = files::resolve_path(&ctx, Path::new(&fe.path))?;
        let current = read_existing(&t.path)?;
        if let Some(r) = self.ini_file_refusal(&ctx, &t, &current, false) {
            return Err(AppError::new(r));
        }
        if let Some(r) = self.ini_write_refusal(&ctx, t.scope) {
            return Err(AppError::new(r));
        }
        let store = crate::timeline::store::Store::new(crate::timeline::timeline_dir(&ctx.inst));
        let when = crate::timeline::short_time(ev.ms);
        if sha256_hex(&current) != fe.after_sha256 {
            let since = store.get_blob(&fe.after).map(|a| diff_text(&a, &current));
            return Err(AppError::new(match since {
                Ok(d) => format!("Файл менялся после этой правки — показываю разницу, решите сами. С тех пор: {d}."),
                Err(_) => "Файл менялся после этой правки — DXMod не возвращает его сам, решите сами.".into(),
            }));
        }
        let before = store
            .get_blob(&fe.before)
            .map_err(|e| AppError::new(format!("Копия файла до правки не читается ({e}) — вернуть нельзя.")))?;
        let title = format!("INI: {} — возвращено как было до правки от {when}", t.label());
        let detail = Some(diff_text(&current, &before));
        let changed = "Файл изменился, пока DXMod его возвращал (MO2, игра или другой редактор) — ничего не записано. Откройте правку заново.";
        let warning = self.ini_commit(&ctx, &t, &current, &before, title, detail, changed)?;
        self.log(&format!("ini: undone {} (event {event_id})", t.path.display()));
        self.ini_warn(warning);
        self.keymap_request_rebuild();
        self.ini_document(&ctx, &t)
    }
}
