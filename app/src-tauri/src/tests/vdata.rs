//! «Конфликты наглядно» / «Виртуальный Data»: the tree of a fake instance with real DDS, BSA
//! (LZ4 frames) and NIF fixtures — lists, search, origins, compare, previews through the
//! `dxpreview` handler (tokens, 410), the mesh buffer layout, reveal, changed files, profile
//! switches; plus ignored read-only runs on the owner's build (numbers of the design note §1).

use std::io::Cursor;

use super::*;
use crate::vdata::EV_VDATA;
use crate::vdata::model::*;
use doryx_insight::bsa::{TestEntry, write_test_bsa};
use doryx_insight::dds::{Format, write_test_dds};
use doryx_insight::nif::fixture::sample_mesh;

/// A BC1 block of one 565 colour.
fn bc1(colour: u16) -> impl Fn(u32, u32, usize) -> u8 {
    move |_, _, i| {
        let b = colour.to_le_bytes();
        [b[0], b[1], b[0], b[1], 0, 0, 0, 0][i % 8]
    }
}

const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;

/// The fake instance plus textures, meshes and archives (ascending priority: SKSE64 (Root),
/// Base Mod, Patch Mod, Broken Mod, Tools Mod; plugins BaseMod.esm, Patch.esp, Broken.esp).
fn vdata_instance(name: &str) -> Fake {
    let f = fake_instance(name);
    let sky_base = write_test_dds(Format::Bc1, 64, 64, 3, false, None, bc1(RED));
    let sky_patch = write_test_dds(Format::Bc1, 128, 128, 4, false, None, bc1(GREEN));
    let only_base = write_test_dds(Format::Bc1, 32, 32, 1, false, None, bc1(RED));
    let only_patch = write_test_dds(Format::Bc1, 32, 32, 1, false, None, bc1(BLUE));
    let vanilla = write_test_dds(Format::Bc1, 16, 16, 1, false, None, bc1(GREEN));
    let mesh = sample_mesh(r"textures\sky.dds");
    let m = &f.mods;
    write(&m.join(r"Base Mod\textures\sky.dds"), &sky_base);
    write(&m.join(r"Base Mod\textures\same.txt"), "same content");
    write(&m.join(r"Base Mod\meshes\box.nif"), &mesh);
    write(
        &m.join(r"Base Mod\BaseMod.bsa"),
        write_test_bsa(
            105,
            &[
                TestEntry { folder: "textures", name: "sky.dds", data: &sky_base, compressed: true },
                TestEntry { folder: r"textures\arch", name: "only.dds", data: &only_base, compressed: true },
                TestEntry { folder: "meshes", name: "arch.nif", data: &mesh, compressed: false },
            ],
            true,
            false,
        ),
    );
    write(&m.join(r"Patch Mod\textures\sky.dds"), &sky_patch);
    write(&m.join(r"Patch Mod\textures\same.txt"), "same content");
    write(
        &m.join(r"Patch Mod\Patch.bsa"),
        write_test_bsa(
            105,
            &[TestEntry { folder: r"textures\arch", name: "only.dds", data: &only_patch, compressed: true }],
            false,
            true,
        ),
    );
    write(
        &f.data.join("Skyrim - Misc.bsa"),
        write_test_bsa(
            104,
            &[TestEntry { folder: r"textures\vanilla", name: "v.dds", data: &vanilla, compressed: true }],
            false,
            false,
        ),
    );
    write(
        &f.data.join("Unused.bsa"),
        write_test_bsa(105, &[TestEntry { folder: "x", name: "y.txt", data: b"y", compressed: false }], false, false),
    );
    write(&f.inst.join(r"overwrite\textures\ow.txt"), "ow");
    write(
        &f.profile.join("Skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nsResourceArchiveList=Skyrim - Misc.bsa, Missing Thing.bsa\r\nsResourceArchiveList2=\r\n",
    );
    f
}

fn opened(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = open(f);
    assert!(core.wait_vdata(Duration::from_secs(60)));
    (core, log)
}

fn names(p: &VDataPage) -> Vec<String> {
    p.entries.iter().map(|e| e.name.clone()).collect()
}

fn list(core: &Core, path: &str, opts: VDataListOptions) -> VDataPage {
    core.list_vdata(path, &VDataListOptions { limit: if opts.limit == 0 { 500 } else { opts.limit }, ..opts })
        .unwrap()
}

fn status_wait(core: &Core) -> VDataStatus {
    for _ in 0..600 {
        let s = core.get_vdata_status().unwrap();
        if s.state == BuildState::Ready && s.archive_layer == BuildState::Ready {
            return s;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("vdata never got ready: {:?}", core.get_vdata_status());
}

#[test]
fn vdata_lists_searches_and_origins() {
    let f = vdata_instance("vdata-list");
    let (core, log) = opened(&f);
    let st = status_wait(&core);
    assert_eq!(st.loose_files, 17, "{st:?}");
    assert_eq!(st.archive_files, 3, "v.dds, arch.nif, arch\\only.dds");
    assert_eq!(st.files, 20);
    assert_eq!(st.conflicts, 3, "a.txt, sky.dds, same.txt; only.dds (two archives) is not counted here");
    assert_eq!(st.archives.loaded, 3);
    assert_eq!(st.archives.not_loaded, ["Unused.bsa"]);
    assert_eq!(st.archives.missing_in_ini, ["Missing Thing.bsa"]);
    assert!(lock(&log).iter().any(|(n, v)| n == EV_VDATA && v["archiveLayer"] == "ready"));

    // The Data root hides Root; the pseudo-root lists it.
    let root = list(&core, "", VDataListOptions::default());
    assert_eq!(root.folder.name, "Data");
    let rn = names(&root);
    assert!(!rn.iter().any(|n| n.eq_ignore_ascii_case("root")), "{rn:?}");
    assert_eq!(&rn[..2], ["meshes", "textures"], "folders first, by name: {rn:?}");
    assert!(rn.contains(&"Skyrim.esm".to_string()));
    let r = list(&core, ROOT_PATH, VDataListOptions::default());
    assert_eq!(r.folder.name, "Корень игры (Root)");
    assert_eq!(names(&r), ["skse64_1_6_1170.dll", "skse64_loader.exe"]);
    assert_eq!(r.entries[0].path, format!("{ROOT_PATH}\\skse64_1_6_1170.dll"));
    let o = core.get_file_origins(&r.entries[1].path).unwrap();
    assert_eq!(o.origins[0].name, "SKSE64");
    assert!(o.note.as_deref().unwrap().contains("рядом с SkyrimSE.exe"));

    // textures: folders first, then files; conflicts and winners.
    let t = list(&core, "textures", VDataListOptions::default());
    assert_eq!(
        names(&t),
        ["arch", "vanilla", "a.txt", "only_base.txt", "ow.txt", "same.txt", "sky.dds"]
    );
    assert_eq!(t.folder.files, 7);
    assert_eq!(t.folder.conflicts, 3);
    let sky = t.entries.iter().find(|e| e.name == "sky.dds").unwrap();
    assert_eq!(sky.conflict, VDataConflict::Loose);
    assert_eq!(sky.providers, 3, "two loose + one archive copy");
    assert_eq!(sky.winner.as_ref().unwrap().name, "Patch Mod");
    assert_eq!(sky.kind, Some(VDataFileKind::Texture));
    let arch = t.entries.iter().find(|e| e.name == "arch").unwrap();
    assert!(arch.is_folder);
    assert_eq!((arch.files, arch.conflicts), (1, 0));
    let only = list(&core, r"textures\arch", VDataListOptions::default());
    let e = &only.entries[0];
    assert_eq!(e.conflict, VDataConflict::Archives);
    assert_eq!(e.conflicts, 0, "shown, not counted in the main view");
    let w = e.winner.as_ref().unwrap();
    assert_eq!((w.kind, w.archive.as_deref(), w.name.as_str()), (VDataOriginKind::Archive, Some("Patch.bsa"), "Patch Mod"));

    // Paging, sorting, filters.
    let p = list(&core, "textures", VDataListOptions { offset: 2, limit: 2, ..Default::default() });
    assert_eq!((p.total, p.offset), (7, 2));
    assert_eq!(names(&p), ["a.txt", "only_base.txt"]);
    let by_size = list(&core, "textures", VDataListOptions { sort: Some(VDataSort::Size), ..Default::default() });
    assert_eq!(by_size.entries[2].name, "sky.dds", "largest file first after the folders");
    let desc = list(&core, "textures", VDataListOptions { desc: Some(true), ..Default::default() });
    assert_eq!(names(&desc)[..2], ["vanilla", "arch"]);
    let conflicts = list(
        &core,
        "textures",
        VDataListOptions {
            filters: VDataFilters { only_conflicts: Some(true), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&conflicts), ["a.txt", "same.txt", "sky.dds"]);
    let arch_conflicts = list(
        &core,
        "textures",
        VDataListOptions {
            filters: VDataFilters { only_conflicts: Some(true), source: Some(VDataSource::Archives), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&arch_conflicts), ["arch"], "two archives provide arch/only.dds");
    assert_eq!(arch_conflicts.folder.conflicts, 1);
    let loose = list(
        &core,
        "textures",
        VDataListOptions {
            filters: VDataFilters { source: Some(VDataSource::Loose), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&loose), ["a.txt", "only_base.txt", "ow.txt", "same.txt", "sky.dds"]);
    assert_eq!(loose.entries[4].providers, 2);
    let archives = list(
        &core,
        "",
        VDataListOptions {
            filters: VDataFilters { source: Some(VDataSource::Archives), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&archives), ["meshes", "textures"]);
    let dds_only = list(
        &core,
        "textures",
        VDataListOptions {
            filters: VDataFilters { extensions: Some(vec!["DDS".into()]), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&dds_only), ["arch", "vanilla", "sky.dds"]);
    let meshes = list(
        &core,
        "",
        VDataListOptions {
            filters: VDataFilters { kinds: Some(vec![VDataFileKind::Mesh]), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&meshes), ["meshes"]);
    let base = id_of(&core, "Base Mod");
    let by_mod = list(
        &core,
        "textures",
        VDataListOptions {
            filters: VDataFilters { mod_id: Some(base), ..Default::default() },
            ..Default::default()
        },
    );
    assert_eq!(names(&by_mod), ["arch", "a.txt", "only_base.txt", "same.txt", "sky.dds"]);
    assert!(core.list_vdata("no such folder", &VDataListOptions::default()).is_err());

    // Search: substring, wildcards, paths, under, cap.
    let s = core.search_vdata("SKY", &VDataSearchOptions { limit: 100, ..Default::default() }).unwrap();
    let paths: Vec<&str> = s.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        [r"textures\sky.dds", "Skyrim - Misc.bsa", "Skyrim.esm"],
        "tree order: folders first, then the files of the root"
    );
    let s = core.search_vdata("*.dds", &VDataSearchOptions { limit: 2, ..Default::default() }).unwrap();
    assert_eq!((s.total, s.capped, s.entries.len()), (3, true, 2));
    let s = core.search_vdata(r"textures\ARCH", &VDataSearchOptions { limit: 10, ..Default::default() }).unwrap();
    assert_eq!(s.entries.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), [r"textures\arch", r"textures\arch\only.dds"]);
    let s = core
        .search_vdata("dll", &VDataSearchOptions { under: Some(ROOT_PATH.into()), limit: 10, ..Default::default() })
        .unwrap();
    assert_eq!(s.entries[0].path, format!("{ROOT_PATH}\\skse64_1_6_1170.dll"));
    let s = core.search_vdata("dll", &VDataSearchOptions { under: Some(String::new()), limit: 10, ..Default::default() }).unwrap();
    assert_eq!(s.total, 0, "the Data root does not contain the pseudo-root");
    assert_eq!(core.search_vdata("  ", &VDataSearchOptions { limit: 10, ..Default::default() }).unwrap().total, 0);

    // Origins: winner first, then lower loose copies, then archives (latest first).
    let o = core.get_file_origins("Textures/SKY.DDS").unwrap();
    assert_eq!(o.path, r"textures\sky.dds");
    assert_eq!(o.preview, Some(PreviewKind::Texture));
    let who: Vec<(&str, VDataOriginKind, bool)> = o.origins.iter().map(|x| (x.name.as_str(), x.kind, x.wins)).collect();
    assert_eq!(
        who,
        [
            ("Patch Mod", VDataOriginKind::Mod, true),
            ("Base Mod", VDataOriginKind::Mod, false),
            ("Base Mod", VDataOriginKind::Archive, false),
        ]
    );
    assert_eq!(o.origins[2].archive.as_deref(), Some("BaseMod.bsa"));
    assert_eq!(o.origins[2].loaded_by.as_deref(), Some("BaseMod.esm"));
    assert!(o.origins[2].packed);
    assert!(o.origins[0].modified.is_some() && o.origins[2].modified.is_none());
    assert_eq!(o.origins[0].mod_id, Some(id_of(&core, "Patch Mod")));
    assert!(o.origins.iter().all(|x| x.same_as_winner.is_none()));
    assert!(o.note.as_deref().unwrap().contains("в архивах"));
    let o = core.get_file_origins(r"textures\arch\only.dds").unwrap();
    assert_eq!(o.origins.iter().map(|x| x.archive.clone().unwrap()).collect::<Vec<_>>(), ["Patch.bsa", "BaseMod.bsa"]);
    assert!(o.note.as_deref().unwrap().contains("Есть в 2 архивах"), "{:?}", o.note);
    let o = core.get_file_origins(r"textures\vanilla\v.dds").unwrap();
    assert_eq!(o.origins[0].kind, VDataOriginKind::Archive);
    assert_eq!(o.origins[0].name, "Файлы игры (Data)");
    assert_eq!(o.origins[0].loaded_by, None, "from the INI list");
    let o = core.get_file_origins(r"textures\ow.txt").unwrap();
    assert!(o.note.as_deref().unwrap().contains("Overwrite"));
    assert!(core.get_file_origins(r"textures\nope.dds").is_err());
    cleanup(&f);
}

/// GET through the protocol handler.
fn get(core: &Core, url: &str) -> crate::vdata::preview::ProtoResponse {
    let path = url.strip_prefix("http://dxpreview.localhost").expect("dxpreview URL");
    core.vdata_serve("GET", path)
}

fn png_size(body: &[u8]) -> (u32, u32) {
    let dec = png::Decoder::new(Cursor::new(body.to_vec()));
    let r = dec.read_info().unwrap();
    (r.info().width, r.info().height)
}

#[test]
fn vdata_compare_previews_and_protocol() {
    let f = vdata_instance("vdata-preview");
    let (core, _log) = opened(&f);
    status_wait(&core);

    // Compare: identical loose copies, different ones, archive copy.
    let same = core.compare_origins(r"textures\same.txt").unwrap();
    assert_eq!(same.origins[1].same_as_winner, Some(true));
    let t = list(&core, "textures", VDataListOptions::default());
    assert_eq!(t.entries.iter().find(|e| e.name == "same.txt").unwrap().identical, Some(true));
    assert_eq!(t.entries.iter().find(|e| e.name == "sky.dds").unwrap().identical, None);
    let sky = core.compare_origins(r"textures\sky.dds").unwrap();
    assert_eq!(sky.origins[0].same_as_winner, None, "the winner itself");
    assert_eq!(sky.origins[1].same_as_winner, Some(false));
    assert_eq!(sky.origins[2].same_as_winner, Some(false));
    let base_vs_arch = core.get_conflict_preview(r"textures\sky.dds", Some(&sky.origins[1].r#ref), Some(&sky.origins[2].r#ref), 64);
    assert_eq!(base_vs_arch.unwrap().identical, None, "only pairs with the winner are compared");

    // Texture preview from the right mip, served as PNG with CORS.
    let winner = &sky.origins[0];
    let p = core
        .get_texture_preview(r"textures\sky.dds", &winner.r#ref, 64, &TexturePreviewOptions::default())
        .unwrap();
    assert_eq!((p.info.width, p.info.height, p.info.mips), (128, 128, 4));
    assert_eq!(p.info.format, "BC1");
    assert_eq!(p.info.role, "diffuse");
    assert_eq!((p.width, p.height, p.mip_shown), (64, 64, 1));
    assert!(p.note.as_deref().unwrap().contains("уровень 64×64"));
    let url = p.url.clone().unwrap();
    assert!(url.starts_with("http://dxpreview.localhost/t/") && url.ends_with(".png"));
    assert!(!url.contains("sky") && !url.contains("Mod"), "no paths in URLs: {url}");
    let r = get(&core, &url);
    assert_eq!(r.status, 200);
    assert_eq!(r.mime, "image/png");
    assert!(r.headers().contains(&("Access-Control-Allow-Origin", "*")));
    assert_eq!(png_size(&r.body), (64, 64));
    let tex_dir = crate::vdata::preview::texture_dir(
        &f.base.join(r"dxmod-data\cache\previews"),
        crate::vdata::preview::TEXTURE_PREVIEW_VERSION,
    );
    let cached = std::fs::read_dir(tex_dir).unwrap().count();
    assert!(cached >= 2, "png + meta in the disk cache");
    // The second request is a cache hit with the same picture.
    let p2 = core
        .get_texture_preview(r"textures\sky.dds", &winner.r#ref, 64, &TexturePreviewOptions::default())
        .unwrap();
    assert_ne!(p2.url, p.url, "a new token");
    assert_eq!(get(&core, p2.url.as_deref().unwrap()).body, r.body);
    // Views and an archive copy (LZ4 frame).
    let g = core
        .get_texture_preview(
            r"textures\sky.dds",
            &winner.r#ref,
            64,
            &TexturePreviewOptions { view: Some("g".into()), face: None },
        )
        .unwrap();
    assert_eq!(g.view, "g");
    assert!(core
        .get_texture_preview(r"textures\sky.dds", &winner.r#ref, 64, &TexturePreviewOptions { view: Some("x".into()), face: None })
        .is_err());
    let only = core.get_file_origins(r"textures\arch\only.dds").unwrap();
    let a = core
        .get_texture_preview(r"textures\arch\only.dds", &only.origins[0].r#ref, 256, &TexturePreviewOptions::default())
        .unwrap();
    assert_eq!((a.width, a.height), (32, 32), "never enlarged alone");
    let body = get(&core, a.url.as_deref().unwrap()).body;
    let mut reader = png::Decoder::new(Cursor::new(body)).read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut buf).unwrap();
    assert_eq!(&buf[0..4], &[0, 0, 255, 255], "the blue copy of Patch.bsa wins");
    // A ref of another file is refused.
    assert!(core
        .get_texture_preview(r"textures\arch\only.dds", &winner.r#ref, 64, &TexturePreviewOptions::default())
        .is_err());

    // Conflict preview: both at the same displayed size.
    let c = core.get_conflict_preview(r"textures\sky.dds", None, None, 256).unwrap();
    assert_eq!(c.kind, "texture");
    assert_eq!((c.a.name.as_str(), c.b.name.as_str()), ("Patch Mod", "Base Mod"));
    let (ta, tb) = c.textures.clone().unwrap();
    assert_eq!((ta.width, ta.height, tb.width, tb.height), (256, 256, 256, 256));
    assert!(c.sizes_differ && !c.aspect_differs && !c.formats_differ);
    assert_eq!(c.summary, "128×128 BC1 против 64×64 BC1");
    assert_eq!(c.identical, Some(false));
    assert!(core.get_conflict_preview(r"textures\ow.txt", None, None, 256).is_err(), "one copy");

    // Mesh: buffer layout, served by token; its texture resolved and rendered lazily.
    let o = core.get_file_origins(r"meshes\box.nif").unwrap();
    assert_eq!(o.preview, Some(PreviewKind::Mesh));
    let m = core.get_mesh_preview(r"meshes\box.nif", &o.origins[0].r#ref).unwrap();
    assert_eq!(m.info.format, "sse");
    assert_eq!((m.info.parts, m.info.vertices, m.info.triangles), (1, 3, 1));
    let part = &m.parts[0];
    assert_eq!(part.positions, (0, 36));
    assert_eq!(part.normals, Some((36, 36)));
    assert_eq!(part.uvs, Some((72, 24)));
    assert_eq!(part.indices, (96, 12));
    let bin = get(&core, m.geometry_url.as_deref().unwrap());
    assert_eq!(bin.status, 200);
    assert_eq!(bin.mime, "application/octet-stream");
    assert_eq!(bin.body.len(), 108);
    let fl = |i: usize| f32::from_le_bytes(bin.body[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!([fl(3), fl(4), fl(5)], [10.0, 0.0, 0.0]);
    assert_eq!(u32::from_le_bytes(bin.body[104..108].try_into().unwrap()), 2);
    let d = part.diffuse.clone().unwrap();
    assert_eq!(d.resolved_path.as_deref(), Some(r"textures\sky.dds"));
    assert_eq!(d.origin.as_ref().unwrap().name, "Patch Mod");
    let tex = get(&core, d.url.as_deref().unwrap());
    assert_eq!(tex.status, 200);
    assert_eq!(png_size(&tex.body), (128, 128));
    assert!(part.normal_map.is_none());
    // The archived copy of the mesh reads through the archive layer.
    let am = core.get_file_origins(r"meshes\arch.nif").unwrap();
    let m2 = core.get_mesh_preview(r"meshes\arch.nif", &am.origins[0].r#ref).unwrap();
    assert_eq!(m2.info.triangles, 1);

    // Protocol edges: unknown token 410, bad path 404, OPTIONS 204, POST 405.
    assert_eq!(core.vdata_serve("GET", "/t/0123456789abcdef.png").status, 410);
    assert_eq!(core.vdata_serve("GET", "/t/../../etc.png").status, 404);
    assert_eq!(core.vdata_serve("GET", "/x/abc.png").status, 404);
    assert_eq!(core.vdata_serve("GET", "/t/abc.bin").status, 404);
    assert_eq!(core.vdata_serve("OPTIONS", "/t/abc.png").status, 204);
    let head = core.vdata_serve("HEAD", &url["http://dxpreview.localhost".len()..]);
    assert_eq!((head.status, head.body.len(), head.mime), (200, 0, "image/png"), "HEAD: headers only");
    assert_eq!(core.vdata_serve("POST", &url["http://dxpreview.localhost".len()..]).status, 405);

    // A new generation (a mod toggled) makes old tokens and refs stale.
    let tools = id_of(&core, "Tools Mod");
    core.set_mods_enabled(&[tools], false).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_vdata(Duration::from_secs(60)));
    assert_eq!(get(&core, &url).status, 410);
    assert_eq!(get(&core, m.geometry_url.as_deref().unwrap()).status, 410);
    let e = core
        .get_texture_preview(r"textures\sky.dds", &winner.r#ref, 64, &TexturePreviewOptions::default())
        .unwrap_err();
    assert!(e.0.contains("обновился"), "{e}");
    cleanup(&f);
}

#[test]
fn vdata_stale_preview_cache_is_never_served() {
    use crate::vdata::preview::{MESH_PREVIEW_VERSION, TEXTURE_PREVIEW_VERSION, mesh_dir, texture_dir};
    let f = vdata_instance("vdata-cache-version");
    // What an older DXMod left: flat files of the first layout and an older version's folders.
    let cache = f.base.join(r"dxmod-data\cache\previews");
    write(&cache.join("deadbeef.bin"), "old NaN buffer");
    write(&cache.join("deadbeef.png"), "old picture");
    write(&mesh_dir(&cache, MESH_PREVIEW_VERSION - 1).join("x.bin"), "old buffer");
    write(&texture_dir(&cache, TEXTURE_PREVIEW_VERSION - 1).join("x.png"), "old picture");
    let (core, _log) = opened(&f);
    status_wait(&core);
    let o = core.get_file_origins(r"meshes\box.nif").unwrap();
    let m = core.get_mesh_preview(r"meshes\box.nif", &o.origins[0].r#ref).unwrap();
    let names: Vec<String> = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| *n == format!("mesh-v{MESH_PREVIEW_VERSION}") || *n == format!("tex-v{TEXTURE_PREVIEW_VERSION}")),
        "only the current versions remain: {names:?}"
    );
    let bins: Vec<_> = fs::read_dir(mesh_dir(&cache, MESH_PREVIEW_VERSION)).unwrap().flatten().collect();
    assert_eq!(bins.len(), 1);
    // A same-version entry of the wrong size (a cut write) is rebuilt, not served.
    fs::write(bins[0].path(), b"cut").unwrap();
    let m2 = core.get_mesh_preview(r"meshes\box.nif", &o.origins[0].r#ref).unwrap();
    let served = get(&core, m2.geometry_url.as_deref().unwrap());
    assert_eq!(served.body.len(), 108);
    assert_eq!(m.parts[0].positions, m2.parts[0].positions);
    cleanup(&f);
}

#[test]
fn vdata_reveal_changed_files_and_profiles() {
    let f = vdata_instance("vdata-reveal");
    let (core, log) = opened(&f);
    status_wait(&core);
    let seen: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    core.set_vdata_revealer(Arc::new(move |p: &Path| {
        lock(&s2).push(p.to_path_buf());
        Ok(())
    }));
    let o = core.get_file_origins(r"textures\sky.dds").unwrap();
    core.reveal_vdata_file(r"textures\sky.dds", &o.origins[1].r#ref).unwrap();
    core.reveal_vdata_file(r"textures\sky.dds", &o.origins[2].r#ref).unwrap();
    let got = lock(&seen).clone();
    assert!(got[0].ends_with(r"Base Mod\textures\sky.dds"), "{got:?}");
    assert!(got[1].ends_with(r"Base Mod\BaseMod.bsa"), "an archive copy selects the .bsa: {got:?}");

    // A file changed since the index: honest error, and the list is rebuilt.
    let before = core.get_vdata_status().unwrap().generation;
    write(
        &f.mods.join(r"Patch Mod\textures\sky.dds"),
        write_test_dds(Format::Bc1, 256, 256, 1, false, None, bc1(BLUE)),
    );
    let e = core
        .get_texture_preview(r"textures\sky.dds", &o.origins[0].r#ref, 64, &TexturePreviewOptions::default())
        .unwrap_err();
    assert!(e.0.contains("Файл изменился"), "{e}");
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_vdata(Duration::from_secs(60)));
    let st = status_wait(&core);
    assert!(st.generation > before);
    let o = core.get_file_origins(r"textures\sky.dds").unwrap();
    let p = core
        .get_texture_preview(r"textures\sky.dds", &o.origins[0].r#ref, 64, &TexturePreviewOptions::default())
        .unwrap();
    assert_eq!(p.info.width, 256);

    // The build is never written to.
    let mods_before = tree(&f.mods);
    let data_before = tree(&f.data);
    core.compare_origins(r"textures\sky.dds").unwrap();
    core.get_mesh_preview(r"meshes\box.nif", &core.get_file_origins(r"meshes\box.nif").unwrap().origins[0].r#ref)
        .unwrap();
    assert_eq!(tree(&f.mods), mods_before);
    assert_eq!(tree(&f.data), data_before);

    // Switching the profile: status «building», then the new profile's tree; tokens die.
    let old_url = p.url.unwrap();
    lock(&log).clear();
    core.set_active_profile("Second").unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_vdata(Duration::from_secs(60)));
    let events: Vec<Value> = lock(&log).iter().filter(|(n, _)| n == EV_VDATA).map(|(_, v)| v.clone()).collect();
    assert_eq!(events.first().unwrap()["state"], "building");
    assert_eq!(events.last().unwrap()["profile"], "Second");
    let st = status_wait(&core);
    assert_eq!(st.profile, "Second");
    assert_eq!(get(&core, &old_url).status, 410);
    let t = list(&core, "textures", VDataListOptions::default());
    assert!(t.entries.iter().all(|e| e.name != "sky.dds"), "no mods enabled in «Second»");
    cleanup(&f);
}

// ---------------------------------------------------------------------------------------------
// The owner's build, read-only (no Core: nothing is written to the instance).

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

struct RealBuild {
    full: crate::vdata::tree::VTree,
    loose_ms: f64,
    index_ms: f64,
    read_cold_ms: f64,
    read_warm_ms: f64,
    merge_ms: f64,
}

fn real_build() -> RealBuild {
    use crate::vdata::{archives, tree::VTree};
    let inst = doryx_core::Instance::open(REAL).unwrap();
    let profile = inst.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let t0 = Instant::now();
    let index = Arc::new(doryx_core::ConflictIndex::for_profile(&inst, &profile));
    let index_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let plugins = doryx_core::PluginList::load(&inst, &profile, Some(&index));
    let t1 = Instant::now();
    let loose = VTree::build_loose(index.clone(), 1, &profile.name, vec![None; index.origins().len()]);
    let loose_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let mut active: Vec<_> = plugins.plugins.iter().filter(|p| p.active).collect();
    active.sort_by_key(|p| p.priority);
    let active: Vec<String> = active.iter().map(|p| p.name.clone()).collect();
    let ini_dir = (profile.settings.local_settings == Some(true)).then(|| profile.dir.clone());
    let cache: archives::DirCache = Default::default();
    let t2 = Instant::now();
    let names = archives::ini_archive_names(ini_dir.as_deref());
    let mut plan = archives::plan(&index, &names, &active);
    archives::read_dirs(&mut plan.loaded, &cache);
    let read_cold_ms = t2.elapsed().as_secs_f64() * 1000.0;
    let t3 = Instant::now();
    let mut plan2 = archives::plan(&index, &names, &active);
    archives::read_dirs(&mut plan2.loaded, &cache);
    let read_warm_ms = t3.elapsed().as_secs_f64() * 1000.0;
    let t4 = Instant::now();
    let full = loose.with_archives(plan2.loaded, plan2.not_loaded, plan2.missing_in_ini);
    let merge_ms = t4.elapsed().as_secs_f64() * 1000.0;
    RealBuild { full, loose_ms, index_ms, read_cold_ms, read_warm_ms, merge_ms }
}

/// `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_vdata`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_vdata_numbers() {
    use crate::vdata::tree::{Filter, VTree};
    let watched: Vec<PathBuf> = ["modlist.txt", "plugins.txt", "loadorder.txt", "Skyrim.ini", "SkyrimCustom.ini"]
        .iter()
        .map(|n| Path::new(REAL).join(r"profiles\V5.4 NO-LORE").join(n))
        .collect();
    let stamp = |p: &Path| fs::metadata(p).map(|m| (m.len(), m.last_write_time())).ok();
    let before: Vec<_> = watched.iter().map(|p| stamp(p)).collect();
    let b = real_build();
    let t: &VTree = &b.full;
    let flt = |source| Filter::from(&VDataFilters { source: Some(source), ..Default::default() });
    let g = t.grand_totals();
    println!(
        "index {:.0} ms; loose tree {:.1} ms; archives read cold {:.0} ms / warm {:.0} ms; merge {:.0} ms; tree memory {:.1} MiB",
        b.index_ms,
        b.loose_ms,
        b.read_cold_ms,
        b.read_warm_ms,
        b.merge_ms,
        t.memory_bytes() as f64 / 1048576.0
    );
    println!(
        "loose paths {}, all paths {}, only in archives {}, folders {}, conflicts (≥ 2 loose) {} / main view {} / archives view {}",
        t.loose_files(),
        t.files(),
        t.files() - t.loose_files(),
        t.dirs(),
        g.m[1].conflicts,
        g.m[0].conflicts,
        g.m[2].conflicts
    );
    let root_bsa = t.index.root_files().iter().filter(|r| r.name.to_ascii_lowercase().ends_with(".bsa")).count();
    let entries: usize = t.archives.iter().filter_map(|a| a.dir.as_ref()).map(|d| d.entries.len()).sum();
    println!(
        "archives at the root {root_bsa}, loaded {} (read {}), not loaded {:?}, missing in INI {:?}, entries {entries}",
        t.archives.len(),
        t.archives.iter().filter(|a| a.dir.is_some()).count(),
        t.not_loaded,
        t.missing_in_ini
    );
    let errors: Vec<_> = t.archives.iter().filter_map(|a| a.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(t.loose_files(), 855_344);
    assert_eq!(g.m[1].conflicts, 41_669);
    assert_eq!(g.m[0].conflicts, 41_669, "the main view counts loose conflicts");
    assert_eq!(g.m[2].conflicts, 90_023, "paths in more than one loaded archive (design note §1.4)");
    assert_eq!(t.files(), 1_259_781);
    assert_eq!(t.files() - t.loose_files(), 404_437);
    assert_eq!(root_bsa, 491);
    assert_eq!(t.archives.len(), 487);
    assert_eq!(t.not_loaded.len(), 4);
    assert_eq!(entries, 576_121);
    let grass = t.find_dir("grass").unwrap();
    let all = flt(VDataSource::All);
    let l0 = Instant::now();
    let kids = t.list(grass, VDataSort::Name, false, &all);
    let list_ms = l0.elapsed().as_secs_f64() * 1000.0;
    let l1 = Instant::now();
    let by_size = t.list(grass, VDataSort::Size, true, &all);
    let size_ms = l1.elapsed().as_secs_f64() * 1000.0;
    println!("grass: {} children (name list {list_ms:.1} ms, size sort {size_ms:.1} ms)", kids.len());
    assert_eq!(t.subdirs(grass).len() + t.dir_files(grass).len(), 78_378);
    assert_eq!(by_size.len(), kids.len());
    for q in ["skyrim.dds", "*.esp", r"textures\sky\", "новая"] {
        let s0 = Instant::now();
        let (d, f) = t.search(q, None, &all);
        println!("search {q:?}: {} hits in {:.0} ms", d.len() + f.len(), s0.elapsed().as_secs_f64() * 1000.0);
    }
    let after: Vec<_> = watched.iter().map(|p| stamp(p)).collect();
    assert_eq!(before, after, "the build was not touched");
}

/// `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_previews`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_previews() {
    use crate::vdata::preview::{self, Source, TextureJob};
    use doryx_insight::dds::View;
    let inst = doryx_core::Instance::open(REAL).unwrap();
    let profile = inst.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let index = doryx_core::ConflictIndex::for_profile(&inst, &profile);
    let loose = |rel: &str| -> Source {
        let id = index.find_file(rel).unwrap_or_else(|| panic!("{rel} not in the index"));
        let o = *index.file_providers(id).last().unwrap();
        let m = *index.file_metas(id).last().unwrap();
        Source::Loose {
            path: index.origins()[o as usize].path.join(index.file_rel_path(id)),
            size: m.size,
            mtime_ms: m.mtime_ms,
        }
    };
    let cache = scratch("real-vdata-previews");
    // The 341 MiB 16K map: only the 1024-px mip is read.
    let job = TextureJob {
        source: loose(r"textures\terrain\tamriel\skyrim.dds"),
        size: 1024,
        view: View::Rgb,
        face: None,
        exact: false,
    };
    let (h, len) = preview::texture_header(&job.source).unwrap();
    let t0 = Instant::now();
    let (png, r, _) = preview::render_texture(&cache, &job).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "skyrim.dds {}×{} {} {} MiB, {} mips → mip {} {}×{} in {ms:.0} ms (png {} KiB)",
        h.width,
        h.height,
        h.format_name,
        len >> 20,
        h.mips,
        r.mip,
        r.width,
        r.height,
        fs::metadata(&png).unwrap().len() >> 10
    );
    assert_eq!((h.width, h.height), (16384, 16384));
    assert_eq!(r.mip, 4, "16384 >> 4 = 1024");
    assert_eq!((r.width, r.height), (1024, 1024));
    let t1 = Instant::now();
    let _ = preview::render_texture(&cache, &job).unwrap();
    println!("skyrim.dds from the disk cache: {:.1} ms", t1.elapsed().as_secs_f64() * 1000.0);
    for rel in [
        r"textures\Actors\Character\OhmesRahtFemale\FemaleBody.dds",
        r"textures\Sky\skyrimgalaxy.dds",
    ] {
        if index.find_file(rel).is_none() {
            continue;
        }
        let job = TextureJob { source: loose(rel), size: 1024, view: View::Relief, face: None, exact: false };
        let t = Instant::now();
        let (_, r, _) = preview::render_texture(&cache, &job).unwrap();
        println!("{rel}: mip {} {}×{} coarse {} in {:.0} ms", r.mip, r.width, r.height, r.coarse, t.elapsed().as_secs_f64() * 1000.0);
    }
    // A big mesh: parse + buffer.
    let rel = r"Meshes\actors\frostbitespider\character assets\frostbitespider.nif";
    let src = loose(rel);
    let t2 = Instant::now();
    let bytes = src.read_all(preview::MAX_NIF_BYTES).unwrap();
    let mesh = doryx_insight::nif::parse(&bytes).unwrap();
    let (buf, _) = doryx_insight::nif::geometry_buffer(&mesh);
    println!(
        "{rel}: {} MiB, {} parts, {} vertices, {} triangles, buffer {} KiB, skipped {:?}, in {:.0} ms",
        bytes.len() >> 20,
        mesh.parts.len(),
        mesh.vertices(),
        mesh.triangles(),
        buf.len() >> 10,
        mesh.skipped,
        t2.elapsed().as_secs_f64() * 1000.0
    );
    assert!(!mesh.parts.is_empty());
    let _ = fs::remove_dir_all(&cache);
}

/// `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_nif_sample`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_nif_sample() {
    let inst = doryx_core::Instance::open(REAL).unwrap();
    let profile = inst.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let index = doryx_core::ConflictIndex::for_profile(&inst, &profile);
    let nifs: Vec<u32> = (0..index.file_count() as u32)
        .filter(|&f| index.file_name(f).to_ascii_lowercase().ends_with(".nif"))
        .collect();
    // A fixed pseudo-random sample of ~2 000 (xorshift, seed 99).
    let mut x: u64 = 99;
    let mut pick = std::collections::BTreeSet::new();
    while pick.len() < 2000.min(nifs.len()) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        pick.insert(nifs[(x % nifs.len() as u64) as usize]);
    }
    let (mut ok, mut no_geometry, mut particles, mut errors) = (0, 0, 0, Vec::new());
    let (mut non_finite, mut out_of_bounds) = (0usize, 0usize);
    let mut damaged_files: Vec<String> = Vec::new();
    let (mut parts, mut tris, mut skipped_parts) = (0usize, 0usize, std::collections::BTreeMap::new());
    let mut formats = std::collections::BTreeMap::new();
    let t0 = Instant::now();
    let mut bytes_total = 0u64;
    for &f in &pick {
        let o = *index.file_providers(f).last().unwrap();
        let path = index.origins()[o as usize].path.join(index.file_rel_path(f));
        let Ok(bytes) = fs::read(&path) else {
            errors.push((index.file_rel_path(f), "unreadable".to_string()));
            continue;
        };
        bytes_total += bytes.len() as u64;
        match doryx_insight::nif::parse(&bytes) {
            Ok(m) => {
                let (bad, far) = vertex_health(&m);
                non_finite += bad;
                out_of_bounds += far;
                *formats.entry(format!("{:?}", m.format)).or_insert(0) += 1;
                if m.parts.is_empty() {
                    if m.particles_only { particles += 1 } else { no_geometry += 1 }
                } else {
                    ok += 1;
                }
                parts += m.parts.len();
                tris += m.triangles();
                for s in &m.skipped {
                    *skipped_parts.entry(format!("{} — {}", s.type_name, s.reason)).or_insert(0) += s.count;
                    if s.reason.starts_with("повреждённые вершины") || s.reason.contains("описание вершин") {
                        damaged_files.push(format!("{} ({} × {})", path.display(), s.count, s.type_name));
                    }
                }
            }
            Err(e) => errors.push((index.file_rel_path(f), e)),
        }
    }
    println!(
        "{} NIFs ({} MiB) in {:.1} s: {ok} with geometry, {no_geometry} without, {particles} particles only, {} failed; {parts} parts, {tris} triangles; formats {formats:?}",
        pick.len(),
        bytes_total >> 20,
        t0.elapsed().as_secs_f64(),
        errors.len()
    );
    for (k, v) in &skipped_parts {
        println!("  skipped {v} × {k}");
    }
    for (p, e) in errors.iter().take(20) {
        println!("  FAILED {p}: {e}");
    }
    println!("non-finite values {non_finite}, |coord| ≥ 1e6: {out_of_bounds}");
    for d in &damaged_files {
        println!("  DAMAGED {d}");
    }
    assert!(errors.len() <= pick.len() / 100, "more than 1 % failed");
    assert_eq!(non_finite, 0, "NaN/Inf reached the geometry");
    assert_eq!(out_of_bounds, 0, "coordinates far outside any Skyrim cell");
    let damaged: u32 = skipped_parts
        .iter()
        .filter(|(k, _)| k.ends_with("— повреждённые вершины") || k.contains("описание вершин"))
        .map(|(_, v)| *v)
        .sum();
    assert_eq!(damaged, 0, "parts dropped as damaged: {skipped_parts:?}");
}

/// Non-finite values and coordinates with |c| ≥ 1e6 in every emitted part.
fn vertex_health(m: &doryx_insight::nif::Mesh) -> (usize, usize) {
    let mut bad = 0;
    let mut far = 0;
    for p in &m.parts {
        for c in p.positions.iter().flatten() {
            if !c.is_finite() {
                bad += 1;
            } else if c.abs() >= 1e6 {
                far += 1;
            }
        }
        bad += p.normals.iter().flatten().flatten().filter(|c| !c.is_finite()).count();
        bad += p.uvs.iter().flatten().flatten().filter(|c| !c.is_finite()).count();
    }
    (bad, far)
}

/// The owner's meshes that showed NaN in the live window on 17.11, every copy (loose and in
/// archives): `tools\dev.cmd cargo test -p doryx-app --lib -- --ignored --nocapture real_build_owner_meshes`
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_owner_meshes() {
    use crate::vdata::{copies_of, preview, source_of};
    let b = real_build();
    let t = &b.full;
    let mut checked = 0;
    for name in ["frostbitespider.nif", "femalebody_0.nif", "malehead.nif", "longsword.nif"] {
        let files: Vec<u32> = (0..t.files() as u32)
            .filter(|&f| t.file_name(f).eq_ignore_ascii_case(name))
            .collect();
        assert!(!files.is_empty(), "{name} not in the build");
        for f in files {
            let path = t.file_external(f);
            for c in copies_of(t, f) {
                let src = source_of(t, f, c).unwrap();
                let who = match &src {
                    preview::Source::Loose { path, .. } => path.display().to_string(),
                    preview::Source::Archive { archive, .. } => format!("{} (archive)", archive.display()),
                };
                let bytes = src.read_all(preview::MAX_NIF_BYTES).unwrap();
                let m = doryx_insight::nif::parse(&bytes).unwrap();
                let (bad, far) = vertex_health(&m);
                let damaged: Vec<_> = m
                    .skipped
                    .iter()
                    .filter(|s| s.reason == "повреждённые вершины" || s.reason.contains("описание вершин"))
                    .collect();
                let verts: Vec<usize> = m.parts.iter().map(|p| p.positions.len()).collect();
                println!(
                    "{path} ← {who}: {:?} bs {}, parts {verts:?}, bad {bad}, far {far}, bounds {:?}",
                    m.format,
                    m.bs_version,
                    m.bounds()
                );
                assert_eq!((bad, far), (0, 0), "{path} ← {who}");
                assert!(damaged.is_empty(), "{path} ← {who}: {damaged:?}");
                checked += 1;
            }
        }
    }
    println!("{checked} copies checked");
}
