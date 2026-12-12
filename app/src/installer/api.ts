import type { SetupApi } from "./contract";
import { setupMock } from "./mock";
import { setupTauri } from "./tauri";

/** Inside DXMod-Setup.exe we talk to the installer core; in a plain browser — the demo. */
const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const setup: SetupApi = inTauri ? setupTauri : setupMock;
export const setupMode: "core" | "mock" = inTauri ? "core" : "mock";
