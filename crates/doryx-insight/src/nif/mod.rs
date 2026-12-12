//! A minimal NIF geometry reader for the 3D preview of «Конфликты наглядно».
//!
//! Field order follows niftools `nif.xml` (GPL-3.0, like DXMod) for version 20.2.0.7, user
//! version 12: Skyrim SE (Bethesda stream 100) and Skyrim LE (83). Every block is read inside
//! its own byte range from the block-size table, so an unknown or broken block never breaks
//! the file: it is skipped and reported.
//!
//! Read: the node tree (transforms from the root down), `BSTriShape` and its family
//! (`BSDynamicTriShape`, `BSSubIndexTriShape`, `BSMeshLODTriShape`) with the packed SSE vertex
//! format (half floats unless `VA_FULLPREC`), skinned SSE shapes whose data lives in
//! `NiSkinPartition` (its triangles are indices into the partition's global vertex buffer),
//! LE `NiTriShape` / `BSLODTriShape` + `NiTriShapeData`, materials (`BSLightingShaderProperty` +
//! `BSShaderTextureSet`, `BSEffectShaderProperty`, `NiAlphaProperty`). Skinned meshes are shown
//! in their bind pose. Collision, animation, particles and extra data are not drawn.
//!
//! Limits against corrupt counts: ≤ 3 M triangles in all (the rest is cut and reported),
//! ≤ 65 535 vertices per part (the format's own limit), ≤ 1 M blocks.

pub mod fixture;
pub mod reader;

use std::collections::{BTreeMap, HashMap};

use reader::{Cursor, R, ReadError, half};

/// Bethesda stream version of Skyrim SE meshes.
pub const BS_SSE: u32 = 100;
/// Bethesda stream version of Skyrim LE meshes.
pub const BS_LE: u32 = 83;
/// Triangles drawn at most (all parts together).
pub const MAX_TRIANGLES: usize = 3_000_000;
const MAX_BLOCKS: usize = 1_000_000;

const VA_VERTEX: u64 = 1 << 0;
const VA_UV: u64 = 1 << 1;
const VA_UV2: u64 = 1 << 2;
const VA_NORMAL: u64 = 1 << 3;
const VA_TANGENT: u64 = 1 << 4;
const VA_COLOR: u64 = 1 << 5;
const VA_SKIN: u64 = 1 << 6;
const VA_LAND: u64 = 1 << 7;
const VA_EYE: u64 = 1 << 8;
const VA_FULLPREC: u64 = 1 << 10;

/// Which game the mesh is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshFormat {
    Sse,
    Le,
    Other,
}

/// A parsed file header.
#[derive(Debug, Clone)]
pub struct Header {
    pub version: u32,
    pub user_version: u32,
    pub bs_version: u32,
    /// Block type name of each block.
    pub block_types: Vec<String>,
    /// Byte range of each block.
    pub ranges: Vec<(usize, usize)>,
    pub strings: Vec<String>,
}

/// Alpha mode of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alpha {
    Opaque,
    Test,
    Blend,
}

/// A texture of a part: the texture-set slot and the path as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSlot {
    pub slot: u32,
    pub path: String,
}

/// One drawable part, in world space (Skyrim units, Z up).
#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub block: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    /// Triangles (three indices each).
    pub indices: Vec<u32>,
    pub skinned: bool,
    /// Non-empty texture-set slots (or the effect shader's source as slot 0).
    pub textures: Vec<TextureSlot>,
    pub alpha: Alpha,
    pub alpha_threshold: Option<u8>,
    pub double_sided: bool,
    pub effect_shader: bool,
}

/// Blocks that were not drawn, by type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub type_name: String,
    pub count: u32,
    pub reason: String,
}

/// What a mesh contains.
#[derive(Debug, Clone)]
pub struct Mesh {
    pub format: MeshFormat,
    pub bs_version: u32,
    pub blocks: u32,
    pub parts: Vec<Part>,
    pub skipped: Vec<Skipped>,
    /// Particles are the only geometry.
    pub particles_only: bool,
    pub has_collision: bool,
    /// The triangle limit cut some parts.
    pub truncated: bool,
}

impl Mesh {
    pub fn vertices(&self) -> usize {
        self.parts.iter().map(|p| p.positions.len()).sum()
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.indices.len() / 3).sum()
    }

    /// World-space bounds of every part.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut it = self.parts.iter().flat_map(|p| p.positions.iter());
        let first = *it.next()?;
        let (mut lo, mut hi) = (first, first);
        for p in it {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        Some((lo, hi))
    }
}

fn err(e: impl Into<String>) -> String {
    e.into()
}

