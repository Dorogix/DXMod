//! Synthetic NIF fixtures read back.

use super::fixture::*;
use super::*;

#[test]
fn sse_shape_transform_materials_and_skips() {
    let mut w = NifWriter::new(100);
    let root = w.block("BSFadeNode", Vec::new());
    let child = w.block("NiNode", Vec::new());
    let tri_pts = [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]];
    let shape = w.block("BSTriShape", Vec::new());
    let shader = w.block("BSLightingShaderProperty", Vec::new());
    let ts = w.block("BSShaderTextureSet", texset(&[r"textures\armor\iron.dds", r"textures\armor\iron_n.dds", "", ""]));
    let alpha = w.block("NiAlphaProperty", Vec::new());
    w.block("bhkCollisionObject", vec![0u8; 12]);
    w.block("BSFooBarUnknown", vec![1, 2, 3]);
    w.block("NiTriStrips", vec![0u8; 8]);
    w.block("NiParticleSystem", vec![0u8; 8]);
    let d = w.node("BSFadeNode", "Root", [0.0, 0.0, 10.0], ID, 2.0, &[child]);
    w.set(root, d);
    let d = w.node("NiNode", "Child", [5.0, 0.0, 0.0], RZ90, 1.0, &[shape]);
    w.set(child, d);
    let verts = verts_sse(&tri_pts);
    let d = bstrishape(&mut w, "Body", [0.0; 3], -1, shader, alpha, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    w.set(shape, d);
    let d = lighting(&mut w, 0x10 | 0x1, ts);
    w.set(shader, d);
    let d = alpha_prop(&mut w, 0x200 | 0x1, 128);
    w.set(alpha, d);
    let bytes = w.finish();

    let m = parse(&bytes).unwrap();
    assert_eq!(m.format, MeshFormat::Sse);
    assert_eq!(m.bs_version, 100);
    assert_eq!(m.blocks, 10);
    assert_eq!(m.parts.len(), 1);
    let p = &m.parts[0];
    assert_eq!(p.name, "Body");
    assert_eq!(p.block, "BSTriShape");
    // world = root(T 0,0,10; S 2) ∘ child(T 5,0,0; Rz90) ∘ shape(identity):
    // (1,0,0) → Rz90 (0,1,0) → +(5,0,0) = (5,1,0) → ×2 = (10,2,0) → +(0,0,10) = (10,2,10).
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
    assert!(close(p.positions[0], [10.0, 2.0, 10.0]), "{:?}", p.positions[0]);
    // (0,2,0) → (−2,0,0) → (3,0,0) → (6,0,0) → (6,0,10).
    assert!(close(p.positions[1], [6.0, 0.0, 10.0]), "{:?}", p.positions[1]);
    assert!(close(p.positions[2], [10.0, 0.0, 16.0]), "{:?}", p.positions[2]);
    assert_eq!(p.indices, [0, 1, 2]);
    let n = p.normals.as_ref().unwrap();
    assert!(close(n[0], [0.0, 0.0, 1.0]), "{:?}", n[0]);
    assert_eq!(p.uvs.as_ref().unwrap()[1], [0.5, 1.0]);
    assert_eq!(p.textures.len(), 2);
    assert_eq!(p.textures[1], TextureSlot { slot: 1, path: r"textures\armor\iron_n.dds".into() });
    assert_eq!(p.alpha, Alpha::Test);
    assert_eq!(p.alpha_threshold, Some(128));
    assert!(p.double_sided);
    assert!(!p.skinned && !p.effect_shader);
    assert!(m.has_collision);
    assert!(!m.particles_only);
    let types: Vec<&str> = m.skipped.iter().map(|s| s.type_name.as_str()).collect();
    assert_eq!(types, ["BSFooBarUnknown", "NiParticleSystem", "NiTriStrips"], "{:?}", m.skipped);
    let (lo, hi) = m.bounds().unwrap();
    assert!(close(lo, [6.0, 0.0, 10.0]) && close(hi, [10.0, 2.0, 16.0]));

    let (buf, ranges) = geometry_buffer(&m);
    let r = ranges[0];
    assert_eq!(r.positions, (0, 36));
    assert_eq!(r.normals, Some((36, 36)));
    assert_eq!(r.uvs, Some((72, 24)));
    assert_eq!(r.indices, (96, 12));
    assert_eq!(buf.len(), 108);
    let x0 = f32::from_le_bytes(buf[0..4].try_into().unwrap());
    assert!((x0 - 10.0).abs() < 0.01);
    assert_eq!(u32::from_le_bytes(buf[104..108].try_into().unwrap()), 2);
}

