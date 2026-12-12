//! The contract types of «Автоперегенерация» (`app\src\api\contract.ts`, `RegenTool` …
//! `RegenBadge`).

use serde::{Deserialize, Serialize};

/// `RegenTool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegenTool {
    Pandora,
    Bodyslide,
    Synthesis,
    Texgen,
    Dyndolod,
    Xlodgen,
}

impl RegenTool {
    pub const ALL: [RegenTool; 6] = [
        RegenTool::Pandora,
        RegenTool::Bodyslide,
        RegenTool::Synthesis,
        RegenTool::Texgen,
        RegenTool::Dyndolod,
        RegenTool::Xlodgen,
    ];

    /// The id in `data\tools.json` (the same words).
    pub fn id(self) -> &'static str {
        match self {
            RegenTool::Pandora => "pandora",
            RegenTool::Bodyslide => "bodyslide",
            RegenTool::Synthesis => "synthesis",
            RegenTool::Texgen => "texgen",
            RegenTool::Dyndolod => "dyndolod",
            RegenTool::Xlodgen => "xlodgen",
        }
    }

    pub fn from_id(id: &str) -> Option<RegenTool> {
        RegenTool::ALL.into_iter().find(|t| t.id() == id)
    }

    /// The short Russian name for texts.
    pub fn short(self) -> &'static str {
        match self {
            RegenTool::Pandora => "Pandora",
            RegenTool::Bodyslide => "BodySlide",
            RegenTool::Synthesis => "Synthesis",
            RegenTool::Texgen => "TexGen",
            RegenTool::Dyndolod => "DynDOLOD",
            RegenTool::Xlodgen => "xLODGen",
        }
    }

    /// LOD tools: «может быть» at most, never a toast or an automatic rebuild.
    pub fn is_lod(self) -> bool {
        matches!(self, RegenTool::Texgen | RegenTool::Dyndolod | RegenTool::Xlodgen)
    }
}

/// `RegenVerdict`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegenVerdict {
    Fresh,
    Stale,
    LikelyStale,
    MaybeStale,
    Unknown,
    NoOutput,
    OutputOff,
}

impl RegenVerdict {
    /// Pandora / BodySlide warnings, the chip and the toast.
    pub fn is_stale_or_likely(self) -> bool {
        matches!(self, RegenVerdict::Stale | RegenVerdict::LikelyStale)
    }
}

/// `RegenBasis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegenBasis {
    Record,
    Log,
    Times,
    None,
}

/// `RegenReason.certainty`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Certainty {
    Exact,
    Likely,
    Maybe,
}

/// `RegenReason`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenReason {
    pub id: String,
    pub kind: &'static str,
    pub certainty: Certainty,
    /// `"info" | "warning"`.
    pub severity: &'static str,
    pub text: String,
    pub mods: Vec<String>,
    pub plugins: Vec<String>,
    pub count: Option<u64>,
    pub at: Option<String>,
}

/// `RegenOutput`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenOutput {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub enabled: bool,
    pub built_at: Option<String>,
    /// `"dxmod" | "tool-log" | "selection-file" | "install-time" | "unknown"`.
    pub built_at_source: &'static str,
    /// `"dxmod" | "other-on-this-pc" | "elsewhere" | "unknown"`.
    pub built_by: &'static str,
    pub built_for_profile: Option<String>,
    pub shared_with_profiles: Vec<String>,
    pub files: usize,
    pub bytes: u64,
}

/// `RegenPlan.newPatches[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewPatch {
    pub code: String,
    pub name: String,
    #[serde(rename = "mod")]
    pub mod_name: String,
}

/// `RegenPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenPlan {
    /// `"unattended" | "window" | "none"`.
    pub mode: &'static str,
    pub blocked: Option<String>,
    pub estimate_sec: Option<u64>,
    pub estimate_text: String,
    pub new_patches: Vec<NewPatch>,
    pub presets: Vec<String>,
    pub preset: Option<String>,
    pub outfits: Option<usize>,
    pub needs_bytes: Option<u64>,
    pub warnings: Vec<String>,
}

impl RegenPlan {
    pub fn none(blocked: Option<String>) -> RegenPlan {
        RegenPlan {
            mode: "none",
            blocked,
            estimate_sec: None,
            estimate_text: String::new(),
            new_patches: Vec::new(),
            presets: Vec::new(),
            preset: None,
            outfits: None,
            needs_bytes: None,
            warnings: Vec::new(),
        }
    }
}

/// `RegenStatus.inputs`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RegenInputs {
    pub units: usize,
    pub files: usize,
}

/// `RegenStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenStatus {
    pub tool: RegenTool,
    pub name: String,
    pub profile: String,
    pub verdict: RegenVerdict,
    pub basis: RegenBasis,
    pub output: Option<RegenOutput>,
    pub reasons: Vec<RegenReason>,
    pub reason_count: usize,
    pub notes: Vec<String>,
    pub inputs: RegenInputs,
    pub rebuild: RegenPlan,
    pub checked_at: String,
    /// «Вернуть прежний вывод».
    pub undo: RegenUndo,
}

