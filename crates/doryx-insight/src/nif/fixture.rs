//! Synthetic NIF fixtures written field by field (nif.xml order): for the tests here and in
//! other crates (the app's «Виртуальный Data» tests). Not used by DXMod itself.

use super::reader::to_half;
use super::{VA_FULLPREC, VA_NORMAL, VA_UV, VA_VERTEX};

/// Builds a NIF: blocks of named types, a string table, Bethesda header.
pub struct NifWriter {
    bs: u32,
    types: Vec<String>,
    blocks: Vec<(u16, Vec<u8>)>,
    strings: Vec<String>,
}

pub fn le32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
pub fn f(v: &mut Vec<u8>, x: f32) {
    v.extend_from_slice(&x.to_le_bytes());
}
pub fn sized(v: &mut Vec<u8>, s: &str) {
    le32(v, s.len() as u32);
    v.extend_from_slice(s.as_bytes());
}

impl NifWriter {
    pub fn new(bs: u32) -> NifWriter {
        NifWriter { bs, types: Vec::new(), blocks: Vec::new(), strings: Vec::new() }
    }

    pub fn string(&mut self, s: &str) -> i32 {
        if let Some(i) = self.strings.iter().position(|x| x == s) {
            return i as i32;
        }
        self.strings.push(s.to_string());
        (self.strings.len() - 1) as i32
    }

    pub fn block(&mut self, t: &str, data: Vec<u8>) -> i32 {
        let ti = match self.types.iter().position(|x| x == t) {
            Some(i) => i,
            None => {
                self.types.push(t.to_string());
                self.types.len() - 1
            }
        };
        self.blocks.push((ti as u16, data));
        (self.blocks.len() - 1) as i32
    }

    /// Replaces a block's data (to fill references after later blocks exist).
    pub fn set(&mut self, i: i32, data: Vec<u8>) {
        self.blocks[i as usize].1 = data;
    }

    pub fn objnet(&mut self, name: &str, shader_type: bool) -> Vec<u8> {
        let mut v = Vec::new();
        if shader_type {
            le32(&mut v, 0);
        }
        let n = self.string(name);
        le32(&mut v, n as u32);
        le32(&mut v, 0); // extra data
        le32(&mut v, u32::MAX); // controller -1
        v
    }

    pub fn av(&self, trans: [f32; 3], rot: [[f32; 3]; 3], scale: f32) -> Vec<u8> {
        let mut v = Vec::new();
        le32(&mut v, 14);
        for c in trans {
            f(&mut v, c);
        }
        for row in rot {
            for c in row {
                f(&mut v, c);
            }
        }
        f(&mut v, scale);
        le32(&mut v, u32::MAX); // collision
        v
    }

    pub fn node(&mut self, t: &str, name: &str, trans: [f32; 3], rot: [[f32; 3]; 3], scale: f32, children: &[i32]) -> Vec<u8> {
        let mut v = self.objnet(name, false);
        v.extend(self.av(trans, rot, scale));
        le32(&mut v, children.len() as u32);
        for &c in children {
            le32(&mut v, c as u32);
        }
        le32(&mut v, 0); // effects
        let _ = t;
        v
    }

    pub fn finish(&self) -> Vec<u8> {
        let mut d = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
        le32(&mut d, 0x1402_0007);
        d.push(1);
        le32(&mut d, 12);
        le32(&mut d, self.blocks.len() as u32);
        le32(&mut d, self.bs);
        let estr = |d: &mut Vec<u8>, s: &str| {
            d.push((s.len() + 1) as u8);
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        };
        estr(&mut d, "DXMod");
        if self.bs > 130 {
            le32(&mut d, 0);
        }
        if self.bs < 131 {
            estr(&mut d, "");
        }
        estr(&mut d, "");
        if self.bs >= 103 {
            estr(&mut d, "");
        }
        d.extend_from_slice(&(self.types.len() as u16).to_le_bytes());
        for t in &self.types {
            sized(&mut d, t);
        }
        for (t, _) in &self.blocks {
            d.extend_from_slice(&t.to_le_bytes());
        }
        for (_, b) in &self.blocks {
            le32(&mut d, b.len() as u32);
        }
        le32(&mut d, self.strings.len() as u32);
        le32(&mut d, self.strings.iter().map(|s| s.len()).max().unwrap_or(0) as u32);
        for s in &self.strings {
            sized(&mut d, s);
        }
        le32(&mut d, 0); // groups
        for (_, b) in &self.blocks {
            d.extend_from_slice(b);
        }
        le32(&mut d, 1); // roots
        le32(&mut d, 0);
        d
    }
}

pub const ID: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// 90° about Z: x → y.
pub const RZ90: [[f32; 3]; 3] = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];

/// Skyrim SE vertex descriptor (`BSVertexDataSSE`): position f32x3 + bitangent X f32 (16 bytes),
/// UV half x2 at 16, normal bytes at 20; stride 24. No `VA_FULLPREC` flag, as in real SSE meshes.
pub fn desc_sse() -> u64 {
    let stride = 6u64; // 24 / 4
    let uv_off = 4u64; // 16 bytes
    let n_off = 5u64; // 20 bytes
    stride | (uv_off << 8) | (n_off << 16) | ((VA_VERTEX | VA_UV | VA_NORMAL) << 44)
}

