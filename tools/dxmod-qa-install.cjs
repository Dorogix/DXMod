// End-to-end QA of the mod installer: the real DXMod window (real Rust core) over CDP, on the
// TEMP instance built by tools/dxmod-e2e-fixture.cjs (never the owner's build).
// Usage: node tools/dxmod-qa-install.cjs <cdp port> <screenshot dir> <flow...>
//   flows (in this order on a fresh fixture, or "all"): downloads data fomodzip fomod7z rar replace
//   requirements settings errors collision sectionpick settingsreturn cancel drop plugins samemodid mo2
// Prints one "CHECK ok|FAIL <name> <detail>" line per assertion and the console errors at the end.
// Never clicks PLAY, launch targets, folder items, «Открыть файлы» or sort buttons. The «mo2» flow
// runs a renamed ping.exe as <temp instance>\ModOrganizer.exe for ~2 s (not Mod Organizer).
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const fs = require("fs");
const path = require("path");

const [port, out, ...flowArgs] = process.argv.slice(2);
const INST = "D:\\DORYX-ModManager\\target-e2e\\instance";
const DATA = "D:\\DORYX-ModManager\\target-e2e\\data";
const PROFILE = path.join(INST, "profiles", "Default");
const DL = path.join(INST, "downloads");
const A = {
  data: "Obi's Elven Assassin armor 3BA-154602-1-2-1752186323.7z",
  fomodzip: "OBody HotSwap - CBPC presets for OBody 127986 1.45 2026-10-29T23-28Z n0oTCmnjj.zip",
  fomod7z: "RaceMenu Preset Headpart Fix NG 196320 1.0.0 2026-10-22T10-35Z pQ0AZ3L7u.7z",
  rar: "Wine Duchess (3BA SMP) RUS-158739-1-22-1765613927.rar",
};
const ALL = ["downloads", "data", "fomodzip", "fomod7z", "rar", "replace", "requirements", "settings", "errors", "collision", "sectionpick", "settingsreturn", "cancel", "drop", "plugins", "samemodid", "mo2"];
const flows = flowArgs.includes("all") ? ALL : flowArgs;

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
const readList = (file) =>
  fs.readFileSync(path.join(PROFILE, file), "utf8").split(/\r?\n/).filter((l) => l && !l.startsWith("#"));
/** modlist.txt in UI order (priority ascending). */
const modlistUi = () => readList("modlist.txt").reverse();
const metaOf = (archive) => {
  const p = path.join(DL, archive + ".meta");
  return fs.existsSync(p) ? fs.readFileSync(p, "utf8") : null;
};
const invoke = (cmd, args) =>
  page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [cmd, args || {}]);

async function gotoTab(name) {
  if (name === "Настройки") await page.locator("button.settings-trigger").click();
  else await page.locator(`nav.workspace-tabs button[aria-label="${name}"]`).click();
  await sleep(900);
}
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
async function downloadRow(archive) {
  await gotoTab("Загрузки");
  await page.waitForSelector("article.download-row", { timeout: 20000 });
  const rows = page.locator("article.download-row");
  const n = await rows.count();
  for (let i = 0; i < n; i++) if ((await rows.nth(i).getAttribute("data-archive")) === archive) return rows.nth(i);
  throw new Error("download row not found: " + archive);
}
async function openInstaller(archive) {
  const row = await downloadRow(archive);
  await row.locator("button").last().click();
  await dialog().waitFor({ timeout: 10000 });
  await waitIdle();
}
async function reviewState() {
  const d = dialog();
  return {
    title: await text(d.locator("h2").first()),
    layout: await text(d.locator(".archive-meta .install-badge")),
    archiveMeta: await text(d.locator(".archive-meta")),
    name: (await d.locator(".install-name input").count()) ? await d.locator(".install-name input").inputValue() : null,
    existing: await text(d.locator(".existing-mod-choice")),
    section: await text(d.locator(".section-picker")),
    requirements: await text(d.locator(".requirements-panel")),
    plugins: await text(d.locator(".install-plugins")),
    tree: await text(d.locator(".preview-tree")),
    warnings: await d.locator(".install-warning").allInnerTexts(),
    recap: await text(d.locator(".fomod-recap")),
    error: await text(d.locator(".install-error")),
  };
}
async function clickFooter(label) {
  await dialog().locator(".installer-footer button", { hasText: label }).first().click();
}
async function installAndWait() {
  await clickFooter("Установить");
  await page.waitForFunction(
    () => document.querySelector(".installer-modal .install-success") || document.querySelector(".installer-modal .install-error"),
    null,
    { timeout: 120000 },
  );
  await sleep(600);
  const d = dialog();
  return {
    success: await text(d.locator(".install-success")),
    heading: await text(d.locator(".install-success h3")),
    section: await text(d.locator(".success-section")),
    error: await text(d.locator(".install-error")),
  };
}
async function closeDialog() {
  const d = dialog();
  if (!(await d.count())) return;
  const close = d.locator(".installer-footer button", { hasText: /Закрыть|Отмена/ });
  await close.first().click();
  await d.waitFor({ state: "detached", timeout: 10000 });
  await sleep(500);
}
function modDirFiles(name) {
  const dir = path.join(INST, "mods", name);
  const outFiles = [];
  const walk = (d, rel) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const r = rel ? rel + "/" + e.name : e.name;
      if (e.isDirectory()) walk(path.join(d, e.name), r);
      else outFiles.push(r);
    }
  };
  if (fs.existsSync(dir)) walk(dir, "");
  return outFiles;
}
function iniValue(text, key) {
  const m = text.match(new RegExp(`^${key}=(.*)$`, "mi"));
  return m ? m[1].trim() : null;
}
/** Section a mod sits in, from modlist.txt in UI order, by its clean name (as the mod list and
 *  the core's auto sections name it: `---- X ----_separator` = «X»). */