#[test]
fn skinned_sse_shape_uses_the_partition_buffer() {
    let mut w = NifWriter::new(100);
    let root = w.block("NiNode", Vec::new());
    let shape = w.block("BSTriShape", Vec::new());
    let skin = w.block("BSDismemberSkinInstance", Vec::new());
    let part = w.block("NiSkinPartition", Vec::new());
    let d = w.node("NiNode", "Root", [0.0; 3], ID, 1.0, &[shape]);
    w.set(root, d);
    let d = bstrishape(&mut w, "Skin", [0.0; 3], skin, -1, -1, desc_full(), 4, &[], &[]);
    w.set(shape, d);
    let mut si = Vec::new();
    le32(&mut si, u32::MAX); // skin data
    le32(&mut si, part as u32);
    le32(&mut si, u32::MAX);
    le32(&mut si, 0);
    w.set(skin, si);
    let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let vb = verts_full(&pts);
    let mut p = Vec::new();
    le32(&mut p, 2); // partitions
    le32(&mut p, vb.len() as u32);
    le32(&mut p, 16);
    p.extend_from_slice(&desc_full().to_le_bytes());
    p.extend_from_slice(&vb);
    // Two partitions; local triangles differ from the global "copy" to prove the copy is used.
    for t in [[0u16, 1, 2], [1u16, 3, 2]] {
        p.extend_from_slice(&3u16.to_le_bytes()); // vertices
        p.extend_from_slice(&1u16.to_le_bytes()); // triangles
        p.extend_from_slice(&1u16.to_le_bytes()); // bones
        p.extend_from_slice(&0u16.to_le_bytes()); // strips
        p.extend_from_slice(&1u16.to_le_bytes()); // weights per vertex
        p.extend_from_slice(&0u16.to_le_bytes()); // bone 0
        p.push(1); // vertex map
        p.extend(tris(&[[0, 1, 2]]));
        p.push(1); // weights
        for _ in 0..3 {
            f(&mut p, 1.0);
        }
        p.push(1); // faces
        p.extend(tris(&[[0, 1, 2]]));
        p.push(1); // bone indices
        p.extend_from_slice(&[0, 0, 0]);
        p.push(0); // LOD
        p.push(1); // global VB
        p.extend_from_slice(&desc_full().to_le_bytes());
        p.extend(tris(&[t]));
    }
    w.set(part, p);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.parts.len(), 1, "{:?}", m.skipped);
    let s = &m.parts[0];
    assert!(s.skinned);
    assert_eq!(s.positions.len(), 4);
    assert_eq!(s.indices, [0, 1, 2, 1, 3, 2]);
    assert!(s.normals.is_none() && s.uvs.is_none());
    assert!(m.skipped.is_empty());
}

