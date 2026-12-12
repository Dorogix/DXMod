import type { DxApi } from "./contract";
import { mock } from "./mock";
import { tauri } from "./tauri";

/** Inside the Tauri window we talk to the Rust core; in a plain browser (`npm run dev`) we use mock data. */
const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const api: DxApi = inTauri ? tauri : mock;
export const apiMode: "core" | "mock" = inTauri ? "core" : "mock";
/** Demo badges («демо», «Mock · …», dev controls) — hidden in the demo when the URL has `?shots`
 *  (publication screenshots, publish\screenshots). Never in the real window. */
export const demoMarks: boolean = apiMode === "mock" && !(typeof window !== "undefined" && new URLSearchParams(window.location.search).has("shots"));

export async function openExternal(url: string) {
  const parsed = new URL(url);
  if (!["https:", "http:"].includes(parsed.protocol)) throw new Error("Поддерживаются ссылки HTTP и HTTPS");
  if (inTauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(parsed.href);
  } else window.open(parsed.href, "_blank", "noopener,noreferrer");
}

/** Opens a concrete preflight file or a mod folder supplied by the core. */
export async function openLocalPath(path: string) {
  if (!inTauri) return 'demo' as const;
  const { openPath, revealItemInDir } = await import('@tauri-apps/plugin-opener');
  try { await openPath(path); return 'opened' as const; }
  catch (error) {
    // The running desktop capability permits reveal, but not open_path yet.
    if (!/not allowed|not permitted|forbidden|denied|permission|not in.*scope|no.*associated/i.test(String(error))) throw error;
    await revealItemInDir(path);
    return 'revealed' as const;
  }
}
