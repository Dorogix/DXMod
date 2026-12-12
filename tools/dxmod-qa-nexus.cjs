// End-to-end QA of Nexus downloads: the real DXMod window (real Rust core) over CDP, on the TEMP
// instance of tools/dxmod-e2e-fixture.cjs, against the LOCAL mock of tools/dxmod-nexus-mock.cjs
// (DXMOD_NEXUS_API_BASE). The key is the mock's FAKE key, stored under the test credential target
// DXMOD_NEXUS_KEY_TARGET (never DXMod/NexusApiKey) and removed at the end. No real Nexus, no real key.
// Usage: node tools/dxmod-qa-nexus.cjs <cdp port> <screenshot dir> <mock base> <exe> <data dir> <wv2 dir> <key target>
// Prints one "CHECK ok|FAIL <name> <detail>" line per assertion and the console errors at the end.
// Never clicks «Где взять ключ», «Открыть страницу на Nexus», «Скачать через сайт» or «Открыть на Nexus»
// (they open the real site in the browser). The nxm handler is switched on and off through the
// command only after checking that this QA copy (DXMOD_DATA_DIR) works on its own registry root
// HKCU\Software\DXModTest\data-<hash>; the real HKCU\Software\Classes\nxm is only read
// (`reg query`) and must be byte-for-byte the same at the end.
// DXMOD_QA_ROOT: the folder of tools/dxmod-e2e-fixture.cjs (default target-nexus2\e2e).
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const fs = require("fs");
const path = require("path");
const { spawn, execFileSync } = require("child_process");

const [port, out, mockBase, exe, dataDir, wv2Dir, keyTarget] = process.argv.slice(2);
const QA_ROOT = process.env.DXMOD_QA_ROOT || "D:\\DORYX-ModManager\\target-nexus2\\e2e";
const INST = path.join(QA_ROOT, "instance");
const DL = path.join(INST, "downloads");
const KEY = "e2e-fake-key-NOT-REAL-0001";
const ALREADY_TEXT = (name) => `Этот файл уже скачан: «${name}». Удалите его из загрузок, чтобы скачать заново.`;
/** The real nxm handler key as `reg query` prints it (read only). */
const realNxm = () => {
  try {
    return execFileSync("reg", ["query", "HKCU\\Software\\Classes\\nxm", "/s"], { encoding: "utf8" }).trim();
  } catch {
    return "(none)";
  }
};
const testRootExists = () => {
  try {
    execFileSync("reg", ["query", "HKCU\\Software\\DXModTest"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
};
const PREMIUM_TEXT =
  "Скачивание прямо из DXMod доступно только с Nexus Premium. Откройте страницу мода и нажмите «Mod Manager Download» — DXMod поймает ссылку.";
const link = (fid, extra = {}) =>
  `nxm://skyrimspecialedition/mods/266/files/${fid}?key=${extra.key || "e2e-nxm-key"}&expires=${extra.expires || Math.floor(Date.now() / 1000) + 3600}&user_id=${extra.user || 4242}`;

let page;
const errors = [];
let failures = 0;
fs.mkdirSync(out, { recursive: true });

function check(name, ok, detail = "") {
  if (!ok) failures++;
  console.log(`CHECK ${ok ? "ok  " : "FAIL"} ${name}${detail ? " :: " + (typeof detail === "string" ? detail : JSON.stringify(detail)) : ""}`);
  return ok;
}
const shot = (n) => page.screenshot({ path: path.join(out, `${n}.png`) });
const sleep = (ms) => page.waitForTimeout(ms);
const invoke = (cmd, args) => page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [cmd, args || {}]);
const invokeError = (cmd, args) =>
  page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a).then(() => null, (e) => String(e && e.message ? e.message : e)), [cmd, args || {}]);
