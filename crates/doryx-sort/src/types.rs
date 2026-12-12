//! Types shared by both engines. Serialised shapes match `app/src/api/contract.ts`.

use serde::{Deserialize, Serialize};

/// What is being sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Mod,
    Plugin,
}

/// How sure a rule is. Ordered: `Low < Medium < High`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// "Item `above` must be placed above item `below`". Items are indices into the current list
/// (mods: priority, row 0 = top = loses conflicts; plugins: load order index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    pub above: usize,
    pub below: usize,
    pub confidence: Confidence,
    /// Russian explanation shown for the item that moves because of this constraint,
    /// e.g. «Патч для «X» должен стоять ниже «X»: «X» перекрывает 12 его файлов».
    pub reason: String,
    /// Names the reason refers to (shown as chips).
    pub related: Vec<String>,
    /// Id of the user/builtin rule that produced it, if any.
    pub rule_id: Option<String>,
}

/// `SortMove` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortMove {
    pub kind: ItemKind,
    pub name: String,
    pub from_index: usize,
    pub to_index: usize,
    /// Place right after this item (`None` = very top). It is always an item that does not
    /// move, so any subset of moves can be applied.
    pub after: Option<String>,
    pub reason: String,
    pub confidence: Confidence,
    pub related: Vec<String>,
    pub rule_id: Option<String>,
    pub selected: bool,
}

/// `SortWarning.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WarningKind {
    Cycle,
    Locked,
    MissingMaster,
    Masterlist,
    Loot,
    Other,
}

/// `SortWarning.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// `SortWarning` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortWarning {
    pub kind: WarningKind,
    pub severity: Severity,
    pub text: String,
    pub names: Vec<String>,
}

/// `SortRule.relation`: the subject must be below / above the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Relation {
    Below,
    Above,
}

/// `SortRule.source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSource {
    User,
    Builtin,
}

/// `SortRule` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortRule {
    pub id: String,
    pub kind: ItemKind,
    pub subject: String,
    pub relation: Relation,
    pub target: String,
    pub source: RuleSource,
    pub note: Option<String>,
}

/// Result of one engine run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineOutput {
    /// In new-order sequence (`to_index` ascending).
    pub moves: Vec<SortMove>,
    pub warnings: Vec<SortWarning>,
    /// Number of constraints/rules that took part (for `SortPreview.stats.rules`).
    pub rules_used: usize,
}
