import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { SetupApi, SetupProgress } from "./contract";

// The installer core (`installer\` crate): commands in snake_case, the progress event «setup-progress».

export const setupTauri: SetupApi = {
  getInfo: () => invoke("setup_info"),
  checkDir: dir => invoke("setup_check_dir", { dir }),
  pickDir: start => invoke("setup_pick_dir", { start }),
  install: opts => invoke("setup_install", { opts }),
  onProgress(cb) {
    let off: (() => void) | null = null;
    let stopped = false;
    void listen<SetupProgress>("setup-progress", e => cb(e.payload)).then(un => { if (stopped) un(); else off = un; });
    return () => { stopped = true; off?.(); };
  },
  cancel: () => invoke("setup_cancel"),
  launch: () => invoke("setup_launch"),
  openFolder: dir => invoke("setup_open_folder", { dir }),
  uninstall: opts => invoke("setup_uninstall", { opts }),
  window: {
    minimize: () => getCurrentWindow().minimize(),
    close: () => getCurrentWindow().close(),
  },
};