/// Parses the header and the block table.
pub fn parse_header(d: &[u8]) -> Result<Header, String> {
    let is_nif = d.starts_with(b"Gamebryo File Format, Version ")
        || d.starts_with(b"NetImmerse File Format, Version ");
    if !is_nif {
        return Err(err("это не файл NIF"));
    }
    let nl = d
        .iter()
        .take(128)
        .position(|&c| c == b'\n')
        .ok_or_else(|| err("заголовок NIF повреждён"))?;
    let mut c = Cursor::new(d, nl + 1, d.len());
    let map = |e: ReadError| format!("заголовок NIF обрывается ({})", e.0);
    let version = c.u32().map_err(map)?;
    if version < 0x1402_0005 {
        return Err(format!(
            "версия NIF {} слишком старая: в ней нет таблицы размеров блоков",
            version_text(version)
        ));
    }
    let _endian = c.u8().map_err(map)?;
    let user_version = c.u32().map_err(map)?;
    let n_blocks = c.u32().map_err(map)? as usize;
    if n_blocks > MAX_BLOCKS {
        return Err(err("слишком много блоков — файл повреждён"));
    }
    let mut bs_version = 0;
    if user_version >= 3 {
        bs_version = c.u32().map_err(map)?;
        c.export_string().map_err(map)?; // author
        if bs_version > 130 {
            c.u32().map_err(map)?;
        }
        if bs_version < 131 {
            c.export_string().map_err(map)?; // process script
        }
        c.export_string().map_err(map)?; // export script
        if bs_version >= 103 {
            c.export_string().map_err(map)?; // max filepath
        }
    }
    let n_types = c.u16().map_err(map)? as usize;
    let mut types = Vec::with_capacity(n_types);
    for _ in 0..n_types {
        types.push(c.sized_string().map_err(map)?);
    }
    let mut type_idx = Vec::with_capacity(n_blocks);
    for _ in 0..n_blocks {
        type_idx.push((c.u16().map_err(map)? & 0x7FFF) as usize);
    }
    let mut sizes = Vec::with_capacity(n_blocks);
    for _ in 0..n_blocks {
        sizes.push(c.u32().map_err(map)? as usize);
    }
    let n_strings = c.u32().map_err(map)? as usize;
    c.u32().map_err(map)?; // max string length
    if n_strings > c.left() / 4 {
        return Err(err("таблица строк NIF повреждена"));
    }
    let mut strings = Vec::with_capacity(n_strings);
    for _ in 0..n_strings {
        strings.push(c.sized_string().map_err(map)?);
    }
    let n_groups = c.u32().map_err(map)? as usize;
    c.skip_n(n_groups, 4).map_err(map)?;
    let mut pos = c.pos;
    let mut ranges = Vec::with_capacity(n_blocks);
    let mut block_types = Vec::with_capacity(n_blocks);
    for i in 0..n_blocks {
        let end = pos
            .checked_add(sizes[i])
            .filter(|&e| e <= d.len())
            .ok_or_else(|| err("файл NIF короче своей таблицы блоков — обрезан"))?;
        ranges.push((pos, end));
        block_types.push(
            types
                .get(type_idx[i])
                .cloned()
                .ok_or_else(|| err("неверный номер типа блока"))?,
        );
        pos = end;
    }
    Ok(Header {
        version,
        user_version,
        bs_version,
        block_types,
        ranges,
        strings,
    })
}

/// "20.2.0.7".
pub fn version_text(v: u32) -> String {
    format!("{}.{}.{}.{}", v >> 24, (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Xf {
    rot: [[f32; 3]; 3],
    trans: [f32; 3],
    scale: f32,
}

impl Xf {
    const ID: Xf = Xf {
        rot: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        trans: [0.0; 3],
        scale: 1.0,
    };

    fn rotate(&self, v: [f32; 3]) -> [f32; 3] {
        let r = &self.rot;
        [
            r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
            r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
            r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
        ]
    }

    fn point(&self, v: [f32; 3]) -> [f32; 3] {
        let r = self.rotate([v[0] * self.scale, v[1] * self.scale, v[2] * self.scale]);
        [r[0] + self.trans[0], r[1] + self.trans[1], r[2] + self.trans[2]]
    }

    /// `self ∘ child`: the child's local transform inside `self`.
    fn then(&self, child: &Xf) -> Xf {
        let mut rot = [[0.0f32; 3]; 3];
        for (i, row) in rot.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..3).map(|k| self.rot[i][k] * child.rot[k][j]).sum();
            }
        }
        Xf {
            rot,
            trans: self.point(child.trans),
            scale: self.scale * child.scale,
        }
    }
}

/// `NiObjectNET`: the name (string index) after the optional Skyrim shader type.
fn object_net(c: &mut Cursor<'_>, shader_type: bool) -> R<i32> {
    if shader_type {
        c.u32()?;
    }
    let name = c.i32()?;
    let n = c.u32()? as usize;
    c.skip_n(n, 4)?;
    c.i32()?; // controller
    Ok(name)
}