const mock = async (q) => (await fetch(`${mockBase}/__mock/set?${q}`)).json();
const mockLog = async () => (await fetch(`${mockBase}/__mock/log`)).json();
const jobs = () => invoke("list_download_jobs");
const job = async (id) => (await jobs()).find((j) => j.id === id);
const exists = (p) => fs.existsSync(p);
const size = (p) => (exists(p) ? fs.statSync(p).size : -1);
/** Credential target names of DXMod (names only; cmdkey never prints secrets). */
const allDxmodTargets = () =>
  execFileSync("cmdkey", ["/list"], { encoding: "utf8" })
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => /target=/i.test(l) && /DXMod/i.test(l));
/** Only this run's TEST target (the owner's own `DXMod/NexusApiKey` may exist and is never
 * touched or printed; it is only compared by name before and after). */
const dxmodTargets = () => allDxmodTargets().filter((l) => l.includes(keyTarget));
const otherTargets = () => allDxmodTargets().filter((l) => !l.includes(keyTarget)).join("\n");
let othersAtStart = null;

async function gotoTab(name) {
  if (name === "Настройки") await page.locator("button.settings-trigger").click();
  else await page.locator(`nav.workspace-tabs button[aria-label="${name}"]`).click();
  await sleep(900);
}
async function waitJob(id, pred, what, timeout = 60000) {
  const start = Date.now();
  for (;;) {
    const j = await job(id);
    if (j && pred(j)) return j;
    if (Date.now() - start > timeout) throw new Error(`timeout waiting for ${what}: ${JSON.stringify(j)}`);
    await sleep(100);
  }
}
const jobRow = (id) => page.locator(`article.nexus-job[data-job-id="${id}"]`);
async function waitRowState(id, state, timeout = 60000) {
  await page.waitForSelector(`article.nexus-job[data-job-id="${id}"][data-state="${state}"]`, { timeout });
}
const nexusCard = () => page.locator("section.nexus-settings");
const dialog = () => page.locator(".installer-modal");
async function waitIdle(timeout = 60000) {
  await page.waitForFunction(
    () => {
      const s = document.querySelector(".installer-modal .installer-scroll");
      return s && s.getAttribute("aria-busy") === "false";
    },
    null,
    { timeout },
  );
  await sleep(400);
}
const text = async (loc) => ((await loc.count()) ? (await loc.first().innerText()).trim() : null);

// ------------------------------------------------------------------------------ flows

async function settingsConnect() {
  await gotoTab("Настройки");
  const card = nexusCard();
  await card.scrollIntoViewIfNeeded();
  await sleep(500);
  check("settings: not connected at start", /Не подключён/.test(await card.innerText()));
  await shot("01-settings-not-connected");
  // A wrong key: refused with the 401 text, nothing stored.
  await card.locator('input[aria-label="Личный API-ключ Nexus"]').fill("wrong-fake-key-0000");
  await card.locator("button", { hasText: "Подключить" }).click();
  await page.waitForSelector("section.nexus-settings .nexus-error", { timeout: 15000 });
  const err = await text(card.locator(".nexus-error"));
  check("settings: wrong key refused (401)", /401/.test(err) && !err.includes("wrong-fake-key-0000"), err);
  check("credential: nothing stored for a wrong key", dxmodTargets().length === 0, dxmodTargets());
  check("credential: other DXMod targets untouched", otherTargets() === othersAtStart);
  await shot("02-settings-wrong-key");
  // The mock's fake key.
  await card.locator('input[aria-label="Личный API-ключ Nexus"]').fill(KEY);
  await card.locator("button", { hasText: "Подключить" }).click();
  await page.waitForSelector("section.nexus-settings .nexus-account-name", { timeout: 15000 });
  const acc = await text(card.locator(".nexus-account"));
  check("settings: connected as MockUser (Free)", /MockUser/.test(acc) && /Free/.test(acc), acc);
  const targets = dxmodTargets();
  check(
    "credential: stored under the TEST target only",
    targets.some((t) => t.includes(keyTarget)) && otherTargets() === othersAtStart,
    targets,
  );
  const handler = await invoke("get_nxm_handler");
  const real = realNxm();
  check("nxm handler: the real key is Vortex's (read with reg query)", /Vortex\.exe/i.test(real), real.split(/\r?\n/).slice(0, 6).join(" | "));
  check(
    "nxm handler: this QA copy reads its own test root, not the real key",
    !handler.registered && handler.currentCommand === null && handler.machineCommand === null,
    handler,
  );
  check("nxm handler: extra contract fields present", "overrideWarning" in handler && "machineCommand" in handler && "userChoiceProgId" in handler, Object.keys(handler));
  // Switch on and off: only the test root may change (guarded: never when the copy sees Vortex).
  if (!/Vortex/i.test(handler.currentCommand || "") && handler.currentCommand === null) {
    const on = await invoke("set_nxm_handler", { enabled: true });
    check("nxm handler: on in the QA copy (its test root)", on.registered && on.currentCommand === on.dxmodCommand, on);
    check("nxm handler: the real key is unchanged after «on»", realNxm() === real);
    const off = await invoke("set_nxm_handler", { enabled: false });
    check("nxm handler: off again in the QA copy", !off.registered && off.currentCommand === null, off);
    check("nxm handler: the real key is unchanged after «off»", realNxm() === real);
  } else {
    check("nxm handler: switch skipped, the copy did not read its test root", false, handler.currentCommand);
  }
  await shot("03-settings-connected-free");
}