#[test]
fn le_trishape_and_dynamic_heads() {
    // LE: NiTriShape + NiTriShapeData.
    let mut w = NifWriter::new(83);
    let root = w.block("BSFadeNode", Vec::new());
    let shape = w.block("NiTriShape", Vec::new());
    let data = w.block("NiTriShapeData", Vec::new());
    let eff = w.block("BSEffectShaderProperty", Vec::new());
    let d = w.node("BSFadeNode", "Root", [1.0, 1.0, 1.0], ID, 1.0, &[shape]);
    w.set(root, d);
    let mut s = w.objnet("Glow", false);
    s.extend(w.av([0.0; 3], ID, 1.0));
    le32(&mut s, data as u32);
    le32(&mut s, u32::MAX); // skin
    le32(&mut s, 0); // materials
    le32(&mut s, u32::MAX); // active material
    s.push(0); // dirty
    le32(&mut s, eff as u32);
    le32(&mut s, u32::MAX);
    w.set(shape, s);
    let mut v = Vec::new();
    le32(&mut v, 0); // group
    v.extend_from_slice(&3u16.to_le_bytes());
    v.push(0);
    v.push(0);
    v.push(1); // has vertices
    for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for c in p {
            f(&mut v, c);
        }
    }
    v.extend_from_slice(&(1u16 | 0x1000).to_le_bytes()); // UV set + tangents
    le32(&mut v, 0xDEAD); // material CRC
    v.push(1); // normals
    for _ in 0..3 {
        for c in [0.0f32, 0.0, 1.0] {
            f(&mut v, c);
        }
    }
    v.extend(vec![0u8; 3 * 24]); // tangents + bitangents
    v.extend(vec![0u8; 16]); // center, radius
    v.push(0); // colours
    for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
        f(&mut v, uv[0]);
        f(&mut v, uv[1]);
    }
    v.extend_from_slice(&0u16.to_le_bytes()); // consistency
    le32(&mut v, u32::MAX); // additional data
    v.extend_from_slice(&1u16.to_le_bytes()); // triangles
    le32(&mut v, 3);
    v.push(1);
    v.extend(tris(&[[0, 2, 1]]));
    v.extend_from_slice(&0u16.to_le_bytes()); // match groups
    w.set(data, v);
    let mut e = w.objnet("", false);
    le32(&mut e, 0);
    le32(&mut e, 0x10); // double-sided
    for x in [0.0, 0.0, 1.0, 1.0] {
        f(&mut e, x);
    }
    sized(&mut e, r"textures\effects\glow.dds");
    e.extend_from_slice(&[0u8; 20]);
    w.set(eff, e);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.format, MeshFormat::Le);
    let p = &m.parts[0];
    assert_eq!(p.block, "NiTriShape");
    assert_eq!(p.positions[1], [2.0, 1.0, 1.0]);
    assert_eq!(p.indices, [0, 2, 1]);
    assert_eq!(p.uvs.as_ref().unwrap()[2], [0.0, 1.0]);
    assert!(p.effect_shader && p.double_sided);
    assert_eq!(p.textures, [TextureSlot { slot: 0, path: r"textures\effects\glow.dds".into() }]);

    // SSE FaceGen head: BSDynamicTriShape with its positions in the dynamic array.
    let mut w = NifWriter::new(100);
    let shape = w.block("BSDynamicTriShape", Vec::new());
    let verts = verts_sse(&[[9.0, 9.0, 9.0]; 3]);
    let mut d = bstrishape(&mut w, "Head", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    le32(&mut d, 3 * 16);
    for p in [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]] {
        for c in p {
            f(&mut d, c);
        }
        f(&mut d, 0.0);
    }
    w.set(shape, d);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.parts[0].positions[2], [7.0, 8.0, 9.0]);
    assert!(m.parts[0].uvs.is_some());
}

#[test]
fn broken_and_odd_files() {
    assert!(parse(b"not a nif at all").is_err());
    // A shape whose data is cut: skipped with a reason, not an error of the file.
    let mut w = NifWriter::new(100);
    let shape = w.block("BSTriShape", Vec::new());
    let verts = verts_sse(&[[0.0; 3]; 3]);
    let mut d = bstrishape(&mut w, "Cut", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    d.truncate(d.len() - 10);
    w.set(shape, d);
    let ok = w.block("BSTriShape", Vec::new());
    let d = bstrishape(&mut w, "Ok", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    w.set(ok, d);
    let bad_idx = w.block("BSTriShape", Vec::new());
    let d = bstrishape(&mut w, "BadIdx", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 7]]);
    w.set(bad_idx, d);
    let bytes = w.finish();
    let m = parse(&bytes).unwrap();
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.parts[0].name, "Ok");
    assert_eq!(m.skipped.len(), 2, "{:?}", m.skipped);
    assert!(m.skipped.iter().any(|s| s.reason.starts_with("ошибка чтения")));
    assert!(m.skipped.iter().any(|s| s.reason.contains("вершину 7")));
    // A truncated file: the block table points past the end.
    assert!(parse(&bytes[..bytes.len() - 40]).is_err());
    // Particles only.
    let mut w = NifWriter::new(100);
    w.block("NiParticleSystem", vec![0; 4]);
    w.block("NiPSysData", vec![0; 4]);
    let m = parse(&w.finish()).unwrap();
    assert!(m.particles_only);
    // Another game's mesh still parses, as "other".
    let mut w = NifWriter::new(130);
    w.block("NiNode", vec![0; 4]);
    assert_eq!(parse(&w.finish()).unwrap().format, MeshFormat::Other);
}