/// `NiAVObject`: flags, the local transform, (old) properties, collision.
fn av_object(c: &mut Cursor<'_>, bs: u32) -> R<Xf> {
    if bs > 26 {
        c.u32()?;
    } else {
        c.u16()?;
    }
    let trans = c.vec3()?;
    let mut rot = [[0.0f32; 3]; 3];
    for row in &mut rot {
        *row = c.vec3()?;
    }
    let scale = c.f32()?;
    if bs <= 34 {
        let n = c.u32()? as usize;
        c.skip_n(n, 4)?;
    }
    c.i32()?; // collision
    let scale = if scale.is_finite() && scale != 0.0 { scale } else { 1.0 };
    Ok(Xf { rot, trans, scale })
}

/// Packed SSE vertices (`BSVertexDataSSE`) by the vertex descriptor.
#[derive(Debug, Clone, Default)]
struct Verts {
    pos: Vec<[f32; 3]>,
    uv: Option<Vec<[f32; 2]>>,
    nrm: Option<Vec<[f32; 3]>>,
}

/// Packed vertices by the vertex descriptor (`desc`): bits 0–3 the stride / 4, then 4-bit
/// offsets / 4 of UV (8–11), UV2 (12–15), normal (16–19), tangent (20–23), colour (24–27), skin
/// (28–31), landscape (32–35) and eye data (36–39); attribute flags from bit 44.
///
/// Skyrim SE (`BSVertexDataSSE`, stream 100) ALWAYS stores the position as a `Vector3` of f32
/// plus an f32 bitangent X (16 bytes) — `VA_FULLPREC` is not consulted (nif.xml; nifly reads
/// SSE as full precision too). Only Fallout 4's `BSVertexData` (stream 130+) uses half floats
/// unless `VA_FULLPREC` is set. The room before the next attribute must agree, else the shape
/// is refused instead of being read from the wrong bytes.
fn read_verts(c: &mut Cursor<'_>, n: usize, desc: u64, bs: u32) -> R<Verts> {
    let stride = ((desc & 0xF) * 4) as usize;
    let attrs = (desc >> 44) & 0xFFF;
    let off = |shift: u32| (((desc >> shift) & 0xF) * 4) as usize;
    let uv_off = off(8);
    let n_off = off(16);
    let raw = c.bytes(n.checked_mul(stride).ok_or_else(|| ReadError("переполнение".into()))?)?;
    let mut v = Verts::default();
    let h = |b: &[u8], at: usize| half(u16::from_le_bytes([b[at], b[at + 1]]));
    let f = |b: &[u8], at: usize| f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let full = bs == BS_SSE || attrs & VA_FULLPREC != 0;
    // Bytes before the first attribute that follows the position.
    let room = [
        (VA_UV, 8),
        (VA_UV2, 12),
        (VA_NORMAL, 16),
        (VA_TANGENT, 20),
        (VA_COLOR, 24),
        (VA_SKIN, 28),
        (VA_LAND, 32),
        (VA_EYE, 36),
    ]
    .iter()
    .filter(|(flag, _)| attrs & flag != 0)
    .map(|&(_, shift)| off(shift))
    .filter(|&o| o > 0)
    .min()
    .unwrap_or(stride)
    .min(stride);
    let need = if full { 12 } else { 6 };
    if attrs & VA_VERTEX != 0 && room < need {
        return Err(ReadError(format!(
            "описание вершин не сходится: под координаты {room} байт, нужно {need}"
        )));
    }
    let has_pos = attrs & VA_VERTEX != 0;
    let has_uv = attrs & VA_UV != 0 && uv_off + 4 <= stride;
    let has_n = attrs & VA_NORMAL != 0 && n_off + 3 <= stride;
    if has_uv {
        v.uv = Some(Vec::with_capacity(n));
    }
    if has_n {
        v.nrm = Some(Vec::with_capacity(n));
    }
    for i in 0..n {
        let b = &raw[i * stride..(i + 1) * stride];
        if has_pos {
            v.pos.push(if full {
                [f(b, 0), f(b, 4), f(b, 8)]
            } else {
                [h(b, 0), h(b, 2), h(b, 4)]
            });
        }
        if let Some(uv) = &mut v.uv {
            uv.push([h(b, uv_off), h(b, uv_off + 2)]);
        }
        if let Some(nr) = &mut v.nrm {
            let s = |x: u8| x as f32 / 127.5 - 1.0;
            nr.push([s(b[n_off]), s(b[n_off + 1]), s(b[n_off + 2])]);
        }
    }
    Ok(v)
}

fn triangles(c: &mut Cursor<'_>, n: usize) -> R<Vec<[u16; 3]>> {
    let raw = c.bytes(n.checked_mul(6).ok_or_else(|| ReadError("переполнение".into()))?)?;
    Ok(raw
        .as_chunks::<6>()
        .0
        .iter()
        .map(|t| {
            [
                u16::from_le_bytes([t[0], t[1]]),
                u16::from_le_bytes([t[2], t[3]]),
                u16::from_le_bytes([t[4], t[5]]),
            ]
        })
        .collect())
}