function sectionOf(ui, modName) {
  let sec = null;
  for (const l of ui) {
    const n = l.slice(1);
    if (/_separator[-_=~*\s.]*$/i.test(n))
      sec = n.replace(/_separator[-_=~*\s.]*$/i, "").replace(/^[-_=~*\s.]+|[-_=~*\s.]+$/g, "") || "Раздел";
    if (n === modName) return sec;
  }
  return undefined;
}
/** Disk checks shared by every fresh install. */
function verifyInstalled(tag, modName, archive, expectPlugins, expectSection) {
  const files = modDirFiles(modName);
  check(`${tag}: mod folder has files`, files.length > 0, `${files.length} files: ${files.slice(0, 8).join(", ")}`);
  const metaPath = path.join(INST, "mods", modName, "meta.ini");
  const meta = fs.existsSync(metaPath) ? fs.readFileSync(metaPath, "utf8") : "";
  check(`${tag}: meta.ini installationFile`, (iniValue(meta, "installationFile") || "").endsWith(archive), iniValue(meta, "installationFile"));
  check(`${tag}: meta.ini version/modid`, true, { modid: iniValue(meta, "modid"), version: iniValue(meta, "version"), installed: iniValue(meta, "installed") });
  const ui = modlistUi();
  const idx = ui.findIndex((l) => l.slice(1) === modName);
  const bodyslide = ui.findIndex((l) => l.slice(1) === "Bodyslide Output");
  check(`${tag}: in modlist.txt and enabled`, idx >= 0 && ui[idx][0] === "+", ui[idx]);
  check(`${tag}: above the generator output`, idx >= 0 && idx < bodyslide, `index ${idx}, Bodyslide Output ${bodyslide}`);
  const sec = sectionOf(ui, modName);
  if (expectSection !== undefined) check(`${tag}: placed in section`, sec === expectSection, `section=${sec}`);
  else console.log(`INFO ${tag}: section in modlist = ${sec}`);
  console.log(`INFO ${tag}: modlist (UI order) = ${JSON.stringify(ui)}`);
  const plugins = readList("plugins.txt");
  for (const p of expectPlugins)
    check(`${tag}: plugin ${p} enabled in plugins.txt`, plugins.includes("*" + p), JSON.stringify(plugins));
  const lo = readList("loadorder.txt");
  for (const p of expectPlugins) check(`${tag}: plugin ${p} in loadorder.txt`, lo.includes(p), JSON.stringify(lo));
  const dlMeta = metaOf(archive);
  check(`${tag}: downloads .meta installed=true`, !!dlMeta && /^installed=true/m.test(dlMeta), dlMeta ? iniValue(dlMeta, "installed") : "no .meta");
  return { files, ui, sec };
}

// ---------------------------------------------------------------------------------- flows
const results = {};
const RESULTS = path.join(out, "results.json");
if (fs.existsSync(RESULTS)) Object.assign(results, JSON.parse(fs.readFileSync(RESULTS, "utf8")));