async function nxmDownloadAndInstall() {
  await mock("delay=25&chunk=65536");
  await gotoTab("Загрузки");
  const j = await invoke("start_nxm_download", { url: link(1000) });
  check("nxm: job queued", j.state === "queued" && j.modId === 266 && j.fileId === 1000 && j.source === "nxm", j);
  await waitRowState(j.id, "downloading", 20000);
  await waitJob(j.id, (x) => x.doneBytes > 1024 * 1024, "1 MB");
  await sleep(300);
  const row = jobRow(j.id);
  const progressText = await row.locator('[role="progressbar"]').getAttribute("aria-valuetext");
  check("nxm: progress shown", /из/.test(progressText || ""), progressText);
  const tasks = await invoke("current_tasks");
  check("tasks: one summary task while downloading", tasks.filter((t) => t.id === "downloads").length === 1, tasks.map((t) => `${t.id}:${t.title}`));
  await shot("04-nxm-downloading");
  const done = await waitJob(j.id, (x) => x.state === "done", "done");
  await waitRowState(j.id, "done");
  const archive = path.join(DL, "Mock Roads-266-1-1.zip");
  check("nxm: done, file in downloads", done.path === archive && exists(archive) && !exists(archive + ".unfinished"), done);
  check("nxm: version and mod name", done.version === "1.1" && done.modName === "Mock Roads", done);
  // The same file again: refused with the Russian text, no second job, no `1_` copy.
  const jobsBefore = (await jobs()).length;
  const dup = await invokeError("start_nxm_download", { url: link(1000) });
  check("nxm: the same file again is refused", dup === ALREADY_TEXT("Mock Roads-266-1-1.zip"), dup);
  check("nxm: no second job, no 1_ copy", (await jobs()).length === jobsBefore && !exists(path.join(DL, "1_Mock Roads-266-1-1.zip")));
  const meta = fs.readFileSync(archive + ".meta", "utf8");
  const keys = meta.split("\r\n").filter((l) => l.includes("=")).map((l) => l.split("=")[0]);
  check(
    ".meta: MO2 key order",
    JSON.stringify(keys) ===
      JSON.stringify(["gameName", "modID", "fileID", "url", "name", "description", "modName", "version", "newestVersion", "fileTime", "fileCategory", "category", "repository", "userData", "author", "uploader", "uploaderUrl", "installed", "uninstalled", "paused", "removed"]),
    keys,
  );
  check(
    ".meta: values (category = mod's Nexus category, version = file version, url = CDN)",
    meta.startsWith("[General]\r\ngameName=SkyrimSE\r\nmodID=266\r\nfileID=1000\r\n") &&
      /\r\nversion=1\.1\r\nnewestVersion=1\.2\r\nfileTime=\r\nfileCategory=1\r\ncategory=51\r\nrepository=Nexus\r\n/.test(meta) &&
      /\r\nurl="http:\/\/127\.0\.0\.1:\d+\/cdn\/266\/1000\//.test(meta) &&
      /\r\nname=Mock Roads\r\n/.test(meta) &&
      meta.includes("userData=@Variant(\\0\\0\\0\\b\\0\\0\\0\\0)"),
    meta.split("\r\n").slice(0, 16).join(" | "),
  );
  await sleep(1200);
  const listed = await page.locator(`article.download-row[data-archive="Mock Roads-266-1-1.zip"]`).count();
  check("downloads list: archive appears", listed === 1);
  const saved = fs.readFileSync(path.join(dataDir, "nexus", "downloads.json"), "utf8");
  check("downloads.json: no keys, no CDN URLs", !saved.includes(KEY) && !saved.includes("e2e-nxm-key") && !saved.includes("mock-cdn-token") && !saved.includes("/cdn/"));
  await shot("05-nxm-done");
  // «Установить» from the job row.
  await row.locator("button", { hasText: "Установить" }).click();
  await dialog().waitFor({ timeout: 10000 });
  await waitIdle();
  const name = await dialog().locator(".install-name input").inputValue().catch(() => null);
  const meta2 = await text(dialog().locator(".archive-meta"));
  check("install: dialog for the downloaded archive", /Mock Roads/.test(name || "") || /Mock Roads/.test(meta2 || ""), { name, meta2 });
  await shot("06-install-dialog");
  await dialog().locator(".installer-footer button", { hasText: "Установить" }).first().click();
  await page.waitForFunction(() => document.querySelector(".installer-modal .install-success") || document.querySelector(".installer-modal .install-error"), null, { timeout: 120000 });
  await sleep(600);
  const ok = await text(dialog().locator(".install-success"));
  const bad = await text(dialog().locator(".install-error"));
  check("install: success", !!ok && !bad, bad || ok);
  await shot("07-installed");
  const modDir = path.join(INST, "mods", name || "Mock Roads");
  check("install: mod folder with the plugin", exists(path.join(modDir, "MockRoads.esp")), modDir);
  const metaIni = exists(path.join(modDir, "meta.ini")) ? fs.readFileSync(path.join(modDir, "meta.ini"), "utf8") : "";
  check("install: meta.ini has the Nexus id and archive", /modid=266/.test(metaIni) && /installationFile=Mock Roads-266-1-1\.zip/.test(metaIni), metaIni.split("\r\n").slice(0, 8).join(" | "));
  check(".meta: installed=true after install", /\r\ninstalled=true\r\n/.test(fs.readFileSync(archive + ".meta", "utf8")));
  const installedJob = await job(j.id);
  check(
    "download job: installed after the install (DownloadJob.installed)",
    done.installed === false && installedJob && installedJob.installed === true,
    { before: done.installed, after: installedJob && installedJob.installed },
  );
  const close = dialog().locator(".installer-footer button", { hasText: /Закрыть|Готово|Отмена/ });
  if (await close.count()) await close.first().click();
  await dialog().waitFor({ state: "detached", timeout: 10000 }).catch(() => {});
  await sleep(500);
  return name || "Mock Roads";
}