#[derive(Debug, Clone)]
struct SseShape {
    name: i32,
    xf: Xf,
    skin: i32,
    shader: i32,
    alpha: i32,
    nv: usize,
    verts: Option<Verts>,
    tris: Vec<[u16; 3]>,
    dynamic: Option<Vec<[f32; 3]>>,
}

#[derive(Debug, Clone)]
struct LeShape {
    name: i32,
    xf: Xf,
    data: i32,
    skin: i32,
    shader: i32,
    alpha: i32,
}

#[derive(Debug, Clone)]
struct LeData {
    pos: Vec<[f32; 3]>,
    nrm: Option<Vec<[f32; 3]>>,
    uv: Option<Vec<[f32; 2]>>,
    tris: Vec<[u16; 3]>,
}

#[derive(Debug, Clone)]
struct SkinPartition {
    verts: Option<Verts>,
    tris: Vec<[u16; 3]>,
}

#[derive(Debug, Clone)]
enum Block {
    Node { xf: Xf, children: Vec<i32> },
    Sse(Box<SseShape>),
    Le(LeShape),
    LeData(Box<LeData>),
    TextureSet(Vec<String>),
    Lighting { flags2: u32, texture_set: i32 },
    Effect { flags2: u32, source: String },
    AlphaProp { flags: u16, threshold: u8 },
    SkinInstance { partition: i32 },
    Partition(Box<SkinPartition>),
    Other,
}

const NODES: &[&str] = &[
    "NiNode",
    "BSFadeNode",
    "BSLeafAnimNode",
    "BSTreeNode",
    "BSMultiBoundNode",
    "BSOrderedNode",
    "NiSwitchNode",
    "NiBillboardNode",
    "BSValueNode",
    "NiLODNode",
    "BSBlastNode",
    "BSDamageStage",
    "BSMasterParticleSystem",
    "BSRangeNode",
    "BSDebrisNode",
    "NiBone",
    "BSFaceGenNiNode",
    "NiSortAdjustNode",
    "BSNiNode",
    "BSWeakReferenceNode",
    "AvoidNode",
];
const SSE_SHAPES: &[&str] = &[
    "BSTriShape",
    "BSDynamicTriShape",
    "BSSubIndexTriShape",
    "BSMeshLODTriShape",
];
const LE_SHAPES: &[&str] = &["NiTriShape", "BSLODTriShape"];

fn is_particles(t: &str) -> bool {
    t.contains("Particle") || t.starts_with("NiPSys") || t.starts_with("BSPSys") || t.starts_with("BSStripPSys")
}

/// Blocks DXMod knows and does not need for drawing (never reported).
fn is_ignored(t: &str) -> bool {
    const ENDS: &[&str] = &[
        "Controller",
        "Interpolator",
        "ExtraData",
        "Property",
        "Data",
        "Sequence",
        "Manager",
        "Palette",
        "Light",
        "Marker",
        "MarkerNode",
        "Bound",
        "BoundAABB",
        "BoundOBB",
        "BoundSphere",
        "Modifier",
        "Emitter",
        "Camera",
        "Texture",
    ];
    t.starts_with("bhk")
        || t.starts_with("hk")
        || t.starts_with("BSConnectPoint")
        || t.starts_with("NiCollision")
        || t == "BSXFlags"
        || t == "NiSkinInstance"
        || t == "BSDismemberSkinInstance"
        || t == "NiSkinPartition"
        || t == "BSShaderTextureSet"
        || t == "BSMultiBound"
        || ENDS.iter().any(|e| t.ends_with(e))
}

