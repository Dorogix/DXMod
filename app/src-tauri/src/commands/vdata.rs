//! «Конфликты наглядно» / «Виртуальный Data»: `getVDataStatus`, `listVData`, `searchVData`,
//! `getFileOrigins`, `compareOrigins`, `getTexturePreview`, `getConflictPreview`,
//! `getMeshPreview`, `revealVDataFile` (event `vdata`, see [`crate::vdata`]); the `dxpreview`
//! protocol handler.

use std::sync::Arc;

use tauri::{Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};

use super::blocking;
use crate::error::AppResult;
use crate::state::Core;
use crate::vdata::model::*;

/// A preview size from the UI (a CSS size times the pixel ratio may be fractional).
fn px(size: f64) -> u32 {
    if size.is_finite() { size.round().clamp(1.0, 65_536.0) as u32 } else { 1024 }
}

#[tauri::command]
pub async fn get_vdata_status(core: State<'_, Arc<Core>>) -> AppResult<VDataStatus> {
    blocking(&core, |c| c.get_vdata_status()).await
}

/// One page of one folder (`""` = the Data root, `<root>` = «Корень игры (Root)»).
#[tauri::command]
pub async fn list_vdata(core: State<'_, Arc<Core>>, path: String, opts: Option<VDataListOptions>) -> AppResult<VDataPage> {
    blocking(&core, move |c| c.list_vdata(&path, &opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn search_vdata(
    core: State<'_, Arc<Core>>,
    query: String,
    opts: Option<VDataSearchOptions>,
) -> AppResult<VDataSearchResult> {
    blocking(&core, move |c| c.search_vdata(&query, &opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_file_origins(core: State<'_, Arc<Core>>, path: String) -> AppResult<FileOrigins> {
    blocking(&core, move |c| c.get_file_origins(&path)).await
}

/// Byte-compares every overridden copy with the winner; a new call cancels the previous one.
#[tauri::command]
pub async fn compare_origins(core: State<'_, Arc<Core>>, path: String) -> AppResult<FileOrigins> {
    blocking(&core, move |c| c.compare_origins(&path)).await
}

#[tauri::command]
pub async fn get_texture_preview(
    core: State<'_, Arc<Core>>,
    path: String,
    origin: String,
    size: f64,
    opts: Option<TexturePreviewOptions>,
) -> AppResult<TexturePreview> {
    let size = px(size);
    blocking(&core, move |c| c.get_texture_preview(&path, &origin, size, &opts.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_conflict_preview(
    core: State<'_, Arc<Core>>,
    path: String,
    a: Option<String>,
    b: Option<String>,
    size: f64,
) -> AppResult<ConflictPreview> {
    let size = px(size);
    blocking(&core, move |c| c.get_conflict_preview(&path, a.as_deref(), b.as_deref(), size)).await
}

#[tauri::command]
pub async fn get_mesh_preview(core: State<'_, Arc<Core>>, path: String, origin: String) -> AppResult<MeshPreview> {
    blocking(&core, move |c| c.get_mesh_preview(&path, &origin)).await
}

#[tauri::command]
pub async fn reveal_vdata_file(core: State<'_, Arc<Core>>, path: String, origin: String) -> AppResult<()> {
    blocking(&core, move |c| c.reveal_vdata_file(&path, &origin)).await
}

/// Turns a core answer into an HTTP response with the CORS headers.
pub fn http_response(r: crate::vdata::preview::ProtoResponse) -> tauri::http::Response<Vec<u8>> {
    let mut b = tauri::http::Response::builder().status(r.status);
    for (k, v) in r.headers() {
        b = b.header(k, v);
    }
    b.body(r.body).unwrap_or_else(|_| {
        let mut resp = tauri::http::Response::new(Vec::new());
        *resp.status_mut() = tauri::http::StatusCode::INTERNAL_SERVER_ERROR;
        resp
    })
}

/// The `dxpreview` protocol (`http://dxpreview.localhost/t/<token>.png` on Windows): answered
/// on the blocking pool, never on the UI thread.
pub fn protocol<R: Runtime>(ctx: UriSchemeContext<'_, R>, req: tauri::http::Request<Vec<u8>>, responder: UriSchemeResponder) {
    let core = ctx.app_handle().try_state::<Arc<Core>>().map(|s| s.inner().clone());
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let r = match core {
            Some(c) => c.vdata_serve(&method, &path),
            None => crate::vdata::preview::ProtoResponse::text(503, "DXMod is starting"),
        };
        responder.respond(http_response(r));
    });
}