async function pauseResume() {
  await mock("delay=40&chunk=65536");
  await gotoTab("Загрузки");
  const j = await invoke("start_nxm_download", { url: link(1001) });
  await waitRowState(j.id, "downloading", 20000);
  await waitJob(j.id, (x) => x.doneBytes > 1024 * 1024, "1 MB");
  const row = jobRow(j.id);
  await row.locator('button[aria-label^="Приостановить"]').click();
  await waitRowState(j.id, "paused", 15000);
  await sleep(800);
  const partial = path.join(DL, "Mock Roads Extra-266-1-1.zip.unfinished");
  const s1 = size(partial);
  await sleep(1200);
  const s2 = size(partial);
  const pj = await job(j.id);
  check("pause: paused, partial kept and not growing", pj.state === "paused" && s1 > 0 && s1 === s2 && pj.doneBytes === s1, { s1, s2, done: pj.doneBytes });
  await shot("08-paused");
  await mock("delay=10&chunk=65536");
  await row.locator("button", { hasText: "Продолжить" }).click();
  await waitJob(j.id, (x) => x.state === "done", "done after resume", 90000);
  await waitRowState(j.id, "done");
  const ranges = (await mockLog()).filter((r) => r.path.startsWith("/cdn/266/1001/")).map((r) => r.range);
  check("resume: continued with an HTTP range", ranges.length === 2 && ranges[0] === null && ranges[1] === `bytes=${s1}-`, ranges);
  check("resume: final file complete", size(path.join(DL, "Mock Roads Extra-266-1-1.zip")) > 8 * 1024 * 1024 && !exists(partial));
  await shot("09-resumed-done");
}

