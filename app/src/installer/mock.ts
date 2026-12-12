import type { DirCheck, InstallOptions, SetupApi, SetupInfo, SetupProgress, UninstallOptions, UninstallResult } from "./contract";

// Demo of the installer window in a plain browser (`npx vite --config vite.installer.config.ts`).
// URL switches: ?mode=update | ?mode=uninstall; ?fail=1 makes the install fail at 60 %; folders containing
// "TRUEAE" are «inside a game build», "C:\Windows" is a system folder, "Z:" has no space.

const MB = 1024 * 1024;
const params = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : new URLSearchParams();
const mode = (params.get("mode") as SetupInfo["mode"]) || "install";
const FILES = [
  "DXMod.exe", "doryx-launch.exe", "doryx-unrar.exe", "usvfs\\usvfs_x64.dll", "usvfs\\usvfs_x86.dll",
  "usvfs\\usvfs_proxy_x64.exe", "usvfs\\usvfs_proxy_x86.exe", "LICENSE", "THIRD-PARTY.txt", "Удалить DXMod.exe",
];
const SIZES = [41 * MB, 1.2 * MB, 0.9 * MB, 1.8 * MB, 1.5 * MB, 1.0 * MB, 0.9 * MB, 0.04 * MB, 0.3 * MB, 11 * MB];
const TOTAL = SIZES.reduce((a, b) => a + b, 0);
const listeners = new Set<(p: SetupProgress) => void>();
let timer: ReturnType<typeof setTimeout> | null = null;
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
const emit = (p: SetupProgress) => listeners.forEach(cb => cb(p));

const info: SetupInfo = {
  mode,
  version: "0.1.0",
  installed: mode === "install" ? null : { dir: "D:\\Program Files\\DXMod", version: mode === "update" ? "0.0.9" : "0.1.0" },
  defaultDir: "D:\\Program Files\\DXMod",
  payloadBytes: TOTAL,
  files: FILES.length,
  sandbox: params.get("sandbox") ? "D:\\DORYX-ModManager\\target-work\\setup-try" : null,
};

export const setupMock: SetupApi = {
  async getInfo() { await wait(250); return info; },

  async checkDir(dir: string): Promise<DirCheck> {
    await wait(180);
    const d = dir.trim().replace(/\//g, "\\").replace(/\\+$/, "") || info.defaultDir;
    const drive = /^[A-Za-z]:/.test(d) ? d.slice(0, 2).toUpperCase() : "D:";
    const base: DirCheck = { dir: d, ok: true, problem: null, warning: null, drive, freeBytes: 327 * 1024 * MB, needBytes: TOTAL + 200 * MB, running: false };
    if (/^c:\\windows/i.test(d)) return { ...base, ok: false, problem: "Это системная папка Windows — выберите другую." };
    if (/trueae/i.test(d)) return { ...base, ok: false, problem: "Эта папка внутри сборки игры — DXMod ставится отдельно от сборок." };
    if (drive === "Z:") return { ...base, ok: false, freeBytes: 20 * MB, problem: "На диске Z: не хватает места: нужно 60 МБ, свободно 20 МБ." };
    if (/games/i.test(d)) return { ...base, warning: "Папка не пустая — DXMod положит свои файлы рядом." };
    if (info.installed && d.toLowerCase() === info.installed.dir.toLowerCase()) return { ...base, warning: `Здесь уже стоит DXMod ${info.installed.version} — он обновится, настройки останутся.` };
    return base;
  },

  async pickDir(start: string) { await wait(300); return start.replace(/DXMod$/i, "Games\\DXMod"); },

  async install(opts: InstallOptions) {
    const fail = params.get("fail") === "1";
    let i = 0, bytes = 0;
    emit({ stage: "preparing", filesDone: 0, filesTotal: FILES.length, bytesDone: 0, bytesTotal: TOTAL, current: null, error: null });
    const step = () => {
      if (fail && i === 6) {
        emit({ stage: "failed", filesDone: i, filesTotal: FILES.length, bytesDone: bytes, bytesTotal: TOTAL, current: FILES[i], error: `Не удалось записать «${FILES[i]}»: файл занят другой программой. Установка отменена, папка возвращена как была.` });
        return;
      }
      if (i < FILES.length) {
        bytes += SIZES[i];
        emit({ stage: "copying", filesDone: i + 1, filesTotal: FILES.length, bytesDone: bytes, bytesTotal: TOTAL, current: FILES[i], error: null });
        i += 1; timer = setTimeout(step, 320); return;
      }
      emit({ stage: "shortcuts", filesDone: i, filesTotal: FILES.length, bytesDone: TOTAL, bytesTotal: TOTAL, current: opts.desktopShortcut || opts.startMenuShortcut ? "Ярлыки" : null, error: null });
      timer = setTimeout(() => {
        emit({ stage: "registering", filesDone: i, filesTotal: FILES.length, bytesDone: TOTAL, bytesTotal: TOTAL, current: null, error: null });
        timer = setTimeout(() => emit({ stage: "done", filesDone: i, filesTotal: FILES.length, bytesDone: TOTAL, bytesTotal: TOTAL, current: null, error: null }), 400);
      }, 400);
    };
    timer = setTimeout(step, 500);
  },

  onProgress(cb) { listeners.add(cb); return () => { listeners.delete(cb); }; },

  async cancel() {
    if (timer) clearTimeout(timer);
    emit({ stage: "cancelled", filesDone: 0, filesTotal: FILES.length, bytesDone: 0, bytesTotal: TOTAL, current: null, error: null });
  },

  async launch() { await wait(200); },
  async openFolder() { await wait(100); },

  async uninstall(opts: UninstallOptions): Promise<UninstallResult> {
    await wait(1400);
    return { removedFiles: FILES.length, keptData: opts.keepData, leftovers: [], nxm: "restored" };
  },

  window: { async minimize() {}, async close() { window.close(); } },
};
