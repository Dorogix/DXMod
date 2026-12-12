// Builds the temporary MO2 instance for the installer end-to-end QA (never touches the owner's build).
// Usage: node tools/dxmod-e2e-fixture.cjs [root]   (default D:\DORYX-ModManager\target-e2e)
// - <root>\instance: ModOrganizer.ini (gamePath = the real Stock Game, read-only use), mods with two
//   sections, a decorated group header («---- ЭКИПИРОВКА ----»), a «Lux»-like mod and «Bodyslide
//   Output» at the bottom, profile Default (MO2 lists);
// - <root>\instance\downloads: 4 real archives (+ .meta) COPIED from the TrueAE downloads folder;
// - <root>\data\settings.json: lastInstance = the temp instance (isolated DXMOD_DATA_DIR).
// The previous <root>\instance and <root>\data are removed first (the wv2 profile is kept).
const fs = require("fs");
const path = require("path");

const root = process.argv[2] || "D:\\DORYX-ModManager\\target-e2e";
const SOURCE_DOWNLOADS = "D:\\TrueAE\\TRUEAE_V54_EXT\\downloads"; // READ-ONLY: copy from it only
const STOCK_GAME = "D:\\TrueAE\\TRUEAE_V54_EXT\\Stock Game"; // read-only use (gamePath)
const LOOT_DIR = "D:\\DORYX-ModManager\\target\\debug\\dxmod-data\\loot"; // masterlist, copied

const ARCHIVES = [
  // plain Data layout: wrapper folder + "data" folder + plugin, non-solid 7z, with .meta
  "Obi's Elven Assassin armor 3BA-154602-1-2-1752186323.7z",
  // FOMOD zip: 5 visible steps, flag-dependent steps, required files + plugin
  "OBody HotSwap - CBPC presets for OBody 127986 1.45 2026-10-29T23-28Z n0oTCmnjj.zip",
  // FOMOD solid 7z, one step
  "RaceMenu Preset Headpart Fix NG 196320 1.0.0 2026-10-22T10-35Z pQ0AZ3L7u.7z",
  // RAR with .meta
  "Wine Duchess (3BA SMP) RUS-158739-1-22-1765613927.rar",
];

const CRLF = "\r\n";
const inst = path.join(root, "instance");
const data = path.join(root, "data");
const mods = path.join(inst, "mods");
const profile = path.join(inst, "profiles", "Default");

function write(p, content) {
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, content);
}

/** Minimal TES4 header (same as the Rust tests' `tes4`). */
function tes4(master, light, masters) {
  const parts = [];
  const hedr = Buffer.alloc(18);
  hedr.write("HEDR", 0, "latin1");
  hedr.writeUInt16LE(12, 4);
  hedr.writeFloatLE(1.71, 6);
  hedr.writeInt32LE(0, 10);
  hedr.writeUInt32LE(0x800, 14);
  parts.push(hedr);
  for (const m of masters) {
    const z = Buffer.concat([Buffer.from(m, "latin1"), Buffer.from([0])]);
    const head = Buffer.alloc(6);
    head.write("MAST", 0, "latin1");
    head.writeUInt16LE(z.length, 4);
    const d = Buffer.alloc(14);
    d.write("DATA", 0, "latin1");
    d.writeUInt16LE(8, 4);
    parts.push(head, z, d);
  }
  const sub = Buffer.concat(parts);
  const h = Buffer.alloc(24);
  h.write("TES4", 0, "latin1");
  h.writeUInt32LE(sub.length, 4);
  h.writeUInt32LE((master ? 1 : 0) | (light ? 1 << 9 : 0), 8);
  h.writeUInt16LE(44, 20);
  return Buffer.concat([h, sub]);
}

function qsPath(p) {
  return p.replace(/\\/g, "\\\\");
}

// ---------------------------------------------------------------- clean
for (const d of [inst, data]) fs.rmSync(d, { recursive: true, force: true });

// ---------------------------------------------------------------- ModOrganizer.ini
write(
  path.join(inst, "ModOrganizer.ini"),
  [
    "[General]",
    "gameName=Skyrim Special Edition",
    "selected_profile=@ByteArray(Default)",
    `gamePath=@ByteArray(${qsPath(STOCK_GAME)})`,
    "version=2.5.2",
    "first_start=false",
    "backup_install=false",
    "game_edition=Steam",
    "",
    "[customExecutables]",
    "size=0",
    "",
    "[Settings]",
    "profile_local_saves=false",
    "",
    "[Plugins]",
    'RootBuilder\\exclusions="Saves,Morrowind.ini,Data,Data Files"',
    "",
  ].join(CRLF),
);
for (const d of ["mods", "downloads", "overwrite"]) fs.mkdirSync(path.join(inst, d), { recursive: true });

// ---------------------------------------------------------------- mods
const meta = (fields) =>
  ["[General]", ...Object.entries(fields).map(([k, v]) => `${k}=${v}`), ""].join(CRLF);