/** An older Nexus file: the CDN path holds the archive name with spaces, Cyrillic and `+`
 * (as the real USSEP 4.3.8a link did). It downloads, pauses and resumes with a Range request;
 * the server sees the name percent-encoded once, the signed query as Nexus gave it. */
async function spacesInCdnPath() {
  await mock("delay=40&chunk=65536");
  await gotoTab("Загрузки");
  const name = "Mock Roads Старые дороги+HD-266-1-0.zip";
  const j = await invoke("start_nxm_download", { url: link(1004) });
  await waitRowState(j.id, "downloading", 20000);
  await waitJob(j.id, (x) => x.doneBytes > 256 * 1024, "256 KB");
  await jobRow(j.id).locator('button[aria-label^="Приостановить"]').click();
  await waitRowState(j.id, "paused", 15000);
  await sleep(600);
  const partial = path.join(DL, name + ".unfinished");
  const s1 = size(partial);
  await mock("delay=0");
  await jobRow(j.id).locator("button", { hasText: "Продолжить" }).click();
  const done = await waitJob(j.id, (x) => x.state === "done" || x.state === "failed", "done (spaces)", 60000);
  check("spaces: an old file with spaces and Cyrillic in the CDN path is downloaded", done.state === "done" && !done.error && exists(path.join(DL, name)) && !exists(partial), done);
  const reqs = (await mockLog()).filter((r) => r.path.startsWith("/cdn/266/1004/"));
  const encoded = "/cdn/266/1004/Mock%20Roads%20%D0%A1%D1%82%D0%B0%D1%80%D1%8B%D0%B5%20%D0%B4%D0%BE%D1%80%D0%BE%D0%B3%D0%B8+HD-266-1-0.zip";
  check(
    "spaces: the server got the name encoded once, then a Range request for the rest",
    reqs.length === 2 && reqs.every((r) => r.path === encoded && r.query === "yes") && reqs[0].range === null && reqs[1].range === `bytes=${s1}-` && reqs[1].status === 206,
    reqs,
  );
  await waitRowState(j.id, "done");
  await shot("10b-spaces-in-cdn-path");
}

async function cancel() {
  await mock("delay=40&chunk=65536");
  const j = await invoke("start_nxm_download", { url: link(1002) });
  await waitRowState(j.id, "downloading", 20000);
  await waitJob(j.id, (x) => x.doneBytes > 512 * 1024, "512 KB");
  await jobRow(j.id).locator('button[aria-label^="Отменить"]').click();
  await waitRowState(j.id, "canceled", 15000);
  await sleep(800);
  const partial = path.join(DL, "Mock Roads Big-266-1-1.zip.unfinished");
  const cj = await job(j.id);
  check("cancel: canceled, partial file removed", cj.state === "canceled" && cj.doneBytes === 0 && !exists(partial) && !exists(path.join(DL, "Mock Roads Big-266-1-1.zip")), cj);
  await shot("10-canceled");
  await mock("delay=0");
}

