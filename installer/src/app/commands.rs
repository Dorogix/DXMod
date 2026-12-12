//! The Tauri commands of the window (`app\src\installer\tauri.ts`) and the state behind them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use dxmod_setup::check::{self, CheckCtx, RealProbe};
use dxmod_setup::env::SetupEnv;
use dxmod_setup::install::{self, Hooks, Job, Outcome, payload_exe_names, payload_own_files};
use dxmod_setup::model::{
    DirCheck, InstallOptions, SetupInfo, SetupMode, SetupProgress, UninstallOptions, UninstallResult,
};
use dxmod_setup::payload::{MAIN_EXE, Payload};
use dxmod_setup::setup;
use dxmod_setup::uninstall::{self, SelfDelete};

/// The progress event of the window.
pub const EV_PROGRESS: &str = "setup-progress";

/// Everything a run of the setup keeps.
pub struct SetupState {
    pub env: SetupEnv,
    pub args: Vec<String>,
    /// Read and verified at start (a damaged payload never gets this far).
    pub payload: Option<Arc<Payload>>,
    /// The cancel switch of the install in progress.
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// Installs / removals in progress (exit waits for them).
    busy: Arc<AtomicUsize>,
    /// The folder of the last finished install (for `setup_launch`).
    last_dir: Mutex<Option<PathBuf>>,
    /// The running uninstaller, deleted after exit.
    self_delete: Mutex<Option<SelfDelete>>,
    /// The setup's own window cache, removed after exit (`None`: kept, e.g. in a sandbox).
    pub temp_webview: Option<PathBuf>,
}

impl SetupState {
    pub fn new(env: SetupEnv, args: Vec<String>, payload: Option<Payload>, temp_webview: Option<PathBuf>) -> Self {
        SetupState {
            env,
            args,
            payload: payload.map(Arc::new),
            cancel: Mutex::new(None),
            busy: Arc::new(AtomicUsize::new(0)),
            last_dir: Mutex::new(None),
            self_delete: Mutex::new(None),
            temp_webview,
        }
    }

    fn info(&self) -> SetupInfo {
        setup::info(&self.env, &self.args, self.payload.as_deref())
    }

    /// Work in progress: the exit has to wait (and cancels an install).
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0
    }

    /// Asks the install in progress to stop.
    pub fn cancel_all(&self) {
        if let Some(c) = self.cancel.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.store(true, Ordering::SeqCst);
        }
    }

    pub fn busy_counter(&self) -> Arc<AtomicUsize> {
        self.busy.clone()
    }

    /// What to clean after the process exits: the uninstaller, the window cache.
    pub fn cleanup_script(&self) -> Option<String> {
        let sd = self.self_delete.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let files: Vec<PathBuf> = sd.iter().map(|s| s.exe.clone()).collect();
        let trees: Vec<PathBuf> = self.temp_webview.iter().cloned().collect();
        let dirs: Vec<PathBuf> = sd.iter().map(|s| s.dir.clone()).collect();
        uninstall::cleanup_script(&files, &trees, &dirs)
    }

    fn update_dir(&self, info: &SetupInfo) -> Option<String> {
        (info.mode == SetupMode::Update).then(|| info.installed.as_ref().map(|i| i.dir.clone())).flatten()
    }
}

/// Decrements the busy counter when dropped.
struct BusyGuard(Arc<AtomicUsize>);
impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
fn busy(state: &SetupState) -> BusyGuard {
    state.busy.fetch_add(1, Ordering::SeqCst);
    BusyGuard(state.busy.clone())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("Внутренняя ошибка установщика: {e}"))
}

#[tauri::command]
pub async fn setup_info(app: AppHandle) -> Result<SetupInfo, String> {
    blocking(move || app.state::<SetupState>().info()).await
}

