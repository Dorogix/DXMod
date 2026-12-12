//! «Поднять уровень» on synthetic saves: the index, the locator with every guard, the patch.

use super::super::fixture::{Fixture, fixture_save};
use super::*;

fn save(fx: &Fixture) -> (Vec<u8>, Ess) {
    let data = fixture_save(fx);
    (data.clone(), Ess::parse(data).unwrap())
}

fn player() -> Fixture {
    Fixture {
        player_form: true,
        ..Fixture::default()
    }
}

#[test]
fn thresholds_are_vanilla() {
    assert_eq!(xp_for_level(1), 100);
    assert_eq!(xp_for_level(2), 125);
    assert_eq!(xp_between(2, 5), 125 + 150 + 175);
    assert_eq!(xp_between(1, 81), 87_000);
    assert_eq!(xp_between(3, 3), 0);
}

#[test]
fn index_finds_every_change_form() {
    let (_, ess) = save(&player());
    let idx = ess.change_form_index().unwrap();
    assert_eq!(idx.forms.len(), 4);
    let p = idx.get(PLAYER_REF);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].kind, p[0].version, p[0].len2), (ACHR_TYPE, 78, 0));
    // The three other forms, of all three length sizes.
    assert_eq!(idx.get(0x14).len(), 1);
    let span = |r: u32| {
        let f = idx.get(r)[0];
        f.data.1 - f.data.0
    };
    assert_eq!((span(0x14), span(0x40_0001), span(0x07)), (3, 4, 2));
    assert!(idx.get(0x12_3456).is_empty());
}

#[test]
fn level_up_patches_exactly_the_two_xp_fields() {
    let (data, ess) = save(&player());
    let p = locate_player_xp(&ess).unwrap();
    assert_eq!((p.level, p.xp, p.threshold), (2, 103.0, 125.0));
    assert_eq!(p.header_offset, ess.header.xp_offset);
    assert_eq!(data[p.skills_offset..p.skills_offset + 4], 103.0f32.to_le_bytes());
    let up = plan(&p, 5).unwrap();
    assert_eq!((up.xp_to_add, up.new_xp, up.level_ups()), (450, 553.0, 3));
    let out = write(&ess, &up).unwrap();
    assert_eq!(out.len(), data.len());
    let diff: Vec<usize> = (0..out.len()).filter(|&i| out[i] != data[i]).collect();
    assert!(!diff.is_empty() && diff.len() <= 8, "{diff:?}");
    for i in &diff {
        assert!(
            (p.header_offset..p.header_offset + 4).contains(i)
                || (p.skills_offset..p.skills_offset + 4).contains(i)
        );
    }
    verify(&ess, &out, &up).unwrap();
    let again = Ess::parse(out.clone()).unwrap();
    assert_eq!(
        (again.header.cur_xp, again.header.lvl_xp, again.header.level),
        (553.0, 125.0, 2)
    );
    assert!(again.papyrus.is_ok());
    let p2 = locate_player_xp(&again).unwrap();
    assert_eq!((p2.xp, p2.skills_offset), (553.0, p.skills_offset));
    // A banked level-up now: the new save is not levelled again before the game took it.
    assert!(matches!(plan(&p2, 6), Err(LevelError::Banked(_))));
    // An unchanged rewrite of the new file (the cleaner's writer) gives the same bytes.
    assert_eq!(
        super::super::clean(&again, &Default::default()).unwrap().bytes,
        out
    );
    // A tampered result is caught.
    let mut bad = out.clone();
    bad[p.skills_offset - 20] ^= 1;
    assert!(verify(&ess, &bad, &up).is_err());
}

#[test]
fn targets_and_banked_xp_are_refused() {
    let (_, ess) = save(&player());
    let p = locate_player_xp(&ess).unwrap();
    for t in [0, 1, 2, 82, 1000] {
        assert!(matches!(plan(&p, t), Err(LevelError::Target(_))), "{t}");
    }
    let top = plan(&p, 81).unwrap();
    assert_eq!(top.xp_to_add, xp_between(2, 81));
    assert_eq!(top.new_xp, 103.0 + xp_between(2, 81) as f32);
    // Save28: 121 of 100 at level 1 — the game offers that level-up itself.
    let (_, ess) = save(&Fixture {
        level: 1,
        xp: 121.0,
        ..player()
    });
    let p = locate_player_xp(&ess).unwrap();
    let e = plan(&p, 3).unwrap_err();
    assert!(
        matches!(e, LevelError::Banked(_)) && e.to_string().contains("121 из 100"),
        "{e}"
    );
    // Level 1 with zero XP, fractional XP, the last level.
    for (lv, xp) in [(1, 0.0f32), (7, 12.75), (80, 2074.5)] {
        let (data, ess) = save(&Fixture {
            level: lv,
            xp,
            ..player()
        });
        let p = locate_player_xp(&ess).unwrap();
        let up = plan(&p, 81).unwrap();
        assert_eq!(up.new_xp as f64, xp as f64 + xp_between(lv, 81) as f64);
        let out = write(&ess, &up).unwrap();
        verify(&ess, &out, &up).unwrap();
        assert_eq!(out.len(), data.len());
    }
}