/// SSE vertices for [`desc_sse`]: UV = (i * 0.5, 1), normal +Z.
pub fn verts_sse(pts: &[[f32; 3]]) -> Vec<u8> {
    let mut v = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        for c in p {
            f(&mut v, *c);
        }
        f(&mut v, 0.0); // bitangent x
        v.extend_from_slice(&to_half(i as f32 * 0.5).to_le_bytes());
        v.extend_from_slice(&to_half(1.0).to_le_bytes());
        v.extend_from_slice(&[128, 128, 255, 0]); // normal +Z
    }
    v
}

/// Fallout 4 style vertex descriptor (`BSVertexData`, half precision): position half x3 +
/// bitangent X half (8 bytes), UV, normal; stride 16. Read as half only outside Skyrim SE.
pub fn desc_half() -> u64 {
    let stride = 4u64; // 16 / 4
    let uv_off = 2u64; // 8 bytes
    let n_off = 3u64; // 12 bytes
    stride | (uv_off << 8) | (n_off << 16) | ((VA_VERTEX | VA_UV | VA_NORMAL) << 44)
}

pub fn verts_half(pts: &[[f32; 3]]) -> Vec<u8> {
    let mut v = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        for c in p {
            v.extend_from_slice(&to_half(*c).to_le_bytes());
        }
        v.extend_from_slice(&0u16.to_le_bytes()); // bitangent x
        v.extend_from_slice(&to_half(i as f32 * 0.5).to_le_bytes());
        v.extend_from_slice(&to_half(1.0).to_le_bytes());
        v.extend_from_slice(&[128, 128, 255, 0]); // normal +Z
    }
    v
}

/// Vertex descriptor with full-precision positions only (stride 16).
pub fn desc_full() -> u64 {
    4 | ((VA_VERTEX | VA_FULLPREC) << 44)
}

pub fn verts_full(pts: &[[f32; 3]]) -> Vec<u8> {
    let mut v = Vec::new();
    for p in pts {
        for c in p {
            f(&mut v, *c);
        }
        f(&mut v, 0.0);
    }
    v
}

pub fn tris(t: &[[u16; 3]]) -> Vec<u8> {
    t.iter().flat_map(|x| x.iter().flat_map(|i| i.to_le_bytes())).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn bstrishape(w: &mut NifWriter, name: &str, trans: [f32; 3], skin: i32, shader: i32, alpha: i32, desc: u64, nv: u16, verts: &[u8], t: &[[u16; 3]]) -> Vec<u8> {
    let mut v = w.objnet(name, false);
    v.extend(w.av(trans, ID, 1.0));
    for _ in 0..4 {
        f(&mut v, 0.0);
    }
    le32(&mut v, skin as u32);
    le32(&mut v, shader as u32);
    le32(&mut v, alpha as u32);
    v.extend_from_slice(&desc.to_le_bytes());
    if w.bs >= 130 {
        le32(&mut v, t.len() as u32);
    } else {
        v.extend_from_slice(&(t.len() as u16).to_le_bytes());
    }
    v.extend_from_slice(&nv.to_le_bytes());
    let dsize = if verts.is_empty() { 0 } else { verts.len() + 6 * t.len() };
    le32(&mut v, dsize as u32);
    if dsize > 0 {
        v.extend_from_slice(verts);
        v.extend(tris(t));
    }
    le32(&mut v, 0); // particle data size (SSE)
    v
}

pub fn lighting(w: &mut NifWriter, flags2: u32, texset: i32) -> Vec<u8> {
    let mut v = w.objnet("", true);
    le32(&mut v, 0x8000_0000);
    le32(&mut v, flags2);
    for x in [0.0, 0.0, 1.0, 1.0] {
        f(&mut v, x);
    }
    le32(&mut v, texset as u32);
    v.extend_from_slice(&[0u8; 40]); // the rest of the shader, skipped by size
    v
}

pub fn texset(paths: &[&str]) -> Vec<u8> {
    let mut v = Vec::new();
    le32(&mut v, paths.len() as u32);
    for p in paths {
        sized(&mut v, p);
    }
    v
}

pub fn alpha_prop(w: &mut NifWriter, flags: u16, thr: u8) -> Vec<u8> {
    let mut v = w.objnet("", false);
    v.extend_from_slice(&flags.to_le_bytes());
    v.push(thr);
    v
}


/// A one-triangle SSE mesh (`BSFadeNode` → `BSTriShape`) whose diffuse texture is `texture`.
pub fn sample_mesh(texture: &str) -> Vec<u8> {
    let mut w = NifWriter::new(100);
    let root = w.block("BSFadeNode", Vec::new());
    let shape = w.block("BSTriShape", Vec::new());
    let shader = w.block("BSLightingShaderProperty", Vec::new());
    let ts = w.block("BSShaderTextureSet", texset(&[texture, "", ""]));
    let d = w.node("BSFadeNode", "Root", [0.0; 3], ID, 1.0, &[shape]);
    w.set(root, d);
    let verts = verts_sse(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
    let d = bstrishape(&mut w, "Box", [0.0; 3], -1, shader, -1, desc_sse(), 3, &verts, &[[0, 1, 2]]);
    w.set(shape, d);
    let d = lighting(&mut w, 0, ts);
    w.set(shader, d);
    w.finish()
}