#[test]
fn texture_paths() {
    assert_eq!(normalize_texture_path(r"textures\armor\iron.dds").unwrap(), r"textures\armor\iron.dds");
    assert_eq!(normalize_texture_path("Armor/Iron.dds").unwrap(), r"textures\Armor\Iron.dds");
    assert_eq!(normalize_texture_path(r"data\textures\x.dds").unwrap(), r"textures\x.dds");
    assert_eq!(normalize_texture_path(r"\textures\x.dds").unwrap(), r"textures\x.dds");
    assert_eq!(
        normalize_texture_path(r"C:\Games\Skyrim\Data\Textures\a\b.dds").unwrap(),
        r"Textures\a\b.dds"
    );
    assert_eq!(
        normalize_texture_path(r"textures\mymod\textures\x.dds").unwrap(),
        r"textures\mymod\textures\x.dds",
        "a nested textures folder is kept"
    );
    assert_eq!(normalize_texture_path("   "), None);
}

/// Coordinates that half floats cannot hold: an SSE reader that took them as halves would
/// produce garbage, NaN or Inf (the bug found live on 17.11).
const PRECISE: [[f32; 3]; 4] = [
    [123.456, -7890.5, 0.001],
    [-0.333_333, 65_504.5, 1e-7],
    [100_000.25, 3.333_333_5, -2.555_555_6],
    [0.0, -0.0, 4096.125],
];

fn all_finite(m: &Mesh) -> bool {
    m.parts.iter().all(|p| {
        p.positions.iter().flatten().all(|c| c.is_finite())
            && p.normals.iter().flatten().flatten().all(|c| c.is_finite())
            && p.uvs.iter().flatten().flatten().all(|c| c.is_finite())
    })
}

#[test]
fn sse_positions_are_f32_without_the_fullprec_flag() {
    // Non-skinned: the shape's own vertex data, descriptor without VA_FULLPREC.
    let mut w = NifWriter::new(100);
    let shape = w.block("BSTriShape", Vec::new());
    let verts = verts_sse(&PRECISE);
    let d = bstrishape(&mut w, "Exact", [0.0; 3], -1, -1, -1, desc_sse(), 4, &verts, &[[0, 1, 2], [1, 3, 2]]);
    w.set(shape, d);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.parts.len(), 1, "{:?}", m.skipped);
    assert_eq!(m.parts[0].positions, PRECISE, "exact f32 positions");
    assert_eq!(m.parts[0].uvs.as_ref().unwrap()[3], [1.5, 1.0]);
    assert!(m.parts[0].normals.as_ref().unwrap()[0][2] > 0.999);
    assert!(all_finite(&m));

    // Skinned: the data lives in NiSkinPartition with its own (SSE, no VA_FULLPREC) descriptor.
    let mut w = NifWriter::new(100);
    let shape = w.block("BSTriShape", Vec::new());
    let skin = w.block("NiSkinInstance", Vec::new());
    let part = w.block("NiSkinPartition", Vec::new());
    let d = bstrishape(&mut w, "Skinned", [1.0, 2.0, 3.0], skin, -1, -1, desc_sse(), 4, &[], &[]);
    w.set(shape, d);
    let mut si = Vec::new();
    le32(&mut si, u32::MAX);
    le32(&mut si, part as u32);
    le32(&mut si, u32::MAX);
    le32(&mut si, 0);
    w.set(skin, si);
    let vb = verts_sse(&PRECISE);
    let mut p = Vec::new();
    le32(&mut p, 1);
    le32(&mut p, vb.len() as u32);
    le32(&mut p, 24);
    p.extend_from_slice(&desc_sse().to_le_bytes());
    p.extend_from_slice(&vb);
    p.extend_from_slice(&4u16.to_le_bytes()); // vertices
    p.extend_from_slice(&2u16.to_le_bytes()); // triangles
    p.extend_from_slice(&0u16.to_le_bytes()); // bones
    p.extend_from_slice(&0u16.to_le_bytes()); // strips
    p.extend_from_slice(&0u16.to_le_bytes()); // weights per vertex
    p.push(0); // no vertex map
    p.push(0); // no weights
    p.push(0); // no faces
    p.push(0); // no bone indices
    p.push(0); // LOD
    p.push(1); // global VB
    p.extend_from_slice(&desc_sse().to_le_bytes());
    p.extend(tris(&[[0, 1, 2], [1, 3, 2]]));
    w.set(part, p);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.parts.len(), 1, "{:?}", m.skipped);
    let s = &m.parts[0];
    assert!(s.skinned);
    let expect: Vec<[f32; 3]> = PRECISE.iter().map(|p| [p[0] + 1.0, p[1] + 2.0, p[2] + 3.0]).collect();
    assert_eq!(s.positions, expect, "shape transform applied to exact f32 positions");
    assert_eq!(s.indices, [0, 1, 2, 1, 3, 2]);
    assert!(s.uvs.is_some() && s.normals.is_some());
    assert!(all_finite(&m));
}