#[test]
fn level_81_and_above_is_refused_plainly() {
    for lv in [81, 85, 252] {
        let (_, ess) = save(&Fixture {
            level: lv,
            ..player()
        });
        let e = locate_player_xp(&ess).unwrap_err();
        assert!(matches!(e, LevelError::Target(_)), "{lv}: {e:?}");
        assert_eq!(
            e.to_string(),
            format!(
                "Персонаж уже на уровне {lv}. DXMod поднимает уровень только до 81 — это все \
                 навыки на 100."
            )
        );
        // The same, first, for a compressed save of such a character.
        let (_, z) = save(&Fixture {
            level: lv,
            compression: Compression::Lz4,
            ..player()
        });
        assert_eq!(locate_player_xp(&z).unwrap_err(), e);
    }
    // plan() refuses it too (a PlayerXp made by hand).
    let (_, ess) = save(&Fixture {
        level: 80,
        xp: 10.0,
        ..player()
    });
    let mut p = locate_player_xp(&ess).unwrap();
    p.level = 81;
    assert_eq!(plan(&p, 82).unwrap_err(), max_level_reached(81));
}

/// The save with the bytes at `at` replaced by `with`, parsed.
fn tamper(data: &[u8], at: usize, with: &[u8]) -> Ess {
    let mut d = data.to_vec();
    d[at..at + with.len()].copy_from_slice(with);
    Ess::parse(d).unwrap()
}

#[test]
fn every_guard_refuses() {
    let (data, ess) = save(&player());
    let p = locate_player_xp(&ess).unwrap();
    let s = p.skills_offset;
    let layout_err = |e: &Ess| matches!(locate_player_xp(e), Err(LevelError::Layout(_)));
    // count ≠ 18
    assert!(layout_err(&tamper(&data, s + 8, &17u32.to_le_bytes())));
    // an implausible skill record
    assert!(layout_err(&tamper(&data, s + 12, &f32::NAN.to_le_bytes())));
    // the pair twice (ambiguous): the 8 bytes before PlayerSkills become xp + threshold too
    let mut pair = 103.0f32.to_le_bytes().to_vec();
    pair.extend_from_slice(&125.0f32.to_le_bytes());
    let e = locate_player_xp(&tamper(&data, s - 8, &pair)).unwrap_err();
    assert!(e.to_string().contains("2 раз"), "{e}");
    // the pair missing: PlayerSkills.xp differs from the header
    assert!(layout_err(&tamper(&data, s, &104.0f32.to_le_bytes())));
    // a threshold that is not 75 + 25·level (header and PlayerSkills both say 130)
    let mut d = data.clone();
    d[p.header_offset + 4..p.header_offset + 8].copy_from_slice(&130.0f32.to_le_bytes());
    d[s + 4..s + 8].copy_from_slice(&130.0f32.to_le_bytes());
    let e = locate_player_xp(&Ess::parse(d).unwrap()).unwrap_err();
    assert!(e.to_string().contains("fXPLevelUp"), "{e}");
    // no player form at all
    let (_, plain) = save(&Fixture::default());
    assert!(layout_err(&plain));
    // a compressed player form (length2 ≠ 0)
    let form = ess.header.head_len + p.form.start;
    let e = locate_player_xp(&tamper(&data, form + 3 + 4 + 2 + 2, &5u16.to_le_bytes())).unwrap_err();
    assert!(matches!(e, LevelError::Compressed(_)), "{e}");
    // a form of another type (REFR)
    assert!(layout_err(&tamper(&data, form + 3 + 4, &[0x40])));
    // two player forms: the RefID of the first form (00 00 14) becomes 40 00 14
    assert!(layout_err(&tamper(
        &data,
        ess.header.head_len + ess.layout.change_forms.0,
        &[0x40]
    )));
    // compressed saves
    for c in [Compression::Zlib, Compression::Lz4] {
        let (_, z) = save(&Fixture {
            compression: c,
            ..player()
        });
        assert!(matches!(
            locate_player_xp(&z),
            Err(LevelError::Compressed(_))
        ));
    }
    // another header version / form version
    let v = |e: Ess| matches!(locate_player_xp(&e), Err(LevelError::Version(_)));
    assert!(v(tamper(&data, 17, &13u32.to_le_bytes())));
    assert!(v(tamper(&data, ess.header.head_len, &[79])));
    // write refuses when the old value is not where the plan says
    let up = plan(&p, 3).unwrap();
    let mut moved = up.clone();
    moved.player.skills_offset += 4;
    assert!(write(&ess, &moved).is_err());
}