write(path.join(mods, "ОСВЕЩЕНИЕ И ПОГОДА_separator", "meta.ini"), meta({ modid: 0, version: "", color: "@Variant(\\0\\0\\0\\x43\\x1\\xff\\xff\\xc8\\xc8\\x80\\x80\\0\\0)" }));
write(path.join(mods, "БРОНЯ И ОДЕЖДА_separator", "meta.ini"), meta({ modid: 0, version: "" }));
// a decorated group header like TrueAE's «--------------------- АНИМАЦИИ ---------------------»
const HEADER_SEPARATOR = "--------------------- ЭКИПИРОВКА ---------------------_separator";
write(path.join(mods, HEADER_SEPARATOR, "meta.ini"), meta({ modid: 0, version: "" }));
// «Lux»-like lighting mod (+ its patch hub), plugin with masters
write(path.join(mods, "Lux", "Lux.esp"), tes4(false, false, ["Skyrim.esm", "Update.esm"]));
write(path.join(mods, "Lux", "meshes", "lux", "lamp01.nif"), "lux lamp");
write(path.join(mods, "Lux", "textures", "lux", "lamp01.dds"), "lux tex");
write(path.join(mods, "Lux", "meta.ini"), meta({ modid: 43158, version: "4.4.9", category: '"0,"', installationFile: "Lux 4.4.9.7z" }));
write(path.join(mods, "Lux - Patch Hub", "Lux - Patch Hub.esp"), tes4(false, false, ["Skyrim.esm", "Lux.esp"]));
write(path.join(mods, "Lux - Patch Hub", "meta.ini"), meta({ modid: 43158, version: "1.0" }));
// armor mod in the second section
write(path.join(mods, "Old Armor", "OldArmor.esp"), tes4(false, false, ["Skyrim.esm"]));
write(path.join(mods, "Old Armor", "meshes", "armor", "old", "cuirass_0.nif"), "old armor 0");
write(path.join(mods, "Old Armor", "meshes", "armor", "old", "cuirass_1.nif"), "old armor 1");
write(path.join(mods, "Old Armor", "textures", "armor", "old", "cuirass.dds"), "old armor tex");
write(path.join(mods, "Old Armor", "meta.ini"), meta({ modid: 1234, version: "2.0" }));
// generator output at the very bottom (BodySlide builds over the armor meshes)
write(path.join(mods, "Bodyslide Output", "meshes", "armor", "old", "cuirass_0.nif"), "built 0");
write(path.join(mods, "Bodyslide Output", "meshes", "armor", "old", "cuirass_1.nif"), "built 1");
write(path.join(mods, "Bodyslide Output", "meshes", "actors", "character", "character assets", "femalebody_0.nif"), "body 0");

// ---------------------------------------------------------------- profile (MO2 format)
const HEADER = "# This file was automatically generated by Mod Organizer.";
// modlist.txt: top line = highest priority (UI bottom)
write(
  path.join(profile, "modlist.txt"),
  [
    HEADER,
    "+Bodyslide Output",
    "+Old Armor",
    "-БРОНЯ И ОДЕЖДА_separator",
    `-${HEADER_SEPARATOR}`,
    "+Lux - Patch Hub",
    "+Lux",
    "-ОСВЕЩЕНИЕ И ПОГОДА_separator",
    "",
  ].join(CRLF),
);
write(
  path.join(profile, "plugins.txt"),
  ["# This file was automatically generated by Mod Organizer.", "*Lux.esp", "*Lux - Patch Hub.esp", "*OldArmor.esp", ""].join(CRLF),
);
write(
  path.join(profile, "loadorder.txt"),
  [HEADER, "Skyrim.esm", "Update.esm", "Lux.esp", "Lux - Patch Hub.esp", "OldArmor.esp", ""].join(CRLF),
);
write(path.join(profile, "settings.ini"), ["[General]", "LocalSaves=false", "LocalSettings=true", "AutomaticArchiveInvalidation=false", ""].join(CRLF));
write(path.join(profile, "Skyrim.ini"), ["[General]", "sLanguage=RUSSIAN", "", "[Archive]", "bInvalidateOlderFiles=1", ""].join(CRLF));
write(path.join(profile, "SkyrimPrefs.ini"), ["[Display]", "fGamma=1.0000", ""].join(CRLF));
write(path.join(profile, "SkyrimCustom.ini"), "");

// ---------------------------------------------------------------- downloads (copy only)
for (const a of ARCHIVES) {
  const src = path.join(SOURCE_DOWNLOADS, a);
  fs.copyFileSync(src, path.join(inst, "downloads", a), fs.constants.COPYFILE_EXCL);
  if (fs.existsSync(src + ".meta")) fs.copyFileSync(src + ".meta", path.join(inst, "downloads", a + ".meta"), fs.constants.COPYFILE_EXCL);
}

// ---------------------------------------------------------------- isolated DXMod data
fs.mkdirSync(data, { recursive: true });
fs.writeFileSync(
  path.join(data, "settings.json"),
  JSON.stringify({ version: 1, lastInstance: inst, recentInstances: [inst], instances: {} }, null, 2),
);
if (fs.existsSync(LOOT_DIR)) fs.cpSync(LOOT_DIR, path.join(data, "loot"), { recursive: true });

console.log("instance:", inst);
for (const f of fs.readdirSync(path.join(inst, "downloads"))) console.log("  downloads/" + f, fs.statSync(path.join(inst, "downloads", f)).size);
