//! Categories by hand (MO2 parity, part 2): `setModCategories` writes `meta.ini` `category` the
//! way MO2 2.5's `ModInfoRegular::saveMeta` does — the primary category, a comma, then the other
//! ones ascending (`std::set`): `"14,"` for one category, `"39,13,28"` for three, `"-1,"` when
//! none is left (MO2's «no primary»; the owner's build has hundreds of each). A `QString` value
//! with a comma, so Qt writes it in quotes. `ModRow.category` then shows the primary category's
//! name (`categories.dat` or MO2's default list). Metadata only: no event, no backup (as part 1's
//! notes).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use doryx_core::{MetaIni, ModKind};

use super::{meta, row_of};
use crate::error::{AppError, AppResult};
use crate::state::Core;

/// MO2's `category` value of `ids` (`ids[0]` = primary; duplicates and the primary among the
/// others dropped); `[]` = `-1,`.
pub fn category_value(ids: &[i32]) -> String {
    let Some(&primary) = ids.first() else {
        return "-1,".into();
    };
    let others: BTreeSet<i32> = ids[1..].iter().copied().filter(|&i| i != primary).collect();
    let rest: Vec<String> = others.iter().map(i32::to_string).collect();
    format!("{primary},{}", rest.join(","))
}

/// Whether `meta` already holds `ids` as MO2 reads them (the primary and the set).
fn same(meta: Option<&MetaIni>, ids: &[i32]) -> bool {
    let (now, primary) = meta.map_or((Vec::new(), None), |m| (m.categories.clone(), m.primary_category));
    let now: HashSet<i32> = now.into_iter().collect();
    let want: HashSet<i32> = ids.iter().copied().collect();
    now == want && primary == ids.first().copied()
}

impl Core {
    /// `setModCategories(ids, categoryIds)`: `categoryIds[0]` is the primary one; `[]` clears.
    /// Every id must be a category of `listCategories` (refused otherwise); duplicates are
    /// dropped. Separators and rows without a folder are skipped; unknown row ids are refused
    /// (nothing written). Only files whose categories change are written.
    pub fn set_mod_categories(self: &Arc<Self>, ids: &[u32], category_ids: &[i64]) -> AppResult<()> {
        self.wait_ready();
        let known = self.with_session(|s| {
            ids.iter().try_for_each(|&id| row_of(s, id).map(drop))?;
            Ok(crate::categories::list(&s.instance.dir))
        })?;
        let mut wanted: Vec<i32> = Vec::new();
        for &c in category_ids {
            let ok = i32::try_from(c).ok().filter(|c| known.iter().any(|k| k.id == *c));
            let Some(c) = ok else {
                return Err(AppError::new(format!("Нет категории с номером {c} — обновите список категорий.")));
            };
            if !wanted.contains(&c) {
                wanted.push(c);
            }
        }
        let value = category_value(&wanted);
        self.le_refusal()?;
        let _install = self.le_install()?;
        let changed = self.with_session_mut(|s| {
            self.le_refusal_in(s)?;
            let mut changed = false;
            let mut seen: HashSet<usize> = HashSet::new();
            for &id in ids {
                let row = row_of(s, id)?;
                if matches!(row.kind, ModKind::Separator | ModKind::Foreign) || !seen.insert(row.index) {
                    continue;
                }
                let Some(dir) = row.dir.clone() else { continue };
                let old = meta::read(&dir).map_err(AppError::new)?;
                let parsed = old.as_deref().map(MetaIni::parse);
                if same(parsed.as_ref(), &wanted) {
                    continue;
                }
                let mut e = meta::Editor::new(old);
                e.set("category", &value);
                let Some(new) = e.finish() else { continue };
                meta::write(&dir, &new).map_err(AppError::new)?;
                if let Some(m) = s.profile.mods.get_mut(row.index) {
                    m.meta = Some(MetaIni::parse(&new));
                    m.meta_error = None;
                }
                changed = true;
            }
            // The names shown follow `categories.dat` as it is now.
            s.categories = crate::categories::Categories::load(&s.instance.dir);
            Ok(changed)
        })?;
        if changed {
            self.events.mods_changed();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_mo2s() {
        assert_eq!(category_value(&[14]), "14,");
        assert_eq!(category_value(&[39, 28, 13]), "39,13,28");
        assert_eq!(category_value(&[13, 3, 13, 3]), "13,3");
        assert_eq!(category_value(&[]), "-1,");
        // Written as Qt writes a QString with a comma, and read back as MO2 reads it.
        assert_eq!(doryx_install::archive::ini::escape_value(&category_value(&[14])), "\"14,\"");
        for ids in [vec![14], vec![39, 13, 28], vec![]] {
            let line = format!("[General]\r\ncategory={}\r\n", doryx_install::archive::ini::escape_value(&category_value(&ids)));
            let m = MetaIni::parse(line.as_bytes());
            assert_eq!(m.primary_category, ids.first().copied(), "{line}");
            let mut want = ids.clone();
            want.sort();
            let mut got = m.categories.clone();
            got.sort();
            assert_eq!(got, want, "{line}");
            assert!(same(Some(&m), &ids));
        }
        assert!(same(None, &[]));
        assert!(!same(None, &[1]));
    }
}