#[tauri::command]
pub async fn setup_check_dir(app: AppHandle, dir: String) -> Result<DirCheck, String> {
    blocking(move || {
        let state = app.state::<SetupState>();
        let info = state.info();
        let update_dir = state.update_dir(&info);
        let (exe_names, own_files) = match &state.payload {
            Some(p) => (payload_exe_names(p), payload_own_files(p)),
            None => (vec![MAIN_EXE.to_string()], install::own_files([MAIN_EXE].into_iter())),
        };
        let ctx = CheckCtx {
            need_bytes: info.payload_bytes + check::DATA_MARGIN,
            update_dir: update_dir.as_deref(),
            installed_version: info.installed.as_ref().map(|i| i.version.as_str()),
            exe_names,
            own_files,
            probe: &RealProbe,
        };
        check::check_dir(&dir, &ctx)
    })
    .await
}

#[tauri::command]
pub async fn setup_pick_dir(app: AppHandle, start: String) -> Result<Option<String>, String> {
    blocking(move || {
        let mut dialog = app.dialog().file().set_title("Куда установить DXMod");
        // Start in the nearest existing folder of what is typed.
        if let Ok(norm) = dxmod_setup::paths::normalize_dir(&start)
            && let Some(existing) = dxmod_setup::paths::nearest_existing(Path::new(&norm))
        {
            dialog = dialog.set_directory(existing);
        }
        if let Some(w) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&w);
        }
        dialog.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

#[tauri::command]
pub fn setup_install(app: AppHandle, state: State<'_, SetupState>, opts: InstallOptions) -> Result<(), String> {
    let Some(payload) = state.payload.clone() else {
        return Err("В этом файле нет программы DXMod — установить нечего.".into());
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let guard = {
        let mut slot = state.cancel.lock().unwrap_or_else(|e| e.into_inner());
        if state.is_busy() {
            return Err("Установка уже идёт.".into());
        }
        *slot = Some(cancel.clone());
        busy(&state)
    };
    let handle = app.clone();
    std::thread::Builder::new()
        .name("dxmod-setup-install".into())
        .spawn(move || {
            let _guard = guard;
            let state = handle.state::<SetupState>();
            let info = state.info();
            let update_dir = state.update_dir(&info);
            let hooks = Hooks::default();
            let job = Job {
                payload: &payload,
                env: &state.env,
                opts: &opts,
                update_dir: update_dir.as_deref(),
                probe: &RealProbe,
                cancel: &cancel,
                hooks: &hooks,
            };
            let mut emit = |p: SetupProgress| {
                let _ = handle.emit(EV_PROGRESS, p);
            };
            if let Outcome::Done(dir) = install::install(&job, &mut emit) {
                *state.last_dir.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
            }
            *state.cancel.lock().unwrap_or_else(|e| e.into_inner()) = None;
        })
        .map(|_| ())
        .map_err(|e| format!("Не удалось начать установку: {e}"))
}

#[tauri::command]
pub fn setup_cancel(state: State<'_, SetupState>) {
    state.cancel_all();
}

#[tauri::command]
pub fn setup_launch(state: State<'_, SetupState>) -> Result<(), String> {
    let dir = state
        .last_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .or_else(|| state.info().installed.map(|i| PathBuf::from(i.dir)))
        .ok_or("DXMod ещё не установлен.")?;
    let exe = dir.join(MAIN_EXE);
    if !exe.is_file() {
        return Err(format!("Не найден «{}».", exe.display()));
    }
    dxmod_setup::system::spawn_detached(&exe, &dir)
        .map(|_| ())
        .map_err(|e| format!("DXMod не запустился: {e}"))
}

#[tauri::command]
pub fn setup_open_folder(dir: String) -> Result<(), String> {
    let path = PathBuf::from(dir.trim());
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!("Папки «{}» нет.", path.display()));
    }
    dxmod_setup::system::open_in_explorer(&path).map_err(|e| format!("Проводник не открылся: {e}"))
}

#[tauri::command]
pub async fn setup_uninstall(app: AppHandle, opts: UninstallOptions) -> Result<UninstallResult, String> {
    blocking(move || {
        let state = app.state::<SetupState>();
        let _guard = busy(&state);
        let info = state.info();
        let installed = info.installed.ok_or("DXMod не найден — удалять нечего.")?;
        let removal = uninstall::uninstall(Path::new(&installed.dir), &state.env, opts.keep_data)?;
        if let Some(sd) = removal.self_delete {
            *state.self_delete.lock().unwrap_or_else(|e| e.into_inner()) = Some(sd);
        }
        Ok(removal.result)
    })
    .await?
}