async function premiumOnlyAndBrowser(installedName) {
  const err = await invokeError("download_nexus_file", { modId: 266, fileId: 1000 });
  check("free account: downloadNexusFile refused with the Premium text", err === PREMIUM_TEXT, err);
  const errLink = await invokeError("start_nxm_download", { url: link(1000, { user: 7 }) });
  check("nxm: a link of another account is refused", /другим аккаунтом/.test(errLink || ""), errLink);
  const errOld = await invokeError("start_nxm_download", { url: link(1000, { expires: 100 }) });
  check("nxm: an expired link is refused", errOld === "Ссылка устарела — нажмите Mod Manager Download на сайте ещё раз", errOld);
  // Mod browser.
  await gotoTab("Загрузки");
  const browser = page.locator("section.nexus-browser");
  await browser.scrollIntoViewIfNeeded();
  await browser.locator('input[aria-label="ID мода или ссылка на nexusmods.com"]').fill("https://www.nexusmods.com/skyrimspecialedition/mods/266?tab=files");
  await browser.locator("button", { hasText: "Найти" }).click();
  await page.waitForSelector("section.nexus-browser .nexus-mod-card", { timeout: 15000 });
  await sleep(500);
  const card = await text(browser.locator(".nexus-mod-card"));
  check("browser: mod card with files and installed mark", /Mock Roads/.test(card) && card.includes(`Уже установлен как «${installedName}»`) && /Основные/.test(card) && /Дополнительные/.test(card) && /Обновления/.test(card), card.slice(0, 300));
  check("browser: free account sees «Скачать через сайт»", /Бесплатный аккаунт/.test(card) && /Скачать через сайт/.test(card));
  await browser.locator(".nexus-mod-card").scrollIntoViewIfNeeded();
  await shot("11-browser-free");
  await browser.locator('input[aria-label="ID мода или ссылка на nexusmods.com"]').fill("https://www.nexusmods.com/skyrim/mods/1");
  await browser.locator("button", { hasText: "Найти" }).click();
  await page.waitForSelector("section.nexus-browser .nexus-error", { timeout: 10000 });
  const wrong = await text(browser.locator(".nexus-error"));
  check("browser: another game's URL refused", /^Ссылка для другой игры: skyrim/.test(wrong), wrong);
  await shot("12-browser-wrong-game");
}

async function premiumDownload() {
  await mock("premium=1&delay=0");
  // Reconnect so the account is read again (cached for 5 minutes otherwise).
  await gotoTab("Настройки");
  const card = nexusCard();
  await card.scrollIntoViewIfNeeded();
  await card.locator("button", { hasText: "Отключить" }).click();
  await page.waitForSelector('section.nexus-settings input[aria-label="Личный API-ключ Nexus"]', { timeout: 15000 });
  await card.locator('input[aria-label="Личный API-ключ Nexus"]').fill(KEY);
  await card.locator("button", { hasText: "Подключить" }).click();
  await page.waitForSelector("section.nexus-settings .nexus-account-name", { timeout: 15000 });
  const acc = await text(card.locator(".nexus-account"));
  check("premium: account shows Premium", /Premium/.test(acc), acc);
  await shot("13-settings-premium");
  await gotoTab("Загрузки");
  const browser = page.locator("section.nexus-browser");
  await browser.locator('input[aria-label="ID мода или ссылка на nexusmods.com"]').fill("266");
  await browser.locator("button", { hasText: "Найти" }).click();
  await page.waitForSelector("section.nexus-browser .nexus-mod-card", { timeout: 15000 });
  await browser.locator('button[aria-label="Скачать Mock Roads Patch"]').click();
  await page.waitForSelector('article.nexus-job[data-state="done"] h4[title="Mock Roads Patch-266-1-2.zip"]', { timeout: 30000 });
  const pj = (await jobs()).find((x) => x.fileId === 1003);
  check("premium: direct download done", pj && pj.state === "done" && pj.source === "premium" && exists(path.join(DL, "Mock Roads Patch-266-1-2.zip.meta")), pj);
  await page.locator("section.nexus-panel").first().scrollIntoViewIfNeeded();
  await shot("14-premium-download");
  await mock("premium=0");
}

