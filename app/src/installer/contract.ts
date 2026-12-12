/**
 * DXMod-Setup.exe — the installer window (docs\notes\installer-design.md, user decisions 12.12.2026: own DoryX
 * installer, everything next to the program on D:, no signing yet). A small Tauri app with its own vite entry
 * (`app\installer.html` → `src\installer\main.tsx`); the Rust side lives in `installer\`. One exe, three modes:
 *   install   — no DXMod found in the registry: «Привет» → «Куда» → «Что ещё» → «Устанавливаем» → «Готово»;
 *   update    — DXMod found (HKCU Uninstall\DXMod): same steps, the folder is the installed one (can't be changed),
 *               `dxmod-data` (settings, window cache) is never touched;
 *   uninstall — started as «Удалить DXMod.exe» from the program folder (or from Windows «Программы»).
 * Every text the core returns is Russian. Nothing here ever touches a game build or mods.
 */

export type SetupMode = "install" | "update" | "uninstall";

export interface SetupInfo {
  mode: SetupMode;
  version: string;                  // the DXMod version this setup carries (uninstall: the installed one)
  installed: { dir: string; version: string } | null;   // found in the registry (update / uninstall)
  defaultDir: string;               // D:\Program Files\DXMod when a fixed D: exists, else %LOCALAPPDATA%\Programs\DXMod
  payloadBytes: number;             // unpacked size of the program files
  files: number;                    // how many files the setup writes
  sandbox?: string | null;          // test run (DXMOD_SETUP_SANDBOX): its folder — registry entry, shortcuts and window
                                    // cache go there instead of the real ones; the window shows «Тестовый режим». null = real
}

/** The answer to a typed or picked folder. */
export interface DirCheck {
  dir: string;                      // the normalized absolute folder (what «Установить» will use)
  ok: boolean;                      // can install here
  problem: string | null;           // Russian, why not: no write access, not enough space, a file of that name, a system
                                    // folder (Windows, Program Files of C: without rights), inside a game build / MO2 folder
  warning: string | null;           // Russian, installable but worth saying: «Папка не пустая — DXMod положит свои файлы
                                    // рядом», «Здесь уже стоит DXMod 0.1.0 — он обновится»
  drive: string;                    // "D:"
  freeBytes: number;
  needBytes: number;                // program files + a margin for dxmod-data
  running: boolean;                 // DXMod.exe from this folder is running now — «Закройте DXMod» (blocks «Установить»)
}

export interface InstallOptions {
  dir: string;
  desktopShortcut: boolean;         // default true
  startMenuShortcut: boolean;       // default true
  launchAfter: boolean;             // default true: start DXMod when done
}

export type SetupStage = "preparing" | "copying" | "shortcuts" | "registering" | "done" | "failed" | "cancelled";

export interface SetupProgress {
  stage: SetupStage;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  current: string | null;           // the file being written, relative to the folder ("usvfs\usvfs_x64.dll")
  error: string | null;             // Russian, with "failed": what went wrong; the half-done install is rolled back
}

export interface UninstallOptions {
  keepData: boolean;                // keep dxmod-data (settings, window cache): default true
}

export interface UninstallResult {
  removedFiles: number;
  keptData: boolean;
  leftovers: string[];              // files that could not be removed now (in use by another program); nothing removes them later by itself (no admin rights) — the user deletes them by hand
  nxm?: "restored" | "removed" | null;  // nxm:// links (HKCU\Software\Classes\nxm) ran this DXMod: "restored" — the handler DXMod
                                    // replaced (e.g. Vortex) is back; "removed" — there was none, DXMod's key is gone;
                                    // null — the links were not DXMod's (or are another program's now): left alone
}

export interface SetupApi {
  getInfo(): Promise<SetupInfo>;
  checkDir(dir: string): Promise<DirCheck>;
  pickDir(start: string): Promise<string | null>;        // the native folder picker; null = cancelled
  install(opts: InstallOptions): Promise<void>;          // starts; progress through onProgress until done / failed / cancelled
  onProgress(cb: (p: SetupProgress) => void): () => void; // returns unsubscribe
  cancel(): Promise<void>;                               // while copying: stops and rolls back (an update keeps the old files)
  launch(): Promise<void>;                               // start the installed DXMod (after «Готово»)
  openFolder(dir: string): Promise<void>;
  uninstall(opts: UninstallOptions): Promise<UninstallResult>;
  window: { minimize(): Promise<void>; close(): Promise<void> };   // frameless window; drag via data-tauri-drag-region
}
