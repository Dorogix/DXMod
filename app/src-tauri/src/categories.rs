//! Mod category names for `meta.ini` category ids: the instance's `categories.dat`
//! (`id|name|parent` or the legacy `id|name|nexusIds|parent`) when it exists, otherwise
//! MO2's built-in default table (`CategoryFactory::loadDefaultCategories`), in Russian.
//!
//! [`list`] is `listCategories` (MO2 parity, part 2): the same categories with their parents
//! and Nexus ids (the 4-cell lines' own, plus MO2 2.5's `nexuscatmap.dat` `catId|name|nexusId`).
//! The names are the ones `ModRow.category` shows.

use std::collections::HashMap;
use std::path::Path;

use crate::api::CategoryInfo;

/// MO2's default categories (id, Russian name, parent id) in MO2's order. MO2 declares id 39
/// twice («Voice», then «Tattoos» under «Body, Face, & Hair»); the later one wins there, so only
/// it is listed.
const DEFAULTS: &[(i32, &str, i32)] = &[
    (1, "Анимации", 0),
    (52, "Позы", 1),
    (2, "Броня", 0),
    (53, "Силовая броня", 2),
    (3, "Звук", 0),
    (38, "Музыка", 0),
    (5, "Одежда", 0),
    (41, "Украшения", 5),
    (42, "Рюкзаки", 5),
    (6, "Коллекционное", 0),
    (28, "Спутники", 0),
    (7, "Существа и транспорт", 0),
    (8, "Фракции", 0),
    (9, "Геймплей", 0),
    (27, "Бой", 9),
    (43, "Ремесло", 9),
    (48, "Переработки", 9),
    (49, "Перки", 9),
    (54, "Радио", 9),
    (55, "Крики", 9),
    (22, "Навыки и уровни", 9),
    (58, "Погода и освещение", 9),
    (44, "Снаряжение", 43),
    (45, "Дом и поселение", 43),
    (10, "Тело, лицо и волосы", 0),
    (39, "Татуировки", 10),
    (40, "Пресеты персонажей", 0),
    (11, "Предметы", 0),
    (32, "Торговля", 0),
    (37, "Боеприпасы", 11),
    (19, "Оружие", 11),
    (36, "Комплекты оружия и брони", 11),
    (23, "Дома игрока", 0),
    (25, "Замки и поместья", 23),
    (51, "Поселения", 23),
    (12, "Локации", 0),
    (4, "Города", 12),
    (31, "Изменения ландшафта", 0),
    (29, "Окружение", 0),
    (30, "Погружение", 0),
    (20, "Магия", 0),
    (21, "Модели и текстуры", 0),
    (33, "Ресурсы для моддеров", 0),
    (13, "NPC", 0),
    (24, "Исправления", 0),
    (14, "Патчи", 24),
    (35, "Утилиты", 0),
    (26, "Читы", 0),
    (15, "Квесты", 0),
    (16, "Расы и классы", 0),
    (34, "Скрытность", 0),
    (17, "Интерфейс", 0),
    (18, "Визуал", 0),
    (50, "Пип-бой", 18),
    (46, "Пресеты шейдеров", 0),
    (47, "Разное", 0),
];

/// MO2's category file inside the instance folder.
pub const FILE: &str = "categories.dat";
/// MO2 2.5's Nexus category map (`catId|nexus name|nexusId`).
pub const NEXUS_MAP_FILE: &str = "nexuscatmap.dat";

/// Category id → name.
#[derive(Debug, Clone, Default)]
pub struct Categories(HashMap<i32, String>);

impl Categories {
    /// Loads `<instance>\categories.dat`, falling back to the built-in table.
    pub fn load(instance_dir: &Path) -> Categories {
        Categories(list(instance_dir).into_iter().map(|c| (c.id, c.name)).collect())
    }

    /// Name of a category id; unknown ids are shown as `#<id>`.
    pub fn name(&self, id: i32) -> String {
        self.0.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
    }
}