async function osLink() {
  // A second DXMod start with an nxm:// argument (what the browser does once DXMod is the
  // handler): it hands the link to this window and exits.
  await gotoTab("Загрузки");
  const env = { ...process.env, DXMOD_DATA_DIR: dataDir, WEBVIEW2_USER_DATA_FOLDER: wv2Dir, DXMOD_NEXUS_API_BASE: `${mockBase}/v1`, DXMOD_NEXUS_KEY_TARGET: keyTarget };
  delete env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS;
  const before = (await jobs()).length;
  const url = link(1002);
  const code = await new Promise((resolve) => {
    const p = spawn(exe, [url], { env, stdio: "ignore" });
    const timer = setTimeout(() => {
      p.kill();
      resolve("timeout");
    }, 20000);
    p.on("exit", (c) => {
      clearTimeout(timer);
      resolve(c);
    });
  });
  check("os link: second start exits (forwarded to this window)", code === 0, code);
  await page.waitForSelector(".toast", { timeout: 15000 });
  const toast = await text(page.locator(".toast"));
  check("os link: toast in the running window", /Ссылка с Nexus получена/.test(toast || ""), toast);
  await shot("15-os-link-toast");
  const start = Date.now();
  let j;
  while (Date.now() - start < 30000) {
    j = (await jobs()).find((x) => x.fileId === 1002 && x.state === "done");
    if (j) break;
    await sleep(200);
  }
  check("os link: queued and downloaded", !!j && (await jobs()).length === before + 1, j);
  const logText = fs.readFileSync(path.join(dataDir, "logs", "dxmod.log"), "utf8");
  check(
    "os link: logged without the signed query",
    logText.includes("nxm link received (second start): nxm://skyrimspecialedition/mods/266/files/1002") && !logText.includes("key=") && !logText.includes(KEY),
  );
}

async function updates(installedName) {
  await gotoTab("Загрузки");
  const panel = page.locator("section.nexus-updates");
  await panel.scrollIntoViewIfNeeded();
  await panel.locator("button.nexus-update-check").click();
  await page.waitForSelector("section.nexus-updates .nexus-updates-list", { timeout: 30000 });
  await sleep(500);
  const list = await text(panel.locator(".nexus-updates-list"));
  // Mock Roads has USSEP's Nexus id 266, a starter-pack mod: its latest version is the pack's
  // file for the game version of the temp instance (the real Stock Game: 1.6.1170), 1.1.5 —
  // not the mod version 1.2.
  check("updates: Lux and the downloaded mod", /Lux/.test(list) && /4\.4\.9/.test(list) && /4\.5\.0/.test(list) && list.includes(installedName) && /1\.1\.5/.test(list), list);
  check("updates: up-to-date mod not listed", !/Old Armor/.test(list), list);
  // The same answer from the command (everything cached now): latest and warning per mod.
  const ups = await invoke("check_mod_updates");
  const by = (name) => ups.find((u) => u.modName === name);
  const roads = by(installedName);
  check("updates: starter-pack mod -> the pack's file for this game version, no warning", roads && roads.latest === "1.1.5" && roads.warning === null, roads);
  const lux = by("Lux");
  check(
    "updates: newest file only for Skyrim 1.7.99+ -> listed with a warning",
    lux && lux.latest === "4.5.0" && lux.warning === "4.5.0, похоже, только для Skyrim 1.7.99+ — у вас 1.6.1170",
    lux,
  );
  check("updates: every update carries the warning field", ups.every((u) => "warning" in u), ups);
  const tasks = await invoke("current_tasks");
  const notice = tasks.find((t) => t.id === "nexus-updates-done");
  check("updates: honest notice in tasks", notice && /Обновления проверены/.test(notice.title) && /Проверены все/.test(notice.detail || ""), notice);
  await shot("16-updates");
}