#[test]
fn fallout4_vertices_use_half_floats() {
    // Stream 130 (Fallout 4): half precision unless VA_FULLPREC; values exact in half.
    let pts = [[1.5f32, -2.0, 1024.0], [0.25, 8.0, -0.5], [3.0, 0.0, 2.0]];
    let mut w = NifWriter::new(130);
    let shape = w.block("BSTriShape", Vec::new());
    let verts = verts_half(&pts);
    let d = bstrishape(&mut w, "Half", [0.0; 3], -1, -1, -1, desc_half(), 3, &verts, &[[0, 1, 2]]);
    w.set(shape, d);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.format, MeshFormat::Other);
    assert_eq!(m.parts.len(), 1, "{:?}", m.skipped);
    assert_eq!(m.parts[0].positions, pts);
    // The full-precision layout on stream 130 needs VA_FULLPREC.
    let mut w = NifWriter::new(130);
    let shape = w.block("BSTriShape", Vec::new());
    let verts = verts_full(&PRECISE[..3]);
    let d = bstrishape(&mut w, "Full", [0.0; 3], -1, -1, -1, desc_full(), 3, &verts, &[[0, 1, 2]]);
    w.set(shape, d);
    assert_eq!(parse(&w.finish()).unwrap().parts[0].positions, PRECISE[..3]);
}

#[test]
fn bad_descriptors_and_non_finite_vertices_are_skipped() {
    // An SSE shape whose descriptor leaves 8 bytes for the position: refused, not misread.
    let mut w = NifWriter::new(100);
    let bad = w.block("BSTriShape", Vec::new());
    let verts = verts_half(&[[1.0; 3]; 3]);
    let d = bstrishape(&mut w, "Odd", [0.0; 3], -1, -1, -1, desc_half(), 3, &verts, &[[0, 1, 2]]);
    w.set(bad, d);
    // A shape with a NaN and one with an Inf coordinate, and a good one.
    for (name, v) in [("Nan", f32::NAN), ("Inf", f32::INFINITY)] {
        let s = w.block("BSTriShape", Vec::new());
        let verts = verts_sse(&[[0.0; 3], [v, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let d = bstrishape(&mut w, name, [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
        w.set(s, d);
    }
    let ok = w.block("BSTriShape", Vec::new());
    let verts = verts_sse(&PRECISE[..3]);
    let d = bstrishape(&mut w, "Good", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    w.set(ok, d);
    // Real patcher output: good positions, a UV half of 0x7C00 (+Inf) and 0xFFFF (NaN).
    let uvbad = w.block("BSTriShape", Vec::new());
    let mut verts = verts_sse(&PRECISE[..3]);
    verts[24 + 18..24 + 20].copy_from_slice(&0x7C00u16.to_le_bytes());
    verts[48 + 16..48 + 18].copy_from_slice(&0xFFFFu16.to_le_bytes());
    let d = bstrishape(&mut w, "UvBad", [0.0; 3], -1, -1, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    w.set(uvbad, d);
    let m = parse(&w.finish()).unwrap();
    assert_eq!(m.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Good", "UvBad"]);
    assert!(all_finite(&m));
    let uvb = &m.parts[1];
    assert!(uvb.uvs.is_none() && uvb.normals.is_some(), "drawn without the broken channel");
    assert_eq!(uvb.positions, PRECISE[..3]);
    let reasons: Vec<(String, u32)> = m.skipped.iter().map(|s| (s.reason.clone(), s.count)).collect();
    assert!(reasons.contains(&("повреждённые вершины".to_string(), 2)), "{reasons:?}");
    assert!(reasons.iter().any(|(r, _)| r.contains("описание вершин не сходится")), "{reasons:?}");
    assert!(reasons.iter().any(|(r, n)| r.contains("текстурные координаты") && *n == 1), "{reasons:?}");
}
