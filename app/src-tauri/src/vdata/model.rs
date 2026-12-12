//! «Конфликты наглядно» / «Виртуальный Data»: the contract types (`app\src\api\contract.ts`,
//! `ROOT_PATH` … `MeshPreview`).

use serde::{Deserialize, Serialize};

/// The pseudo-root «Корень игры (Root)»: `Data\Root\…` is listed under it.
pub const ROOT_PATH: &str = "<root>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VDataOriginKind {
    Game,
    Mod,
    Overwrite,
    Archive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VDataFileKind {
    Texture,
    Mesh,
    Animation,
    Script,
    Sound,
    Plugin,
    Archive,
    Interface,
    Other,
}

impl VDataFileKind {
    pub const ALL: [VDataFileKind; 9] = [
        VDataFileKind::Texture,
        VDataFileKind::Mesh,
        VDataFileKind::Animation,
        VDataFileKind::Script,
        VDataFileKind::Sound,
        VDataFileKind::Plugin,
        VDataFileKind::Archive,
        VDataFileKind::Interface,
        VDataFileKind::Other,
    ];

    pub fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VDataConflict {
    None,
    Loose,
    OverArchive,
    Archives,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataWinner {
    pub kind: VDataOriginKind,
    pub mod_id: Option<u32>,
    pub name: String,
    pub archive: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataOrigin {
    pub kind: VDataOriginKind,
    pub mod_id: Option<u32>,
    pub name: String,
    pub archive: Option<String>,
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub loaded_by: Option<String>,
    pub size_bytes: u64,
    pub packed: bool,
    pub modified: Option<String>,
    pub wins: bool,
    pub same_as_winner: Option<bool>,
}

impl VDataOrigin {
    pub fn winner(&self) -> VDataWinner {
        VDataWinner {
            kind: self.kind,
            mod_id: self.mod_id,
            name: self.name.clone(),
            archive: self.archive.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataEntry {
    pub name: String,
    pub path: String,
    pub is_folder: bool,
    pub files: u32,
    pub conflicts: u32,
    pub kind: Option<VDataFileKind>,
    pub size_bytes: Option<u64>,
    pub winner: Option<VDataWinner>,
    pub providers: u32,
    pub conflict: VDataConflict,
    pub identical: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataFolder {
    pub path: String,
    pub name: String,
    pub children: u32,
    pub files: u32,
    pub conflicts: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VDataSort {
    #[default]
    Name,
    Size,
    Winner,
    Providers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VDataSource {
    #[default]
    All,
    Loose,
    Archives,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VDataFilters {
    pub only_conflicts: Option<bool>,
    pub mod_id: Option<u32>,
    pub kinds: Option<Vec<VDataFileKind>>,
    pub extensions: Option<Vec<String>>,
    pub source: Option<VDataSource>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VDataListOptions {
    #[serde(flatten)]
    pub filters: VDataFilters,
    pub offset: u32,
    pub limit: u32,
    pub sort: Option<VDataSort>,
    pub desc: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VDataSearchOptions {
    #[serde(flatten)]
    pub filters: VDataFilters,
    pub under: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataPage {
    pub generation: u64,
    pub folder: VDataFolder,
    pub total: u32,
    pub offset: u32,
    pub entries: Vec<VDataEntry>,
    pub building: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataSearchResult {
    pub generation: u64,
    pub total: u32,
    pub capped: bool,
    pub entries: Vec<VDataEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildState {
    Building,
    Ready,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataArchives {
    pub loaded: u32,
    pub not_loaded: Vec<String>,
    pub missing_in_ini: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VDataStatus {
    pub generation: u64,
    pub profile: String,
    pub state: BuildState,
    pub archive_layer: BuildState,
    pub files: u32,
    pub loose_files: u32,
    pub archive_files: u32,
    pub folders: u32,
    pub conflicts: u32,
    pub archives: VDataArchives,
    pub built_ms: u64,
    pub message: Option<String>,
}

impl VDataStatus {
    pub fn building(generation: u64, profile: &str) -> VDataStatus {
        VDataStatus {
            generation,
            profile: profile.to_string(),
            state: BuildState::Building,
            archive_layer: BuildState::Building,
            files: 0,
            loose_files: 0,
            archive_files: 0,
            folders: 0,
            conflicts: 0,
            archives: VDataArchives::default(),
            built_ms: 0,
            message: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewKind {
    Texture,
    Mesh,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileOrigins {
    pub generation: u64,
    pub path: String,
    pub kind: VDataFileKind,
    pub origins: Vec<VDataOrigin>,
    pub note: Option<String>,
    pub preview: Option<PreviewKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureInfo {
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub format_label: String,
    pub srgb: bool,
    pub mips: u32,
    pub cubemap: bool,
    pub layers: u32,
    pub size_bytes: u64,
    pub role: String,
    pub supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TexturePreview {
    pub info: TextureInfo,
    pub url: Option<String>,
    pub width: u32,
    pub height: u32,
    pub mip_shown: u32,
    pub view: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TexturePreviewOptions {
    pub view: Option<String>,
    pub face: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictPreview {
    pub path: String,
    pub kind: String,
    pub a: VDataOrigin,
    pub b: VDataOrigin,
    pub identical: Option<bool>,
    pub textures: Option<(TexturePreview, TexturePreview)>,
    pub sizes_differ: bool,
    pub aspect_differs: bool,
    pub formats_differ: bool,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshTexture {
    pub slot: u32,
    pub path: String,
    pub resolved_path: Option<String>,
    pub origin: Option<VDataWinner>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPart {
    pub name: String,
    pub block: String,
    pub vertices: u32,
    pub triangles: u32,
    pub skinned: bool,
    pub positions: (u64, u64),
    pub normals: Option<(u64, u64)>,
    pub uvs: Option<(u64, u64)>,
    pub indices: (u64, u64),
    pub diffuse: Option<MeshTexture>,
    pub normal_map: Option<MeshTexture>,
    pub alpha: String,
    pub alpha_threshold: Option<u32>,
    pub double_sided: bool,
    pub effect_shader: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshSkipped {
    #[serde(rename = "type")]
    pub type_name: String,
    pub count: u32,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshInfo {
    pub format: String,
    pub bs_version: u32,
    pub blocks: u32,
    pub parts: u32,
    pub vertices: u32,
    pub triangles: u32,
    pub bounds: Option<MeshBounds>,
    pub skipped: Vec<MeshSkipped>,
    pub particles_only: bool,
    pub has_collision: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPreview {
    pub info: MeshInfo,
    pub geometry_url: Option<String>,
    pub parts: Vec<MeshPart>,
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shapes_follow_the_contract() {
        let o: VDataListOptions = serde_json::from_value(serde_json::json!({
            "offset": 200, "limit": 200, "sort": "size", "desc": true,
            "onlyConflicts": true, "modId": null, "kinds": ["texture", "mesh"],
            "extensions": [".dds"], "source": "archives"
        }))
        .unwrap();
        assert_eq!((o.offset, o.limit, o.sort, o.desc), (200, 200, Some(VDataSort::Size), Some(true)));
        assert_eq!(o.filters.only_conflicts, Some(true));
        assert_eq!(o.filters.kinds.as_deref(), Some(&[VDataFileKind::Texture, VDataFileKind::Mesh][..]));
        assert_eq!(o.filters.source, Some(VDataSource::Archives));
        let s: VDataSearchOptions = serde_json::from_value(serde_json::json!({"under": "textures", "limit": 50})).unwrap();
        assert_eq!((s.under.as_deref(), s.limit), (Some("textures"), 50));
        let t: TexturePreviewOptions = serde_json::from_value(serde_json::json!({"view": "relief"})).unwrap();
        assert_eq!(t.view.as_deref(), Some("relief"));

        let origin = VDataOrigin {
            kind: VDataOriginKind::Archive,
            mod_id: Some(3),
            name: "Mod".into(),
            archive: Some("Mod.bsa".into()),
            r#ref: "1.a0.2".into(),
            loaded_by: Some("Mod.esp".into()),
            size_bytes: 10,
            packed: true,
            modified: None,
            wins: false,
            same_as_winner: None,
        };
        let v = serde_json::to_value(&origin).unwrap();
        for k in ["kind", "modId", "name", "archive", "ref", "loadedBy", "sizeBytes", "packed", "modified", "wins", "sameAsWinner"] {
            assert!(v.get(k).is_some(), "{k} missing in {v}");
        }
        assert_eq!(v["kind"], "archive");
        assert_eq!(serde_json::to_value(VDataConflict::OverArchive).unwrap(), "over-archive");
        let st = VDataStatus::building(7, "P");
        let v = serde_json::to_value(&st).unwrap();
        assert_eq!(v["archiveLayer"], "building");
        assert_eq!(v["archives"]["notLoaded"], serde_json::json!([]));
        assert!(v.get("missingInIni").is_none() && v["archives"].get("missingInIni").is_some());
        let sk = serde_json::to_value(MeshSkipped { type_name: "X".into(), count: 1, reason: "r".into() }).unwrap();
        assert_eq!(sk["type"], "X");
        let part = MeshPart {
            name: String::new(),
            block: "BSTriShape".into(),
            vertices: 3,
            triangles: 1,
            skinned: false,
            positions: (0, 36),
            normals: None,
            uvs: Some((36, 24)),
            indices: (60, 12),
            diffuse: None,
            normal_map: None,
            alpha: "opaque".into(),
            alpha_threshold: None,
            double_sided: false,
            effect_shader: false,
        };
        let v = serde_json::to_value(&part).unwrap();
        assert_eq!(v["positions"], serde_json::json!([0, 36]));
        assert!(v.get("normalMap").is_some() && v.get("alphaThreshold").is_some());
    }
}