/// The categories of `categories.dat` in its order (a later line of an id replaces the earlier
/// one in place, as MO2's id map does), with the Nexus ids of `nexuscatmap.dat`; MO2's default
/// list when the file is missing or has no usable line.
pub fn list(instance_dir: &Path) -> Vec<CategoryInfo> {
    let mut out: Vec<CategoryInfo> = Vec::new();
    if let Ok(data) = std::fs::read(instance_dir.join(FILE)) {
        for line in String::from_utf8_lossy(&data).lines() {
            let cells: Vec<&str> = line.split('|').collect();
            let (nexus, parent) = match cells.len() {
                3 => ("", cells[2]),
                4 => (cells[2], cells[3]),
                _ => continue,
            };
            let Ok(id) = cells[0].trim().parse::<i32>() else { continue };
            let name = cells[1].trim();
            if id <= 0 || name.is_empty() {
                continue;
            }
            let c = CategoryInfo {
                id,
                name: name.to_string(),
                parent_id: parent.trim().parse::<i32>().unwrap_or(0).max(0),
                nexus_ids: nexus.split(',').filter_map(|n| n.trim().parse::<i32>().ok()).collect(),
            };
            match out.iter_mut().find(|o| o.id == id) {
                Some(o) => *o = c,
                None => out.push(c),
            }
        }
    }
    if out.is_empty() {
        out = DEFAULTS
            .iter()
            .map(|(id, name, parent)| CategoryInfo { id: *id, name: (*name).into(), parent_id: *parent, nexus_ids: Vec::new() })
            .collect();
    }
    if let Ok(data) = std::fs::read(instance_dir.join(NEXUS_MAP_FILE)) {
        for line in String::from_utf8_lossy(&data).lines() {
            let cells: Vec<&str> = line.split('|').collect();
            if cells.len() != 3 {
                continue;
            }
            let (Ok(cat), Ok(nexus)) = (cells[0].trim().parse::<i32>(), cells[2].trim().parse::<i32>()) else { continue };
            if let Some(c) = out.iter_mut().find(|c| c.id == cat)
                && !c.nexus_ids.contains(&nexus)
            {
                c.nexus_ids.push(nexus);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_dat_file() {
        let dir = std::env::temp_dir().join(format!("dxmod-cat-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let c = Categories::load(&dir);
        assert_eq!(c.name(39), "Татуировки");
        assert_eq!(c.name(24), "Исправления");
        assert_eq!(c.name(999), "#999");
        let all = list(&dir);
        assert_eq!(all.len(), DEFAULTS.len());
        assert_eq!(all.iter().filter(|c| c.id == 39).count(), 1, "id 39 once");
        let patches = all.iter().find(|c| c.id == 14).unwrap();
        assert_eq!((patches.name.as_str(), patches.parent_id), ("Патчи", 24));
        assert_eq!((all[0].id, all[1].id, all[1].parent_id), (1, 52, 1), "MO2's order");
        std::fs::write(
            dir.join("categories.dat"),
            "24|My Fixes|0\n7|Legacy|1,2|0\nbad line\n0|Zero|0\n25|Sub|24\n24|Fixes again|0\n",
        )
        .unwrap();
        std::fs::write(dir.join("nexuscatmap.dat"), "24|Bug Fixes|95\n7|Legacy|3\n99|Nope|1\n").unwrap();
        let c = Categories::load(&dir);
        assert_eq!(c.name(24), "Fixes again");
        assert_eq!(c.name(7), "Legacy");
        assert_eq!(c.name(1), "#1");
        let all = list(&dir);
        let got: Vec<(i32, &str, i32, Vec<i32>)> =
            all.iter().map(|c| (c.id, c.name.as_str(), c.parent_id, c.nexus_ids.clone())).collect();
        assert_eq!(
            got,
            [(24, "Fixes again", 0, vec![95]), (7, "Legacy", 0, vec![1, 2, 3]), (25, "Sub", 24, vec![])]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