fn parse_block(t: &str, c: &mut Cursor<'_>, bs: u32) -> R<Block> {
    if NODES.contains(&t) {
        object_net(c, false)?;
        let xf = av_object(c, bs)?;
        let n = c.u32()? as usize;
        if n > c.left() / 4 {
            return Err(ReadError("неверное число дочерних узлов".into()));
        }
        let children = (0..n).map(|_| c.i32()).collect::<R<Vec<i32>>>()?;
        return Ok(Block::Node { xf, children });
    }
    if SSE_SHAPES.contains(&t) {
        let name = object_net(c, false)?;
        let xf = av_object(c, bs)?;
        c.skip(16)?; // bounding sphere
        if bs >= 155 {
            c.skip(24)?;
        }
        let skin = c.i32()?;
        let shader = c.i32()?;
        let alpha = c.i32()?;
        let desc = c.u64()?;
        let ntri = if bs >= 130 { c.u32()? as usize } else { c.u16()? as usize };
        let nv = c.u16()? as usize;
        let dsize = c.u32()? as usize;
        let mut verts = None;
        let mut tris = Vec::new();
        if dsize > 0 {
            verts = Some(read_verts(c, nv, desc, bs)?);
            tris = triangles(c, ntri)?;
        }
        let mut dynamic = None;
        if t == "BSDynamicTriShape" {
            if bs == BS_SSE {
                let particles = c.u32()? as usize;
                if particles > 0 {
                    c.skip_n(nv, 12)?;
                    c.skip_n(ntri, 6)?;
                }
            }
            let dyn_size = c.u32()? as usize;
            let n = dyn_size / 16;
            let mut p = Vec::with_capacity(n.min(65_536));
            for _ in 0..n {
                let v = c.vec3()?;
                c.f32()?;
                p.push(v);
            }
            dynamic = Some(p);
        }
        return Ok(Block::Sse(Box::new(SseShape {
            name,
            xf,
            skin,
            shader,
            alpha,
            nv,
            verts,
            tris,
            dynamic,
        })));
    }
    if LE_SHAPES.contains(&t) {
        let name = object_net(c, false)?;
        let xf = av_object(c, bs)?;
        let data = c.i32()?;
        let skin = c.i32()?;
        let n_mat = c.u32()? as usize;
        c.skip_n(n_mat, 8)?;
        c.i32()?; // active material
        c.u8()?; // dirty flag
        let (shader, alpha) = if bs > 34 { (c.i32()?, c.i32()?) } else { (-1, -1) };
        return Ok(Block::Le(LeShape {
            name,
            xf,
            data,
            skin,
            shader,
            alpha,
        }));
    }
    match t {
        "NiTriShapeData" => {
            c.i32()?; // group id
            let nv = c.u16()? as usize;
            c.u8()?;
            c.u8()?;
            let has_v = c.u8()? != 0;
            let mut pos = Vec::new();
            if has_v {
                pos.reserve(nv);
                for _ in 0..nv {
                    pos.push(c.vec3()?);
                }
            }
            let vflags = c.u16()?;
            if bs > 0 {
                c.u32()?; // material CRC
            }
            let has_n = c.u8()? != 0;
            let mut nrm = None;
            if has_n {
                let mut v = Vec::with_capacity(nv);
                for _ in 0..nv {
                    v.push(c.vec3()?);
                }
                nrm = Some(v);
                if vflags & 0x1000 != 0 {
                    c.skip_n(nv, 24)?;
                }
            }
            c.skip(16)?; // center, radius
            if c.u8()? != 0 {
                c.skip_n(nv, 16)?;
            }
            let n_uv = (vflags & 1) as usize;
            let mut uv = None;
            for set in 0..n_uv {
                let mut v = Vec::with_capacity(nv);
                for _ in 0..nv {
                    v.push([c.f32()?, c.f32()?]);
                }
                if set == 0 {
                    uv = Some(v);
                }
            }
            c.u16()?; // consistency
            c.i32()?; // additional data
            let ntri = c.u16()? as usize;
            c.u32()?; // triangle points
            let has_t = c.u8()? != 0;
            let tris = if has_t { triangles(c, ntri)? } else { Vec::new() };
            Ok(Block::LeData(Box::new(LeData { pos, nrm, uv, tris })))
        }
        "BSShaderTextureSet" => {
            let n = c.i32()?.max(0) as usize;
            if n > 64 {
                return Err(ReadError("неверное число текстур".into()));
            }
            Ok(Block::TextureSet((0..n).map(|_| c.sized_string()).collect::<R<_>>()?))
        }
        "BSLightingShaderProperty" => {
            object_net(c, (83..=139).contains(&bs))?;
            let mut flags2 = 0;
            if bs < 130 {
                c.u32()?;
                flags2 = c.u32()?;
            }
            c.skip(16)?; // UV offset, scale
            Ok(Block::Lighting {
                flags2,
                texture_set: c.i32()?,
            })
        }
        "BSEffectShaderProperty" => {
            object_net(c, false)?;
            let mut flags2 = 0;
            if bs < 130 {
                c.u32()?;
                flags2 = c.u32()?;
            }
            c.skip(16)?;
            Ok(Block::Effect {
                flags2,
                source: c.sized_string()?,
            })
        }
        "NiAlphaProperty" => {
            object_net(c, false)?;
            let flags = c.u16()?;
            let threshold = c.u8()?;
            Ok(Block::AlphaProp { flags, threshold })
        }
        "NiSkinInstance" | "BSDismemberSkinInstance" => {
            c.i32()?; // skin data
            Ok(Block::SkinInstance { partition: c.i32()? })
        }
        "NiSkinPartition" if bs == BS_SSE => {
            let n_parts = c.u32()? as usize;
            let dsize = c.u32()? as usize;
            let vsize = c.u32()? as usize;
            let desc = c.u64()?;
            let verts = if dsize > 0 && vsize > 0 {
                let n = dsize / vsize;
                let start = c.pos;
                let v = read_verts(c, n, desc, bs)?;
                c.pos = start;
                c.skip(dsize)?;
                Some(v)
            } else {
                c.skip(dsize)?;
                None
            };
            let mut tris = Vec::new();
            for _ in 0..n_parts {
                let nv = c.u16()? as usize;
                let nt = c.u16()? as usize;
                let nb = c.u16()? as usize;
                let ns = c.u16()? as usize;
                let nw = c.u16()? as usize;
                c.skip_n(nb, 2)?;
                if c.u8()? != 0 {
                    c.skip_n(nv, 2)?;
                }
                if c.u8()? != 0 {
                    c.skip_n(nv.saturating_mul(nw), 4)?;
                }
                let mut strip_total = 0usize;
                for _ in 0..ns {
                    strip_total += c.u16()? as usize;
                }
                if c.u8()? != 0 {
                    if ns > 0 {
                        c.skip_n(strip_total, 2)?;
                    } else {
                        c.skip_n(nt, 6)?;
                    }
                }
                if c.u8()? != 0 {
                    c.skip_n(nv.saturating_mul(nw), 1)?;
                }
                c.u8()?; // LOD level
                c.u8()?; // global VB
                c.u64()?; // vertex desc
                tris.extend(triangles(c, nt)?);
            }
            Ok(Block::Partition(Box::new(SkinPartition { verts, tris })))
        }
        _ => Ok(Block::Other),
    }
}