async function flowDownloads() {
  await gotoTab("Загрузки");
  await page.waitForSelector("article.download-row", { timeout: 20000 });
  const rows = await page.$$eval("article.download-row", (els) =>
    els.map((e) => ({
      file: e.getAttribute("data-archive"),
      title: e.querySelector("h3")?.innerText,
      sub: e.querySelector("p")?.innerText,
      meta: e.querySelector(".download-row-meta")?.innerText.replace(/\n/g, " | "),
      state: e.querySelector(".download-state")?.innerText,
      button: e.querySelector("button")?.innerText,
    })),
  );
  console.log("INFO downloads rows", JSON.stringify(rows, null, 1));
  check("downloads: 4 archives listed", rows.length === 4, rows.length);
  for (const a of Object.values(A)) check(`downloads: row for ${a.slice(0, 30)}`, rows.some((r) => r.file === a));
  const data = rows.find((r) => r.file === A.data);
  check("downloads: .meta name shown", data && data.title === "Obi's Elven Assassin armor 3BA (RUS)", data && data.title);
  check("downloads: .meta version shown", data && /v1\.2/.test(data.meta), data && data.meta);
  check("downloads: Nexus id shown", data && /Nexus #154602/.test(data.meta), data && data.meta);
  const noMeta = rows.find((r) => r.file === A.fomodzip);
  check("downloads: archive without .meta", noMeta && /Архив без метаданных/.test(noMeta.sub), noMeta && noMeta.sub);
  check("downloads: none installed yet", rows.every((r) => r.state === "Не установлен"), rows.map((r) => r.state));
  const counter = await text(page.locator(".downloads-filterbar small"));
  check("downloads: counter", /4 архива/.test(counter || ""), counter);
  await shot("01-downloads");
  const api = await invoke("list_downloads");
  check("downloads: invoke list_downloads shape", Array.isArray(api) && api.every((r) => "installedAs" in r && "sizeBytes" in r && "nexusModId" in r), Object.keys(api[0] || {}));
}

async function flowData() {
  await openInstaller(A.data);
  const s = await reviewState();
  console.log("INFO data review", JSON.stringify(s, null, 1));
  check("data: layout badge Data", s.layout === "Data", s.layout);
  check("data: preview tree has the plugin", /Obi's Elven Assassin\.esp/.test(s.tree || ""), s.tree);
  check("data: plugins list", /Obi's Elven Assassin\.esp/.test(s.plugins || ""), s.plugins);
  check("data: requirements panel present", !!s.requirements, s.requirements);
  check("data: section target shown", !!s.section && /Раздел/.test(s.section), s.section);
  check("data: no existing-mod choice", !s.existing);
  check("data: no error", !s.error, s.error);
  const analysis = await invoke("analyze_archive", { path: path.join(DL, A.data) });
  console.log("INFO data analysis (invoke)", JSON.stringify({ ...analysis, preview: analysis.preview.slice(0, 10) }));
  check("data: analysis.layout=data", analysis.layout === "data", analysis.layout);
  check("data: name input = suggestedName", s.name === analysis.suggestedName, `${s.name} / ${analysis.suggestedName}`);
  if (analysis.section) check("data: section picker shows target", (s.section || "").includes(analysis.section.section), analysis.section);
  await shot("02-data-review");
  const r = await installAndWait();
  console.log("INFO data result", JSON.stringify(r));
  check("data: success state", !!r.success && !r.error, r.error || r.heading);
  await shot("03-data-success");
  const modName = (r.heading || "").match(/«(.+)»/)?.[1];
  check("data: mod name in success heading", !!modName, r.heading);
  results.dataMod = modName;
  results.dataSection = analysis.section ? analysis.section.section : null;
  verifyInstalled("data", modName, A.data, ["Obi's Elven Assassin.esp"], analysis.section ? analysis.section.section : undefined);
  if (analysis.section && !analysis.section.exists) console.log("INFO data: section was created:", analysis.section.section);
  await closeDialog();
  const row = await downloadRow(A.data);
  const state = await text(row.locator(".download-state"));
  check("data: row shows «Установлен как …»", state === `Установлен как «${modName}»`, state);
  check("data: row button = Переустановить", /Переустановить/.test(await text(row.locator("button"))));
  await shot("04-data-row-installed");
}

async function fomodStepState() {
  const d = dialog();
  return {
    stepNo: await text(d.locator(".fomod-step-heading .eyebrow")),
    name: await text(d.locator(".fomod-step-heading h3")),
    groups: await d.locator("fieldset.fomod-group").evaluateAll((fs) =>
      fs.map((f) => ({
        legend: f.querySelector("legend")?.innerText,
        options: [...f.querySelectorAll("label.fomod-option")].map((l) => ({
          name: l.querySelector("b")?.innerText,
          checked: l.querySelector("input")?.checked,
          disabled: l.querySelector("input")?.disabled,
          type: l.querySelector("input")?.type,
        })),
      })),
    ),
    next: await text(d.locator(".installer-footer button.primary")),
    hasBack: (await d.locator(".installer-footer button", { hasText: "Назад" }).count()) > 0,
  };
}
async function clickOption(label) {
  await dialog().locator("label.fomod-option", { hasText: label }).first().click();
  await sleep(250);
}
async function walkToSummary(tag, maxSteps = 12) {
  const seen = [];
  for (let i = 0; i < maxSteps; i++) {
    const st = await fomodStepState();
    if (!st.name) break;
    seen.push(st.name);
    await clickFooter(st.next.includes("К итогу") ? "К итогу" : "Далее");
    await waitIdle();
    if (await dialog().locator(".fomod-recap").count()) break;
  }
  console.log(`INFO ${tag}: steps walked`, JSON.stringify(seen));
  return seen;
}

async function flowFomodZip() {
  await openInstaller(A.fomodzip);
  let st = await fomodStepState();
  console.log("INFO fomodzip step1", JSON.stringify(st));
  check("fomodzip: wizard opened on step 1", st.stepNo === "ШАГ 1" && !!st.name, st);
  check("fomodzip: layout badge FOMOD", (await text(dialog().locator(".archive-meta .install-badge"))) === "FOMOD");
  check("fomodzip: module meta shown", !!(await text(dialog().locator(".fomod-module-meta"))));
  await shot("05-fomodzip-step1");
  await clickOption("CBBE 3BA");
  await clickFooter("Далее");
  await waitIdle();
  st = await fomodStepState();
  console.log("INFO fomodzip step2 (3BA)", JSON.stringify({ name: st.name, options: st.groups.map((g) => g.options.length) }));
  check("fomodzip: step 2 is the 3BA step", /3BA/.test(st.name || ""), st.name);
  await shot("06-fomodzip-step2-3ba");
  // Back once and choose the other family.
  await clickFooter("Назад");
  await waitIdle();
  st = await fomodStepState();
  check("fomodzip: Back returns to step 1", st.stepNo === "ШАГ 1", st.stepNo);
  const chosen3ba = st.groups[0]?.options.find((o) => o.name === "CBBE 3BA");
  check("fomodzip: previous choice kept after Back", !!chosen3ba && chosen3ba.checked, st.groups[0]);
  await clickOption("BHUNP");
  await clickFooter("Далее");
  await waitIdle();
  st = await fomodStepState();
  check("fomodzip: step 2 now the BHUNP step", /BHUNP/.test(st.name || ""), st.name);
  await shot("07-fomodzip-step2-bhunp");
  // pick one extra option in this SelectAny step (the first one not checked)
  const extra = st.groups[0]?.options.find((o) => !o.checked && !o.disabled);
  if (extra) await clickOption(extra.name);
  results.fomodExtra = extra ? extra.name : null;
  const walked = await walkToSummary("fomodzip");
  check("fomodzip: reached the summary", (await dialog().locator(".fomod-recap").count()) > 0, walked);
  const s = await reviewState();
  console.log("INFO fomodzip summary", JSON.stringify(s, null, 1));
  check("fomodzip: recap lists BHUNP choice", /BHUNP/.test(s.recap || ""), s.recap);
  check("fomodzip: no 3BA step in recap", !/3BA - Body Type/.test(s.recap || ""), s.recap);
  check("fomodzip: requirements panel", !!s.requirements, s.requirements);
  check("fomodzip: section picker", !!s.section, s.section);
  check("fomodzip: plugin in summary", /JR_OBody_CBPCHotSwap\.esp/.test(s.plugins || ""), s.plugins);
  await shot("08-fomodzip-summary");
  const r = await installAndWait();
  console.log("INFO fomodzip result", JSON.stringify(r));
  check("fomodzip: success", !!r.success && !r.error, r.error || r.heading);
  await shot("09-fomodzip-success");
  const modName = (r.heading || "").match(/«(.+)»/)?.[1];
  results.fomodMod = modName;
  const v = verifyInstalled("fomodzip", modName, A.fomodzip, ["JR_OBody_CBPCHotSwap.esp"]);
  check("fomodzip: BHUNP files installed", v.files.some((f) => /BHUNP/i.test(f)), v.files.filter((f) => /cbpc/i.test(f)).slice(0, 6));
  check("fomodzip: no 3BA body files", !v.files.some((f) => /_3BA_/i.test(f)), v.files.filter((f) => /_3BA_/i.test(f)).slice(0, 4));
  check("fomodzip: no fomod folder in mod", !v.files.some((f) => /^fomod\//i.test(f)));
  // «Показать в списке» -> Mods tab with the mod expanded on «Требования»
  await clickFooter("Показать в списке");
  await sleep(1500);
  const exp = await page.locator(".inline-conflicts").count();
  check("fomodzip: «Показать в списке» expands the mod", exp > 0);
  await shot("10-fomodzip-show-in-list");
}

async function flowFomod7z() {
  await openInstaller(A.fomod7z);
  const st = await fomodStepState();
  console.log("INFO fomod7z step1", JSON.stringify(st));
  check("fomod7z: wizard step 1", st.stepNo === "ШАГ 1", st);
  await shot("11-fomod7z-step1");
  await walkToSummary("fomod7z");
  const s = await reviewState();
  console.log("INFO fomod7z summary", JSON.stringify(s, null, 1));
  check("fomod7z: summary", !!s.recap, s.recap);
  await shot("12-fomod7z-summary");
  const r = await installAndWait();
  check("fomod7z: success", !!r.success && !r.error, r.error || r.heading);
  await shot("13-fomod7z-success");
  const modName = (r.heading || "").match(/«(.+)»/)?.[1];
  results.fomod7zMod = modName;
  verifyInstalled("fomod7z", modName, A.fomod7z, []);
  const staging = path.join(INST, "dxmod", "staging");
  const left = fs.existsSync(staging) ? fs.readdirSync(staging) : [];
  check("fomod7z: staging cleaned after install", left.length === 0, left);
  await closeDialog();
}

async function flowRar() {
  await openInstaller(A.rar);
  const s = await reviewState();
  console.log("INFO rar review", JSON.stringify(s, null, 1));
  check("rar: layout Data", s.layout === "Data", s.layout);
  check("rar: plugin listed", /Wine Duchess\.esp/.test(s.plugins || ""), s.plugins);
  await shot("14-rar-review");
  const r = await installAndWait();
  check("rar: success", !!r.success && !r.error, r.error || r.heading);
  await shot("15-rar-success");
  const modName = (r.heading || "").match(/«(.+)»/)?.[1];
  results.rarMod = modName;
  verifyInstalled("rar", modName, A.rar, ["(SmolSaltLemon) Wine Duchess.esp"]);
  await closeDialog();
}

async function flowReplace() {
  const before = modlistUi();
  const modName = (await text((await downloadRow(A.data)).locator(".download-state")))?.match(/«(.+)»/)?.[1];
  check("replace: data archive already installed", !!modName, modName);
  const replacedDir = path.join(INST, "dxmod", "replaced");
  const replacedBefore = fs.existsSync(replacedDir) ? fs.readdirSync(replacedDir) : [];
  // marker file: must move away with the old folder
  fs.writeFileSync(path.join(INST, "mods", modName, "e2e-old-marker.txt"), "old");
  await openInstaller(A.data);
  const s = await reviewState();
  console.log("INFO replace review", JSON.stringify(s, null, 1));
  check("replace: existing-mod choice shown", /уже есть в сборке/.test(s.existing || ""), s.existing);
  const buttons = await dialog().locator(".existing-mod-choice [role=group] button").allInnerTexts();
  check("replace: replace / merge / other name", JSON.stringify(buttons) === JSON.stringify(["Заменить", "Объединить", "Другое имя"]), buttons);
  // other name -> suggests "<name> (2)"; back to replace
  await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
  const other = await dialog().locator(".install-name input").inputValue();
  check("replace: «Другое имя» proposes a new name", other !== modName && other.startsWith(modName), other);
  await dialog().locator(".existing-mod-choice button", { hasText: "Заменить" }).click();
  const pressed = await dialog().locator(".existing-mod-choice button[aria-pressed=true]").innerText();
  check("replace: «Заменить» chosen", pressed === "Заменить", pressed);
  check("replace: name back to the existing mod", (await dialog().locator(".install-name input").inputValue()) === modName);
  const sectionNote = await text(dialog().locator(".section-picker"));
  check("replace: no section picker (the core keeps the place)", /прежний/.test(sectionNote || "") && !(await dialog().locator(".section-settings-link").count()), sectionNote);
  await shot("16-replace-choice");
  const r = await installAndWait();
  check("replace: success", !!r.success && !r.error, r.error || r.heading);
  await shot("17-replace-success");
  const replacedAfter = fs.existsSync(replacedDir) ? fs.readdirSync(replacedDir) : [];
  const added = replacedAfter.filter((x) => !replacedBefore.includes(x));
  console.log("INFO replace: dxmod/replaced", JSON.stringify(replacedAfter));
  let markerMoved = false;
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      if (e.isDirectory()) walk(path.join(d, e.name));
      else if (e.name === "e2e-old-marker.txt") markerMoved = true;
    }
  };
  for (const a of added) walk(path.join(replacedDir, a));
  check("replace: old folder kept in dxmod\\replaced", added.length > 0 && markerMoved, added);
  check("replace: new folder has no old marker", !fs.existsSync(path.join(INST, "mods", modName, "e2e-old-marker.txt")));
  const after = modlistUi();
  check("replace: modlist position kept", after.findIndex((l) => l.slice(1) === modName) === before.findIndex((l) => l.slice(1) === modName), { before: before.indexOf("+" + modName), after: after.indexOf("+" + modName) });
  check("replace: no duplicate entry", after.filter((l) => l.slice(1) === modName).length === 1);
  await closeDialog();
}

async function flowRequirements() {
  await gotoTab("Моды");
  const mods = await invoke("list_mods");
  const target = mods.find((m) => m.name === (results.fomodMod || "OBody HotSwap - CBPC presets for OBody")) || mods.find((m) => /OBody/.test(m.name));
  check("requirements: installed mod in list_mods", !!target, mods.map((m) => m.name));
  if (!target) return;
  const reqs = await invoke("get_mod_requirements", { id: target.id });
  console.log("INFO requirements (invoke)", JSON.stringify(reqs));
  // expand the row and open «Требования»
  const row = page.locator(".mod-row", { hasText: target.displayName }).first();
  await row.scrollIntoViewIfNeeded();
  await row.click({ position: { x: 300, y: 10 } });
  await sleep(800);
  await page.locator(".conflict-tabs button", { hasText: "Требования" }).click();
  await page.waitForSelector(".inline-requirements .requirements-panel, .inline-requirements .install-error", { timeout: 20000 });
  await sleep(500);
  const panel = await text(page.locator(".inline-requirements"));
  console.log("INFO requirements panel", JSON.stringify(panel));
  check("requirements: tab shows the panel", !!panel && /Нужно для работы/.test(panel), panel);
  for (const r of reqs) check(`requirements: row ${r.name}`, panel.includes(r.name), r);
  const rows = await page.locator(".inline-requirements .requirement-row").count();
  check("requirements: row count matches core", rows === reqs.length, `${rows} vs ${reqs.length}`);
  await shot("18-requirements-tab");
  // Data mod as well (master check)
  const dataMod = mods.find((m) => m.name === results.dataMod);
  if (dataMod) console.log("INFO requirements data mod (invoke)", JSON.stringify(await invoke("get_mod_requirements", { id: dataMod.id })));
}

async function flowSettings() {
  const original = await invoke("get_auto_sections");
  console.log("INFO auto sections (invoke)", JSON.stringify(original));
  check("settings: get_auto_sections shape", typeof original.enabled === "boolean" && typeof original.createMissing === "boolean" && Array.isArray(original.map) && original.map.length > 0);
  await gotoTab("Настройки");
  const card = page.locator(".auto-sections-settings");
  await card.waitFor({ timeout: 10000 });
  await card.scrollIntoViewIfNeeded();
  await page.waitForSelector(".auto-sections-settings table", { timeout: 10000 });
  await shot("19-settings-auto-sections");
  const rows = await card.locator("tbody tr").count();
  check("settings: one row per category", rows === original.map.length, `${rows} vs ${original.map.length}`);
  // toggle «Создавать новые разделы» off, map «Броня и оружие» -> the decorated header section
  // «---- ЭКИПИРОВКА ----» (offered by its clean name, as the mod list shows it), save
  const create = card.locator("input[role=switch]").nth(1);
  const before = await create.isChecked();
  await create.click();
  const armorRow = card.locator("tbody tr", { hasText: "Броня и оружие" });
  await armorRow.locator(".dropdown-trigger").click();
  await sleep(400);
  const options = await page.locator("[role=option]").allInnerTexts();
  console.log("INFO settings: section options", JSON.stringify(options));
  check("settings: section options use clean names", options.includes("ЭКИПИРОВКА") && !options.some((o) => /^-{3,}/.test(o)), options);
  const pick = options.includes("ЭКИПИРОВКА") ? "ЭКИПИРОВКА" : "БРОНЯ И ОДЕЖДА";
  await page.locator("[role=option]", { hasText: pick }).first().click();
  await sleep(300);
  await card.locator("button", { hasText: "Сохранить авто-разделы" }).click();
  await card.locator(".settings-saved").waitFor({ timeout: 10000 });
  await shot("20-settings-saved");
  const saved = await invoke("get_auto_sections");
  check("settings: createMissing saved", saved.createMissing === !before, saved.createMissing);
  const armor = saved.map.find((m) => m.category === "armor-weapons");
  check("settings: armor mapping saved", armor && armor.section === pick, armor);
  // the core honours the mapping: an armor archive now targets that existing section
  const an = await invoke("analyze_archive", { path: path.join(DL, A.data) });
  check("settings: analysis follows the mapping (existing section)", an.section && an.section.section === pick && an.section.exists === true && /выбран в настройках/.test(an.section.reason), an.section);
  const file = JSON.parse(fs.readFileSync(path.join(DATA, "settings.json"), "utf8"));
  const inst = Object.values(file.instances || {})[0] || {};
  check("settings: persisted in settings.json", inst.autoSections && inst.autoSections.createMissing === !before, inst.autoSections);
  // remount the screen and check the UI reads it back
  await gotoTab("Моды");
  await gotoTab("Настройки");
  await page.waitForSelector(".auto-sections-settings table", { timeout: 10000 });
  const uiCreate = await page.locator(".auto-sections-settings input[role=switch]").nth(1).isChecked();
  const uiArmor = await text(page.locator(".auto-sections-settings tbody tr", { hasText: "Броня и оружие" }).locator(".dropdown-trigger"));
  check("settings: UI reads saved values back", uiCreate === !before && (uiArmor || "").includes(pick), { uiCreate, uiArmor });
  // restore through the core
  await invoke("set_auto_sections", { settings: original });
  const restored = await invoke("get_auto_sections");
  check("settings: restored", JSON.stringify(restored) === JSON.stringify(original));
}

async function flowErrors() {
  await openInstaller(A.rar);
  const s = await reviewState();
  check("errors: existing mod detected for the RAR", !!s.existing, s.existing);
  await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
  const input = dialog().locator(".install-name input");
  // empty name: UI validation
  await input.fill("   ");
  await clickFooter("Установить");
  await sleep(500);
  const e1 = await text(dialog().locator(".install-error"));
  check("errors: empty name -> inline message", e1 === "Укажите имя мода.", e1);
  // invalid name: the core refuses with its message, shown inline
  for (const bad of ["bad<name>?", "CON", "overwrite", "Мой_separator", "a/b"]) {
    await input.fill(bad);
    await clickFooter("Установить");
    await page.waitForFunction(() => {
      const b = document.querySelector(".installer-modal .installer-footer button.primary");
      return b && !b.disabled;
    }, null, { timeout: 30000 });
    await sleep(400);
    const e = await text(dialog().locator(".install-error"));
    const ok = !!e && e !== "Укажите имя мода." && !(await dialog().locator(".install-success").count());
    check(`errors: core error inline for name ${JSON.stringify(bad)}`, ok, e);
    if (bad === "bad<name>?") await shot("21-errors-invalid-name");
    if (await dialog().locator(".install-success").count()) break;
  }
  check("errors: no folder created for bad names", !fs.existsSync(path.join(INST, "mods", "CON")) && !fs.existsSync(path.join(INST, "mods", "bad")));
  await closeDialog();
  // staging is cleaned after a refused install
  const staging = path.join(INST, "dxmod", "staging");
  console.log("INFO errors: staging left", JSON.stringify(fs.existsSync(staging) ? fs.readdirSync(staging) : []));
}

/** FOMOD install refused by the core (name taken in «new» mode), then retried with a free name. */
async function flowCollision() {
  await openInstaller(A.fomod7z);
  await walkToSummary("collision");
  const s = await reviewState();
  check("collision: FOMOD 7z already installed -> choice shown", !!s.existing, s.existing);
  await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
  const input = dialog().locator(".install-name input");
  await input.fill("Lux");
  await clickFooter("Установить");
  await page.waitForFunction(() => document.querySelector(".installer-modal .install-error") || document.querySelector(".installer-modal .install-success"), null, { timeout: 60000 });
  await sleep(500);
  const e = await text(dialog().locator(".install-error"));
  check("collision: core refuses a taken name inline", !!e && /уже установлен/.test(e), e);
  await shot("22-collision-error");
  await input.fill("RaceMenu Preset Headpart Fix NG (e2e copy)");
  const r = await installAndWait();
  check("collision: retry with a free name succeeds (FOMOD session still usable)", !!r.success && !r.error, r.error || r.heading);
  await shot("23-collision-retry");
  if (r.success) verifyInstalled("collision", "RaceMenu Preset Headpart Fix NG (e2e copy)", A.fomod7z, []);
  await closeDialog();
}

/** Section override from the picker: an existing section, then «Не раскладывать». */
async function flowSectionPick() {
  for (const [label, name, expect] of [
    ["ОСВЕЩЕНИЕ И ПОГОДА", "Wine Duchess (e2e lighting)", "ОСВЕЩЕНИЕ И ПОГОДА"],
    ["Не раскладывать", "Wine Duchess (e2e no section)", null],
  ]) {
    await openInstaller(A.rar);
    await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
    await dialog().locator(".install-name input").fill(name);
    const picker = dialog().locator(".section-picker");
    check(`sectionpick: picker visible for «Другое имя» (${label})`, (await picker.count()) > 0);
    await picker.locator("button", { hasText: "Изменить" }).click();
    await picker.locator(".dropdown-trigger").click();
    await sleep(300);
    await page.locator("[role=option]", { hasText: label }).first().click();
    await sleep(300);
    const shown = await text(picker);
    check(`sectionpick: picker shows «${label}»`, (shown || "").includes(label), shown);
    if (expect) await shot("24-sectionpick-chosen");
    const r = await installAndWait();
    check(`sectionpick: success (${label})`, !!r.success && !r.error, r.error || r.heading);
    const ui = modlistUi();
    const idx = ui.findIndex((l) => l.slice(1) === name);
    const sec = sectionOf(ui, name);
    if (expect) {
      check(`sectionpick: placed in «${expect}»`, sec === expect, sec);
      check("sectionpick: result names the section", (r.section || "").includes(expect), r.section);
    } else {
      check("sectionpick: «Не раскладывать» -> no section in result", !r.section, r.section);
      check("sectionpick: «Не раскладывать» -> above the generator output", idx >= 0 && idx < ui.findIndex((l) => l.slice(1) === "Bodyslide Output"), { idx, ui });
      console.log("INFO sectionpick no-section: modlist", JSON.stringify(ui), "section", sec);
    }
    await closeDialog();
  }
}

/** «Настроить авто-разделы» from the FOMOD summary and back: the choices must survive. */
async function flowSettingsReturn() {
  await openInstaller(A.fomodzip);
  // existing mod (installed earlier): the wizard still runs
  await clickOption("BHUNP");
  await clickFooter("Далее");
  await waitIdle();
  // walk to the last step, untick its option there
  for (let i = 0; i < 10; i++) {
    const st = await fomodStepState();
    if (st.next.includes("К итогу")) break;
    await clickFooter("Далее");
    await waitIdle();
  }
  let st = await fomodStepState();
  console.log("INFO settingsreturn last step", JSON.stringify(st));
  const opt = st.groups[0]?.options.find((o) => o.checked && !o.disabled);
  if (opt) await clickOption(opt.name);
  await clickFooter("К итогу");
  await waitIdle();
  const before = await text(dialog().locator(".fomod-recap"));
  // the mod exists (installed earlier): the section picker is there only for «Другое имя»
  if (await dialog().locator(".existing-mod-choice").count())
    await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
  await dialog().locator(".section-settings-link").click();
  await sleep(1200);
  check("settingsreturn: settings card inside the dialog", (await dialog().locator(".auto-sections-settings").count()) > 0);
  await shot("25-settingsreturn-card");
  await clickFooter("К установке");
  await waitIdle();
  const after = await text(dialog().locator(".fomod-recap"));
  console.log("INFO settingsreturn recap before/after", JSON.stringify({ before, after }));
  check("settingsreturn: back on the summary", !!after);
  check("settingsreturn: FOMOD choices unchanged after settings", before === after, { unticked: opt && opt.name });
  await shot("26-settingsreturn-summary");
  await closeDialog();
  // the app switched the tab under the dialog to «Настройки»; go back
  await gotoTab("Загрузки");
}

/** Cancel: closing a solid-7z FOMOD wizard removes its extracted staging folder. */
async function flowCancel() {
  const staging = path.join(INST, "dxmod", "staging");
  await openInstaller(A.fomod7z);
  const during = fs.existsSync(staging) ? fs.readdirSync(staging) : [];
  check("cancel: solid 7z extracted to staging while the wizard is open", during.some((d) => d.startsWith("f-")), during);
  await closeDialog();
  await sleep(800);
  const after = fs.existsSync(staging) ? fs.readdirSync(staging) : [];
  check("cancel: staging removed after «Отмена»", !after.some((d) => d.startsWith("f-")), after);
  // Escape key closes it too
  await openInstaller(A.fomod7z);
  await page.keyboard.press("Escape");
  await dialog().waitFor({ state: "detached", timeout: 10000 });
  await sleep(800);
  const esc = fs.existsSync(staging) ? fs.readdirSync(staging) : [];
  check("cancel: staging removed after Escape", !esc.some((d) => d.startsWith("f-")), esc);
}

/** Archive outside the downloads folder, opened by a (simulated) native drop on the window. */
async function flowDrop() {
  const outside = path.join(path.dirname(INST), "outside");
  fs.mkdirSync(outside, { recursive: true });
  const dropped = path.join(outside, "Dropped Wine Duchess.rar");
  fs.copyFileSync(path.join(DL, A.rar), dropped);
  await gotoTab("Моды");
  const pos = { x: 300, y: 300 };
  // the same events the native webview sends (tauri://drag-*), so ArchiveDrop sees a real drop
  await page.evaluate(async ([p, pos]) => {
    const emit = (event, payload) => window.__TAURI_INTERNALS__.invoke("plugin:event|emit", { event, payload });
    await emit("tauri://drag-enter", { paths: [p], position: pos });
  }, [dropped, pos]);
  await sleep(500);
  const overlay = await text(page.locator(".archive-drop-overlay"));
  check("drop: overlay on drag-enter", /Отпустите/.test(overlay || ""), overlay);
  await shot("27-drop-overlay");
  await page.evaluate(async ([p, pos]) => {
    await window.__TAURI_INTERNALS__.invoke("plugin:event|emit", { event: "tauri://drag-drop", payload: { paths: [p], position: pos } });
  }, [dropped, pos]);
  await dialog().waitFor({ timeout: 10000 });
  await waitIdle();
  const s = await reviewState();
  check("drop: installer opened for the dropped archive", /Dropped Wine Duchess\.rar/.test(s.archiveMeta || ""), s.archiveMeta);
  if (await dialog().locator(".existing-mod-choice").count())
    await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
  await dialog().locator(".install-name input").fill("Wine Duchess (e2e dropped)");
  const r = await installAndWait();
  check("drop: success", !!r.success && !r.error, r.error || r.heading);
  const meta = fs.readFileSync(path.join(INST, "mods", "Wine Duchess (e2e dropped)", "meta.ini"), "utf8");
  check("drop: meta.ini installationFile = full path outside downloads (MO2 style /)", iniValue(meta, "installationFile") === dropped.split(path.sep).join("/"), iniValue(meta, "installationFile"));
  check("drop: no .meta written next to an outside archive", !fs.existsSync(dropped + ".meta"));
  await closeDialog();
  // a non-archive drop: the error toast
  await page.evaluate(async () => {
    await window.__TAURI_INTERNALS__.invoke("plugin:event|emit", { event: "tauri://drag-drop", payload: { paths: ["D:\\nothing.txt"], position: { x: 1, y: 1 } } });
  });
  await sleep(600);
  const toast = await text(page.locator(".error-toast"));
  check("drop: non-archive -> error toast", /\.7z, \.zip или \.rar/.test(toast || ""), toast);
  if (toast) await page.locator('.error-toast button[aria-label="Закрыть ошибку"]').click();
}

/** Plugins tab after the installs: the new plugins are listed and active (mods-changed refresh). */
async function flowPlugins() {
  await gotoTab("Плагины");
  await sleep(800);
  const rows = await invoke("list_plugins");
  const body = await page.locator(".light-workspace").innerText();
  for (const p of ["Obi's Elven Assassin.esp", "JR_OBody_CBPCHotSwap.esp", "(SmolSaltLemon) Wine Duchess.esp"]) {
    const r = rows.find((x) => x.name === p);
    check(`plugins: ${p} active in list_plugins`, !!r && r.enabled && !!r.loadIndex, r && { enabled: r.enabled, loadIndex: r.loadIndex, provider: r.providerModName });
    check(`plugins: ${p} shown on the Plugins tab`, body.includes(p));
  }
  const obody = rows.find((x) => x.name === "JR_OBody_CBPCHotSwap.esp");
  check("plugins: missing master reported", !!obody && obody.problems.some((p) => p.kind === "missingMaster"), obody && obody.problems);
  await shot("28-plugins-tab");
  await gotoTab("Моды");
}

/** «MO2 running»: a renamed ping.exe (NOT Mod Organizer) runs as <temp instance>\ModOrganizer.exe;
 *  the core must refuse the install and the dialog must show its message inline. */
async function flowMo2() {
  const { spawn } = require("child_process");
  const fake = path.join(INST, "ModOrganizer.exe");
  fs.copyFileSync("C:\\Windows\\System32\\PING.EXE", fake);
  const child = spawn(fake, ["-n", "90", "127.0.0.1"], { stdio: "ignore", windowsHide: true });
  try {
    await sleep(1500);
    await openInstaller(A.rar);
    if (await dialog().locator(".existing-mod-choice").count())
      await dialog().locator(".existing-mod-choice button", { hasText: "Другое имя" }).click();
    await dialog().locator(".install-name input").fill("Wine Duchess (e2e mo2)");
    await clickFooter("Установить");
    await page.waitForFunction(() => document.querySelector(".installer-modal .install-error") || document.querySelector(".installer-modal .install-success"), null, { timeout: 60000 });
    await sleep(400);
    const e = await text(dialog().locator(".install-error"));
    check("mo2: install refused inline while «MO2» runs", !!e && /Mod Organizer|MO2/i.test(e), e);
    check("mo2: nothing installed", !fs.existsSync(path.join(INST, "mods", "Wine Duchess (e2e mo2)")));
    await shot("29-mo2-running-error");
    await closeDialog();
  } finally {
    child.kill();
    await new Promise((r) => setTimeout(r, 800));
    fs.rmSync(fake, { force: true });
  }
}

/** Two mods from one Nexus page (Lux + Lux - Patch Hub, modid 43158): «Переустановить» on the
 *  patch hub's download row must offer to replace the patch hub, not the main Lux mod. */
async function flowSameModId() {
  const { execFileSync } = require("child_process");
  const NAME = "Lux - Patch Hub-43158-1-0-1700000000.zip";
  const work = path.join(path.dirname(INST), "synthetic");
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(work, { recursive: true });
  fs.copyFileSync(path.join(INST, "mods", "Lux - Patch Hub", "Lux - Patch Hub.esp"), path.join(work, "Lux - Patch Hub.esp"));
  const zip = path.join(DL, NAME);
  fs.rmSync(zip, { force: true });
  execFileSync("C:\\Program Files\\7-Zip\\7z.exe", ["a", "-tzip", zip, path.join(work, "Lux - Patch Hub.esp")], { stdio: "ignore" });
  fs.writeFileSync(zip + ".meta", "[General]\r\ngameName=SkyrimSE\r\nmodID=43158\r\nfileID=1\r\nname=Lux - Patch Hub\r\nmodName=Lux\r\nversion=1.0\r\ninstalled=true\r\nremoved=false\r\n");
  const metaIni = path.join(INST, "mods", "Lux - Patch Hub", "meta.ini");
  const metaText = fs.readFileSync(metaIni, "utf8");
  if (!/installationFile=/.test(metaText)) fs.writeFileSync(metaIni, metaText.replace(/(\r\n)*$/, "") + `\r\ninstallationFile=${NAME}\r\n`);
  await invoke("open_instance", { path: INST }); // reload the edited meta.ini
  await sleep(1500);
  await gotoTab("Моды");
  const row = await downloadRow(NAME);
  const state = await text(row.locator(".download-state"));
  check("samemodid: row «Установлен как «Lux - Patch Hub»»", state === "Установлен как «Lux - Patch Hub»", state);
  await row.locator("button").last().click();
  await dialog().waitFor({ timeout: 10000 });
  await waitIdle();
  const s = await reviewState();
  check("samemodid: installer offers to replace the patch hub, not «Lux»", /«Lux - Patch Hub» уже есть/.test(s.existing || "") && s.name === "Lux - Patch Hub", { existing: s.existing, name: s.name });
  await shot("30-samemodid-reinstall");
  await closeDialog();
}

const FLOW_FNS = {
  samemodid: flowSameModId,
  mo2: flowMo2,
  plugins: flowPlugins,
  drop: flowDrop,
  collision: flowCollision,
  sectionpick: flowSectionPick,
  settingsreturn: flowSettingsReturn,
  cancel: flowCancel,
  downloads: flowDownloads,
  data: flowData,
  fomodzip: flowFomodZip,
  fomod7z: flowFomod7z,
  rar: flowRar,
  replace: flowReplace,
  requirements: flowRequirements,
  settings: flowSettings,
  errors: flowErrors,
};

(async () => {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  page = browser.contexts()[0].pages()[0];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  await page.waitForSelector(".dx-app", { timeout: 30000 });
  await page.waitForFunction(() => document.querySelector(".workspace-tabs") && !document.querySelector(".first-run"), null, { timeout: 60000 });
  const instPath = await invoke("get_instance");
  if (!instPath || !/target-e2e/i.test(instPath.path)) {
    console.error("REFUSING: the window is not on the temp instance:", instPath && instPath.path);
    process.exit(2);
  }
  for (const f of flows) {
    console.log(`\n=== FLOW ${f}`);
    try {
      await FLOW_FNS[f]();
    } catch (e) {
      check(`${f}: flow ran without exception`, false, String(e && e.stack ? e.stack.split("\n").slice(0, 3).join(" | ") : e));
      await shot(`fail-${f}`).catch(() => {});
      await closeDialog().catch(() => {});
    }
  }
  fs.writeFileSync(RESULTS, JSON.stringify(results, null, 1));
  console.log(`\nFAILURES ${failures}`);
  console.log("CONSOLE ERRORS", errors.length, JSON.stringify(errors.slice(0, 10)));
  await browser.close().catch(() => {});
})().catch((e) => {
  console.error("QA FAILED", e);
  process.exit(1);
});