async function disconnect() {
  await gotoTab("Настройки");
  const card = nexusCard();
  await card.scrollIntoViewIfNeeded();
  await card.locator("button", { hasText: "Отключить" }).click();
  await page.waitForSelector('section.nexus-settings input[aria-label="Личный API-ключ Nexus"]', { timeout: 15000 });
  check("disconnect: no test credential left", dxmodTargets().length === 0, dxmodTargets());
  check("disconnect: other DXMod targets untouched", otherTargets() === othersAtStart);
  await shot("17-disconnected");
}

(async () => {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  page = browser.contexts()[0].pages()[0];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  await page.waitForSelector(".dx-app", { timeout: 60000 });
  await page.waitForFunction(() => document.querySelector(".workspace-tabs") && !document.querySelector(".first-run"), null, { timeout: 60000 });
  const inst = await invoke("get_instance");
  if (!inst || path.resolve(inst.path).toLowerCase() !== path.resolve(INST).toLowerCase()) {
    console.error("REFUSING: the window is not on the temp instance:", inst && inst.path);
    process.exit(2);
  }
  const realBefore = realNxm();
  const testRootBefore = testRootExists();
  othersAtStart = otherTargets();
  // Hard stop before any key is typed: this copy must use the TEST credential target and the
  // mock (the app logs both names at startup), and start without an account.
  const logPath = path.join(dataDir, "logs", "dxmod.log");
  const startLog = fs.existsSync(logPath) ? fs.readFileSync(logPath, "utf8") : "";
  const want = `nexus: API ${mockBase}/v1, credential target ${keyTarget}`;
  if (!startLog.includes(want)) {
    console.error("REFUSING: the window does not use the mock and the test credential target:", want);
    process.exit(2);
  }
  const steps = [
    ["settings", settingsConnect],
    ["nxm", nxmDownloadAndInstall],
    ["pause", pauseResume],
    ["spaces", spacesInCdnPath],
    ["cancel", cancel],
    ["browser", premiumOnlyAndBrowser],
    ["premium", premiumDownload],
    ["oslink", osLink],
    ["updates", updates],
    ["disconnect", disconnect],
  ];
  let installedName = "Mock Roads";
  for (const [name, fn] of steps) {
    try {
      const r = await fn(installedName);
      if (name === "nxm" && r) installedName = r;
    } catch (e) {
      check(`flow ${name} finished`, false, e.message.split("\n")[0]);
      await shot(`fail-${name}`).catch(() => {});
    }
  }
  // Never leave the test key behind, even after a failure.
  if (dxmodTargets().length) await invoke("forget_nexus_api_key").catch(() => {});
  check("credential: other DXMod targets untouched at the end", otherTargets() === othersAtStart);
  check("registry: the real HKCU\\Software\\Classes\\nxm is byte-for-byte unchanged", realNxm() === realBefore);
  // The QA copy's own test root goes (only when this run created HKCU\Software\DXModTest).
  if (!testRootBefore && testRootExists()) {
    try {
      execFileSync("reg", ["delete", "HKCU\\Software\\DXModTest", "/f"], { stdio: "ignore" });
    } catch {}
  }
  console.log("CONSOLE ERRORS", errors.length, errors.slice(0, 10));
  console.log(failures ? `FAILURES ${failures}` : "ALL CHECKS PASSED");
  await browser.close().catch(() => {});
  process.exit(failures ? 1 : 0);
})();