fn add_skip(map: &mut BTreeMap<(String, String), u32>, t: &str, reason: &str) {
    *map.entry((t.to_string(), reason.to_string())).or_default() += 1;
}

/// Reads the geometry of a NIF.
pub fn parse(d: &[u8]) -> Result<Mesh, String> {
    let h = parse_header(d)?;
    let bs = h.bs_version;
    let format = match (h.version, h.user_version, bs) {
        (0x1402_0007, 12, BS_SSE) => MeshFormat::Sse,
        (0x1402_0007, 12, BS_LE) => MeshFormat::Le,
        _ => MeshFormat::Other,
    };
    let mut skip_map: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut has_collision = false;
    let mut has_particles = false;
    let mut blocks: Vec<Block> = Vec::with_capacity(h.block_types.len());
    let mut errors: HashMap<usize, String> = HashMap::new();
    for (i, t) in h.block_types.iter().enumerate() {
        let (s, e) = h.ranges[i];
        let mut c = Cursor::new(d, s, e);
        if t.starts_with("bhk") {
            has_collision = true;
        }
        let known = NODES.contains(&t.as_str())
            || SSE_SHAPES.contains(&t.as_str())
            || LE_SHAPES.contains(&t.as_str());
        let is_shape = SSE_SHAPES.contains(&t.as_str()) || LE_SHAPES.contains(&t.as_str());
        let block = match parse_block(t, &mut c, bs) {
            Ok(b) => b,
            Err(ReadError(m)) => {
                if !is_shape {
                    add_skip(&mut skip_map, t, &format!("ошибка чтения: {m}"));
                }
                errors.insert(i, m);
                Block::Other
            }
        };
        if matches!(block, Block::Other) && !known && !errors.contains_key(&i) {
            if is_particles(t) {
                has_particles = true;
                if t.ends_with("System") {
                    add_skip(&mut skip_map, t, "частицы (эффекты) DXMod не рисует");
                }
            } else if t == "NiTriStrips" {
                add_skip(&mut skip_map, t, "полосы треугольников (NiTriStrips) не поддерживаются — Skyrim SE их тоже не рисует");
            } else if !is_ignored(t) {
                add_skip(&mut skip_map, t, "неизвестный блок — пропущен по таблице размеров");
            }
        }
        blocks.push(block);
    }

    // Parents of nodes and shapes.
    let mut parent: HashMap<usize, usize> = HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        if let Block::Node { children, .. } = b {
            for &ch in children {
                if ch >= 0 && (ch as usize) < blocks.len() && ch as usize != i {
                    parent.entry(ch as usize).or_insert(i);
                }
            }
        }
    }
    let local = |i: usize| -> Option<Xf> {
        match &blocks[i] {
            Block::Node { xf, .. } => Some(*xf),
            Block::Sse(s) => Some(s.xf),
            Block::Le(s) => Some(s.xf),
            _ => None,
        }
    };
    let world = |i: usize| -> Xf {
        let mut chain = vec![i];
        let mut cur = i;
        while let Some(&p) = parent.get(&cur) {
            if chain.len() > 256 || chain.contains(&p) {
                break;
            }
            chain.push(p);
            cur = p;
        }
        let mut xf = Xf::ID;
        for &b in chain.iter().rev() {
            if let Some(l) = local(b) {
                xf = xf.then(&l);
            }
        }
        xf
    };
    let name_of = |idx: i32| -> String {
        usize::try_from(idx)
            .ok()
            .and_then(|i| h.strings.get(i))
            .cloned()
            .unwrap_or_default()
    };

    let mut parts = Vec::new();
    let mut tri_budget = MAX_TRIANGLES;
    let mut truncated = false;
    for (i, t) in h.block_types.iter().enumerate() {
        let is_shape = SSE_SHAPES.contains(&t.as_str()) || LE_SHAPES.contains(&t.as_str());
        if !is_shape {
            continue;
        }
        if let Some(m) = errors.get(&i) {
            add_skip(&mut skip_map, t, &format!("ошибка чтения: {m}"));
            continue;
        }
        let built = match &blocks[i] {
            Block::Sse(s) => sse_part(s, &blocks),
            Block::Le(s) => le_part(s, &blocks),
            _ => Err("не прочитан".to_string()),
        };
        let (mut pos, mut nrm, uv, mut idx, skinned, name_idx, shader, alpha) = match built {
            Ok(b) => b,
            Err(reason) => {
                add_skip(&mut skip_map, t, &reason);
                continue;
            }
        };
        if idx.is_empty() {
            add_skip(&mut skip_map, t, "нет треугольников");
            continue;
        }
        let xf = world(i);
        for p in &mut pos {
            *p = xf.point(*p);
        }
        if let Some(n) = &mut nrm {
            for v in n.iter_mut() {
                let r = xf.rotate(*v);
                let l = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt().max(1e-6);
                *v = [r[0] / l, r[1] / l, r[2] / l];
            }
        }
        // Never hand NaN / Inf to the 3D view. Bad positions: the part is dropped and named. Bad
        // UVs or normals only (seen in real patcher output: UV halves 0x7C00 / 0xFFFF): the part
        // is drawn without that channel, and that is named too.
        if !pos.iter().all(|p| p.iter().all(|c| c.is_finite())) {
            add_skip(&mut skip_map, t, "повреждённые вершины");
            continue;
        }
        let mut uv = uv;
        if nrm.as_ref().is_some_and(|n| !n.iter().all(|p| p.iter().all(|c| c.is_finite()))) {
            nrm = None;
            add_skip(&mut skip_map, t, "повреждённые нормали — часть показана без них");
        }
        if uv.as_ref().is_some_and(|u| !u.iter().all(|p| p.iter().all(|c| c.is_finite()))) {
            uv = None;
            add_skip(&mut skip_map, t, "повреждённые текстурные координаты — часть показана без текстуры");
        }
        if tri_budget == 0 {
            truncated = true;
            continue;
        }
        if idx.len() / 3 > tri_budget {
            idx.truncate(tri_budget * 3);
            truncated = true;
        }
        tri_budget -= idx.len() / 3;
        let mut part = Part {
            name: name_of(name_idx),
            block: t.clone(),
            positions: pos,
            normals: nrm,
            uvs: uv,
            indices: std::mem::take(&mut idx),
            skinned,
            textures: Vec::new(),
            alpha: Alpha::Opaque,
            alpha_threshold: None,
            double_sided: false,
            effect_shader: false,
        };
        match get(&blocks, shader) {
            Some(Block::Lighting { flags2, texture_set }) => {
                part.double_sided = flags2 & 0x10 != 0;
                if let Some(Block::TextureSet(tex)) = get(&blocks, *texture_set) {
                    part.textures = tex
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| !p.trim().is_empty())
                        .map(|(s, p)| TextureSlot { slot: s as u32, path: p.clone() })
                        .collect();
                }
            }
            Some(Block::Effect { flags2, source }) => {
                part.effect_shader = true;
                part.double_sided = flags2 & 0x10 != 0;
                if !source.trim().is_empty() {
                    part.textures.push(TextureSlot { slot: 0, path: source.clone() });
                }
            }
            _ => {}
        }
        if let Some(Block::AlphaProp { flags, threshold }) = get(&blocks, alpha) {
            if flags & 0x200 != 0 {
                part.alpha = Alpha::Test;
                part.alpha_threshold = Some(*threshold);
            } else if flags & 0x1 != 0 {
                part.alpha = Alpha::Blend;
            }
        }
        parts.push(part);
    }
    let skipped = skip_map
        .into_iter()
        .map(|((type_name, reason), count)| Skipped { type_name, count, reason })
        .collect();
    Ok(Mesh {
        format,
        bs_version: bs,
        blocks: h.block_types.len() as u32,
        particles_only: parts.is_empty() && has_particles,
        parts,
        skipped,
        has_collision,
        truncated,
    })
}