/// `RegenStatus.undo`: whether DXMod can bring the previous output back (a backup of this
/// profile + tool + output exists and the output is exactly as the rebuild left it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenUndo {
    pub available: bool,
    /// When the previous output was built (ISO), when known.
    pub built_at: Option<String>,
    /// Russian, why not.
    pub reason: Option<String>,
}

impl RegenUndo {
    pub fn no(reason: impl Into<String>) -> RegenUndo {
        RegenUndo { available: false, built_at: None, reason: Some(reason.into()) }
    }
}

/// `RegenRun.phase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunPhase {
    Queued,
    Preparing,
    Running,
    Verifying,
    Merging,
    Done,
    Failed,
    Interrupted,
}

/// `RegenRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenRun {
    pub tool: RegenTool,
    pub unattended: bool,
    pub phase: RunPhase,
    pub started_at: Option<String>,
    pub detail: Option<String>,
    pub event_id: Option<String>,
}

/// `RegenReport.notice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegenNotice {
    pub tool: RegenTool,
    pub text: String,
    pub at: String,
}

/// `RegenReport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenReport {
    pub profile: String,
    pub items: Vec<RegenStatus>,
    pub scanning: bool,
    pub running: Option<RegenRun>,
    pub queued: Option<RegenRun>,
    pub recovery: Option<String>,
    pub notice: Option<RegenNotice>,
    pub checked_at: String,
    pub duration_ms: u64,
}

/// `RegenSettings` (`<instance>\dxmod\regen\settings.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegenSettings {
    pub auto_pandora: bool,
    pub toast: bool,
    pub offer_before_launch: bool,
}

impl Default for RegenSettings {
    fn default() -> Self {
        RegenSettings { auto_pandora: false, toast: true, offer_before_launch: true }
    }
}

/// `RegenOptions` without `unattended` (the `opts` of `rebuildOutput`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegenOpts {
    pub tick_patches: Option<Vec<String>>,
    pub preset: Option<String>,
    pub output_mod: Option<String>,
}

/// `RegenResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenResult {
    pub ok: bool,
    pub message: String,
    pub run: Option<crate::tools::ToolRunResult>,
    pub event_id: Option<String>,
    pub status: RegenStatus,
}

/// `RegenBadge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenBadge {
    pub tool: RegenTool,
    pub verdict: RegenVerdict,
    pub reason_count: usize,
    pub label: String,
    pub can_rebuild: bool,
}

impl RegenBadge {
    pub fn of(s: &RegenStatus) -> RegenBadge {
        RegenBadge {
            tool: s.tool,
            verdict: s.verdict,
            reason_count: s.reason_count,
            label: badge_label(s.verdict, s.reason_count, s.basis),
            can_rebuild: s.rebuild.mode != "none" && s.rebuild.blocked.is_none(),
        }
    }
}

/// «Устарел: 2 причины», «Вероятно устарел», «Может быть устаревшим», «Актуален» …
pub fn badge_label(v: RegenVerdict, reasons: usize, basis: RegenBasis) -> String {
    match v {
        RegenVerdict::Fresh if basis == RegenBasis::Record => "Актуален".into(),
        RegenVerdict::Fresh => "Вероятно актуален".into(),
        RegenVerdict::Stale if reasons > 0 => format!(
            "Устарел: {}",
            crate::ru::count(reasons, ["причина", "причины", "причин"])
        ),
        RegenVerdict::Stale => "Устарел".into(),
        RegenVerdict::LikelyStale => "Вероятно устарел".into(),
        RegenVerdict::MaybeStale => "Может быть устаревшим".into(),
        RegenVerdict::Unknown => "Не проверить".into(),
        RegenVerdict::NoOutput => "Вывода нет".into(),
        RegenVerdict::OutputOff => "Вывод выключен в профиле".into(),
    }
}

/// `TimelineEvent.regen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineRegen {
    pub tool: RegenTool,
    /// `"ok" | "failed" | "interrupted"`.
    pub result: String,
    pub reasons: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_names() {
        assert_eq!(serde_json::to_value(RegenTool::Xlodgen).unwrap(), "xlodgen");
        assert_eq!(serde_json::to_value(RegenVerdict::LikelyStale).unwrap(), "likely-stale");
        assert_eq!(serde_json::to_value(RegenVerdict::OutputOff).unwrap(), "output-off");
        assert_eq!(serde_json::to_value(RunPhase::Interrupted).unwrap(), "interrupted");
        let s: RegenSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, RegenSettings::default());
        assert!(!s.auto_pandora && s.toast && s.offer_before_launch);
        let o: RegenOpts = serde_json::from_str(r#"{"tickPatches":["estrus"],"preset":null}"#).unwrap();
        assert_eq!(o.tick_patches.as_deref(), Some(&["estrus".to_string()][..]));
        assert_eq!(badge_label(RegenVerdict::Stale, 2, RegenBasis::Record), "Устарел: 2 причины");
        assert_eq!(badge_label(RegenVerdict::Fresh, 0, RegenBasis::Log), "Вероятно актуален");
    }
}
