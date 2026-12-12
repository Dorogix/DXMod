//! Nexus Mods categories of Skyrim Special Edition (game id 1704) and the DXMod category each
//! one suggests.
//!
//! The ids were read from the Nexus API (`api.nexusmods.com/v2/graphql`, `mods` filtered by
//! game and category name, `modCategory { categoryId name }`) on 2026-11-14; they are the ids
//! of the category pages (`/skyrimspecialedition/mods/categories/<id>/`), the `category`
//! of MO2's download `.meta` files and `nexusCategory` of `meta.ini`.

/// `(nexus id, nexus name, DXMod category id or "" when it says nothing, strong)`.
/// "Strong" categories decide on their own; weak ones only add to the file evidence.
pub const NEXUS_CATEGORIES: &[(i64, &str, &str, bool)] = &[
    (22, "Buildings", "cities-locations", false),
    (24, "Gameplay", "gameplay", false),
    (25, "Guilds/Factions", "quests", false),
    (26, "Body, Face, and Hair", "body-physics", false),
    (27, "Items and Objects - Player", "armor-weapons", false),
    (28, "Miscellaneous", "", false),
    (29, "Models and Textures", "textures", false),
    (33, "NPC", "characters-npc", true),
    (
        34,
        "Races, Classes, and Birthsigns",
        "characters-npc",
        false,
    ),
    (35, "Quests and Adventures", "quests", true),
    (36, "Weapons and Armour", "armor-weapons", true),
    (39, "Utilities", "frameworks", false),
    (40, "Cheats and God items", "gameplay", false),
    (42, "User Interface", "ui", true),
    (43, "Save Games", "", false),
    (51, "Animation", "animations", true),
    (
        53,
        "Cities, Towns, Villages, and Hamlets",
        "cities-locations",
        true,
    ),
    (54, "Armour", "armor-weapons", true),
    (55, "Weapons", "armor-weapons", true),
    (60, "Clothing and Accessories", "armor-weapons", true),
    (62, "Visuals and Graphics", "textures", false),
    (
        65,
        "Followers & Companions - Creatures",
        "characters-npc",
        true,
    ),
    (67, "Player homes", "cities-locations", true),
    (73, "Skills and Leveling", "gameplay", true),
    (74, "Environmental", "landscape-environment", false),
    (75, "Magic - Spells & Enchantments", "gameplay", true),
    (76, "Stealth", "gameplay", true),
    (77, "Combat", "gameplay", true),
    (78, "Immersion", "gameplay", false),
    (79, "Overhauls", "gameplay", false),
    (82, "Modders Resources", "frameworks", false),
    (83, "Creatures and Mounts", "characters-npc", false),
    (84, "Patches", "patches", true),
    (85, "Items and Objects - World", "models", false),
    (88, "Dungeons", "cities-locations", true),
    (89, "Locations - New", "cities-locations", true),
    (90, "Locations - Vanilla", "cities-locations", false),
    (
        92,
        "Collectables, Treasure Hunts, and Puzzles",
        "quests",
        false,
    ),
    (93, "Magic - Gameplay", "gameplay", true),
    (94, "Alchemy", "gameplay", true),
    (95, "Bug Fixes", "fixes", true),
    (96, "Followers & Companions", "characters-npc", true),
    (97, "Presets - ENB and ReShade", "presets-enb", true),
    (100, "Crafting", "gameplay", true),
    (103, "Armour - Shields", "armor-weapons", true),
    (104, "Shouts", "gameplay", true),
    (108, "VR", "", false),
    (110, "Audio", "audio", true),
];

/// The DXMod category a Nexus category suggests, with its Nexus name and strength.
pub fn category_of(nexus_id: i64) -> Option<(&'static str, &'static str, bool)> {
    NEXUS_CATEGORIES
        .iter()
        .find(|(id, ..)| *id == nexus_id)
        .filter(|(_, _, cat, _)| !cat.is_empty())
        .map(|&(_, name, cat, strong)| (cat, name, strong))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_consistent() {
        for (id, _, cat, _) in NEXUS_CATEGORIES {
            assert!(
                cat.is_empty() || crate::classify::category_def(cat).is_some(),
                "{id} -> unknown category {cat}"
            );
        }
        assert_eq!(category_of(51).unwrap().0, "animations");
        assert!(category_of(28).is_none());
        assert!(category_of(9999).is_none());
    }
}