fn get(blocks: &[Block], r: i32) -> Option<&Block> {
    usize::try_from(r).ok().and_then(|i| blocks.get(i))
}

type Built = (
    Vec<[f32; 3]>,
    Option<Vec<[f32; 3]>>,
    Option<Vec<[f32; 2]>>,
    Vec<u32>,
    bool,
    i32,
    i32,
    i32,
);

fn check_indices(tris: &[[u16; 3]], n: usize) -> Result<Vec<u32>, String> {
    let mut out = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        for &v in t {
            if v as usize >= n {
                return Err(format!("треугольник ссылается на вершину {v}, а их {n}"));
            }
            out.push(v as u32);
        }
    }
    Ok(out)
}

fn sse_part(s: &SseShape, blocks: &[Block]) -> Result<Built, String> {
    let skinned = s.skin >= 0;
    let (verts, tris): (Verts, &[[u16; 3]]) = match &s.verts {
        Some(v) => (v.clone(), &s.tris),
        None => {
            let partition = match get(blocks, s.skin) {
                Some(Block::SkinInstance { partition }) => get(blocks, *partition),
                _ => None,
            };
            match partition {
                Some(Block::Partition(p)) => match &p.verts {
                    Some(v) => (v.clone(), &p.tris),
                    None if s.dynamic.is_some() => (Verts::default(), &p.tris),
                    None => return Err("в разбиении скина нет вершин".into()),
                },
                _ if s.nv == 0 => return Err("нет вершин".into()),
                _ => return Err("данные геометрии не найдены (нет NiSkinPartition)".into()),
            }
        }
    };
    let mut pos = verts.pos;
    // FaceGen heads keep their positions in the dynamic array.
    if let Some(d) = &s.dynamic
        && !d.is_empty()
    {
        pos = d.clone();
    }
    if pos.is_empty() {
        return Err("в вершинах нет координат".into());
    }
    let n = pos.len();
    let idx = check_indices(tris, n)?;
    let nrm = verts.nrm.filter(|v| v.len() == n);
    let uv = verts.uv.filter(|v| v.len() == n);
    Ok((pos, nrm, uv, idx, skinned, s.name, s.shader, s.alpha))
}

