//! Install plan: which source files go where inside the new mod folder.

use std::collections::HashMap;

/// One file to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    /// Path inside the source (archive), `/`-separated, original case.
    pub source: String,
    /// Destination path inside the mod folder, `/`-separated (e.g. `SKSE/Plugins/x.dll`, or
    /// `Root/skse64_loader.exe` for files that go next to SkyrimSE.exe).
    pub dest: String,
    /// When two files map to the same `dest`, the higher priority wins; equal priority: the
    /// later entry wins (FOMOD semantics).
    pub priority: i32,
}

/// The complete plan for one install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallPlan {
    pub files: Vec<PlannedFile>,
}

impl InstallPlan {
    /// Resolves destination conflicts (case-insensitive) by priority, keeping plan order
    /// otherwise. Returns the files that will actually be written.
    pub fn resolved(&self) -> Vec<&PlannedFile> {
        let mut best: HashMap<String, usize> = HashMap::new();
        for (i, f) in self.files.iter().enumerate() {
            let key = crate::source::norm(&f.dest);
            match best.get(&key) {
                Some(&j) if self.files[j].priority > f.priority => {}
                _ => {
                    best.insert(key, i);
                }
            }
        }
        let mut keep: Vec<usize> = best.into_values().collect();
        keep.sort_unstable();
        keep.into_iter().map(|i| &self.files[i]).collect()
    }

    /// Plugin files (`.esp/.esm/.esl`) at the top level of the mod (i.e. in Data).
    pub fn plugins(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .resolved()
            .into_iter()
            .map(|f| f.dest.as_str())
            .filter(|d| !d.contains('/'))
            .filter(|d| {
                let l = d.to_lowercase();
                l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
            })
            .map(str::to_owned)
            .collect();
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(source: &str, dest: &str, priority: i32) -> PlannedFile {
        PlannedFile { source: source.into(), dest: dest.into(), priority }
    }

    #[test]
    fn priority_and_order_resolve_conflicts() {
        let plan = InstallPlan {
            files: vec![
                f("a/x.dds", "textures/x.dds", 0),
                f("b/x.dds", "Textures/X.dds", 0),
                f("c/y.dds", "textures/y.dds", 5),
                f("d/y.dds", "textures/y.dds", 1),
                f("p.esp", "P.esp", 0),
                f("Root/skse64_loader.exe", "Root/skse64_loader.exe", 0),
            ],
        };
        let r: Vec<&str> = plan.resolved().into_iter().map(|p| p.source.as_str()).collect();
        assert_eq!(r, ["b/x.dds", "c/y.dds", "p.esp", "Root/skse64_loader.exe"]);
        assert_eq!(plan.plugins(), ["P.esp"]);
    }
}