fn le_part(s: &LeShape, blocks: &[Block]) -> Result<Built, String> {
    let Some(Block::LeData(d)) = get(blocks, s.data) else {
        return Err("нет блока NiTriShapeData".into());
    };
    if d.pos.is_empty() {
        return Err("в данных нет вершин".into());
    }
    let n = d.pos.len();
    let idx = check_indices(&d.tris, n)?;
    Ok((
        d.pos.clone(),
        d.nrm.clone().filter(|v| v.len() == n),
        d.uv.clone().filter(|v| v.len() == n),
        idx,
        s.skin >= 0,
        s.name,
        s.shader,
        s.alpha,
    ))
}

/// Byte ranges of one part in [`geometry_buffer`]: `(offset, length)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartRanges {
    pub positions: (usize, usize),
    pub normals: Option<(usize, usize)>,
    pub uvs: Option<(usize, usize)>,
    pub indices: (usize, usize),
}

/// One little-endian buffer for the UI: per part Float32 positions ×3, normals ×3, UVs ×2 and
/// Uint32 indices ×3, each section 4-byte aligned.
pub fn geometry_buffer(mesh: &Mesh) -> (Vec<u8>, Vec<PartRanges>) {
    let total: usize = mesh
        .parts
        .iter()
        .map(|p| p.positions.len() * (12 + 12 + 8) + p.indices.len() * 4)
        .sum();
    let mut buf = Vec::with_capacity(total);
    let mut out = Vec::with_capacity(mesh.parts.len());
    for p in &mesh.parts {
        let start = buf.len();
        for v in &p.positions {
            for c in v {
                buf.extend_from_slice(&c.to_le_bytes());
            }
        }
        let positions = (start, buf.len() - start);
        let normals = p.normals.as_ref().map(|n| {
            let s = buf.len();
            for v in n {
                for c in v {
                    buf.extend_from_slice(&c.to_le_bytes());
                }
            }
            (s, buf.len() - s)
        });
        let uvs = p.uvs.as_ref().map(|u| {
            let s = buf.len();
            for v in u {
                for c in v {
                    buf.extend_from_slice(&c.to_le_bytes());
                }
            }
            (s, buf.len() - s)
        });
        let s = buf.len();
        for i in &p.indices {
            buf.extend_from_slice(&i.to_le_bytes());
        }
        out.push(PartRanges {
            positions,
            normals,
            uvs,
            indices: (s, buf.len() - s),
        });
    }
    (buf, out)
}

/// Normalises a texture path from a mesh to `textures\…` (`\` separators, case kept): an
/// absolute path is cut after its last `\data\`; otherwise at the first `textures\` folder, or
/// the prefix is added. `None` for an empty path.
pub fn normalize_texture_path(p: &str) -> Option<String> {
    let t = p.trim().trim_matches('\0').replace('/', "\\");
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if let Some(i) = lower.rfind("\\data\\textures\\") {
        return Some(t[i + 6..].to_string());
    }
    let at_boundary = |i: usize| i == 0 || lower.as_bytes()[i - 1] == b'\\';
    if let Some(i) = lower
        .match_indices("textures\\")
        .map(|(i, _)| i)
        .find(|&i| at_boundary(i))
    {
        return Some(t[i..].to_string());
    }
    let rest = t.trim_start_matches('\\');
    let rest = if rest.to_ascii_lowercase().starts_with("data\\") { &rest[5..] } else { rest };
    Some(format!("textures\\{rest}"))
}

#[cfg(test)]
mod tests;
