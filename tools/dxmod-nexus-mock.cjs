// A local Nexus Mods look-alike for DXMod's end-to-end QA (never the real api.nexusmods.com).
// Usage: node tools/dxmod-nexus-mock.cjs [port]   (default 0 = any free port; prints "MOCK READY <port>")
// - API v1 under /v1: users/validate, games/skyrimspecialedition/mods/<id>, .../files,
//   .../files/<fid>, .../files/<fid>/download_link (free accounts need the nxm key below),
//   mods/updated.json; x-rl-* rate-limit headers on every answer; 401 for any other API key.
// - A download server under /cdn/<mod>/<file>/<name>: real zip archives (a plugin + a big
//   texture), byte ranges, an adjustable slow pace.
// - Control (loopback only): GET /__mock/set?premium=0|1&delay=<ms per chunk>&chunk=<bytes>,
//   GET /__mock/log (requests so far, without header values), GET /__mock/quit.
// Listens on 127.0.0.1 only. The API key and nxm key are FAKE test values.
const http = require("http");
const zlib = require("zlib");
const crypto = require("crypto");

const API_KEY = "e2e-fake-key-NOT-REAL-0001";
const NXM_KEY = "e2e-nxm-key";
const USER_ID = 4242;
const port = Number(process.argv[2] || 0);

const cfg = { premium: false, delay: 0, chunk: 64 * 1024, daily: 19000, hourly: 480 };
const log = [];

/** Minimal TES4 header-only plugin (same as the Rust tests' `tes4`). */
function tes4(masters) {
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
  h.writeUInt16LE(44, 20);
  return Buffer.concat([h, sub]);
}

/** A stored (uncompressed) zip. */
function zip(entries) {
  const locals = [];
  const central = [];
  let offset = 0;
  for (const [name, data] of entries) {
    const n = Buffer.from(name, "utf8");
    const crc = zlib.crc32(data) >>> 0;
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0);
    lh.writeUInt16LE(20, 4);
    lh.writeUInt16LE(0x0800, 6);
    lh.writeUInt16LE(0, 8);
    lh.writeUInt16LE(0, 10);
    lh.writeUInt16LE(0x5b21, 12); // 2025-08-01
    lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(data.length, 18);
    lh.writeUInt32LE(data.length, 22);
    lh.writeUInt16LE(n.length, 26);
    lh.writeUInt16LE(0, 28);
    locals.push(lh, n, data);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0);
    ch.writeUInt16LE(20, 4);
    ch.writeUInt16LE(20, 6);
    ch.writeUInt16LE(0x0800, 8);
    ch.writeUInt16LE(0, 10);
    ch.writeUInt16LE(0, 12);
    ch.writeUInt16LE(0x5b21, 14);
    ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(data.length, 20);
    ch.writeUInt32LE(data.length, 24);
    ch.writeUInt16LE(n.length, 28);
    ch.writeUInt32LE(offset, 42);
    central.push(ch, n);
    offset += 30 + n.length + data.length;
  }
  const cd = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(cd.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

const noise = (bytes, seed) => {
  const out = Buffer.alloc(bytes);
  let block = crypto.createHash("sha256").update(String(seed)).digest();
  for (let i = 0; i < bytes; i += 32) {
    block = crypto.createHash("sha256").update(block).digest();
    block.copy(out, i, 0, Math.min(32, bytes - i));
  }
  return out;
};

const MODS = {
  266: { name: "Mock Roads", version: "1.2", category_id: 51, author: "Mock Author", summary: "[b]Дороги[/b] для проверки DXMod. Это тестовый мод локального мок-сервера." },
  43158: { name: "Lux", version: "4.5.0", category_id: 22, author: "Mock Lux Author", summary: "Lighting overhaul (mock)." },
  1234: { name: "Old Armor", version: "2.0", category_id: 54, author: "Mock Smith", summary: "Armor (mock)." },
};
const t0 = 1763000000;
const FILES = [
  { mod_id: 266, file_id: 1000, name: "Mock Roads", file_name: "Mock Roads-266-1-1.zip", version: "1.1", category_id: 1, data: zip([["MockRoads.esp", tes4(["Skyrim.esm"])], ["textures/mock/roads/noise.dds", noise(6 * 1024 * 1024, 1)]]) },
  { mod_id: 266, file_id: 1001, name: "Mock Roads Extra", file_name: "Mock Roads Extra-266-1-1.zip", version: "1.1", category_id: 3, data: zip([["MockRoadsExtra.esp", tes4(["Skyrim.esm"])], ["textures/mock/extra/noise.dds", noise(8 * 1024 * 1024, 2)]]) },
  { mod_id: 266, file_id: 1002, name: "Mock Roads Big Textures", file_name: "Mock Roads Big-266-1-1.zip", version: "1.1", category_id: 5, data: zip([["textures/mock/big/noise.dds", noise(8 * 1024 * 1024, 3)]]) },
  { mod_id: 266, file_id: 1003, name: "Mock Roads Patch", file_name: "Mock Roads Patch-266-1-2.zip", version: "1.2", category_id: 2, data: zip([["MockRoadsPatch.esp", tes4(["Skyrim.esm", "MockRoads.esp"])]]) },
  // An older file whose CDN path holds the archive name AS IT IS (spaces, Cyrillic, `+`), like
  // the real USSEP 4.3.8a link: `download_link` does not encode it (see `rawName`).
  { mod_id: 266, file_id: 1004, name: "Mock Roads Old", file_name: "Mock Roads Старые дороги+HD-266-1-0.zip", version: "1.0", category_id: 4, rawName: true, data: zip([["MockRoadsOld.esp", tes4(["Skyrim.esm"])], ["textures/mock/old/noise.dds", noise(2 * 1024 * 1024, 4)]]) },
  // Mod 266 is USSEP's Nexus id, so DXMod's starter pack knows it: its file for 1.6.1170 is
  // 733846 (archived). The update check must report THIS file's version as the latest, not the
  // mod version 1.2 (the real USSEP 4.3.9c needs 1.7.99+).
  { mod_id: 266, file_id: 733846, name: "Mock Roads (starter pack file for 1.6.1170)", file_name: "Mock Roads-266-1-1-5.zip", version: "1.1.5", category_id: 7, data: zip([["MockRoads.esp", tes4(["Skyrim.esm"])]]) },
  // Lux's newest file is only for Skyrim 1.7.99+: the update is listed with a warning on 1.6.1170.
  { mod_id: 43158, file_id: 2000, name: "Lux 4.5.0 for Skyrim 1.7.99+", file_name: "Lux-43158-4-5-0.7z", version: "4.5.0", category_id: 1, data: zip([["Lux.esp", tes4(["Skyrim.esm"])]]) },
];

const fileJson = (f) => ({
  file_id: f.file_id,
  name: f.name,
  version: f.version,
  category_id: f.category_id,
  category_name: { 1: "MAIN", 2: "UPDATE", 3: "OPTIONAL", 4: "OLD_VERSION", 5: "MISCELLANEOUS", 7: "ARCHIVED" }[f.category_id],
  is_primary: f.category_id === 1,
  file_name: f.file_name,
  uploaded_timestamp: t0 + f.file_id,
  description: `[b]${f.name}[/b] — тестовый файл мок-сервера.`,
  size_kb: Math.ceil(f.data.length / 1024),
  size_in_bytes: f.data.length,
  mod_version: f.version,
});

function send(res, status, body, headers = {}) {
  const data = Buffer.isBuffer(body) ? body : Buffer.from(JSON.stringify(body));
  res.writeHead(status, { "Content-Type": "application/json", "Content-Length": data.length, Connection: "close", ...headers });
  res.end(data);
}

function rate() {
  return { "x-rl-daily-limit": "20000", "x-rl-daily-remaining": String(cfg.daily), "x-rl-hourly-limit": "500", "x-rl-hourly-remaining": String(cfg.hourly) };
}

function api(req, res, url) {
  if (req.headers["apikey"] !== API_KEY) return send(res, 401, { code: 401, message: "Please provide a valid API Key" }, rate());
  cfg.daily--;
  cfg.hourly--;
  const p = url.pathname;
  if (p === "/v1/users/validate.json")
    return send(res, 200, { user_id: USER_ID, key: "never-echoed", name: "MockUser", is_premium: cfg.premium, is_supporter: cfg.premium, email: "", profile_url: "https://avatars.example.invalid/u.png" }, rate());
  const pre = "/v1/games/skyrimspecialedition/mods/";
  if (!p.startsWith(pre)) return send(res, 404, { code: 404, message: "Not found" }, rate());
  const rest = p.slice(pre.length).replace(/\.json$/, "");
  if (rest === "updated") return send(res, 200, [{ mod_id: 43158, latest_file_update: Math.floor(Date.now() / 1000) - 3600, latest_mod_activity: Math.floor(Date.now() / 1000) - 3600 }], rate());
  const parts = rest.split("/");
  const mod = MODS[parts[0]];
  if (!mod) return send(res, 404, { code: 404, message: "Mod not found" }, rate());
  const modId = Number(parts[0]);
  if (parts.length === 1)
    return send(res, 200, { mod_id: modId, name: mod.name, summary: mod.summary, picture_url: null, category_id: mod.category_id, version: mod.version, endorsement_count: 1234, updated_timestamp: t0, author: mod.author, uploaded_by: mod.author, uploaded_users_profile_url: "https://www.nexusmods.com/users/1", contains_adult_content: false, status: "published", available: true }, rate());
  if (parts.length === 2 && parts[1] === "files") return send(res, 200, { files: FILES.filter((f) => f.mod_id === modId).map(fileJson), file_updates: [] }, rate());
  const file = FILES.find((f) => f.mod_id === modId && f.file_id === Number(parts[2]));
  if (!file) return send(res, 404, { code: 404, message: "File not found" }, rate());
  if (parts.length === 3) return send(res, 200, fileJson(file), rate());
  if (parts.length === 4 && parts[3] === "download_link") {
    if (!cfg.premium) {
      const key = url.searchParams.get("key");
      const expires = Number(url.searchParams.get("expires"));
      if (key !== NXM_KEY || !(expires > Date.now() / 1000))
        return send(res, 403, { code: 403, message: "You don't have permission to get download links from the API without visting nexusmods.com - this is for premium users only." }, rate());
    }
    const host = req.headers.host;
    const name = file.rawName ? file.file_name : encodeURIComponent(file.file_name);
    return send(res, 200, [{ name: "Mock CDN", short_name: "Mock", URI: `http://${host}/cdn/${modId}/${file.file_id}/${name}?token=mock-cdn-token` }], rate());
  }
  return send(res, 404, { code: 404, message: "Not found" }, rate());
}

async function cdn(req, res, url) {
  const [, , mod, fid] = url.pathname.split("/");
  const file = FILES.find((f) => f.mod_id === Number(mod) && f.file_id === Number(fid));
  if (!file) return send(res, 404, { message: "not found" });
  const len = file.data.length;
  const m = /^bytes=(\d+)-/.exec(req.headers.range || "");
  const start = m ? Number(m[1]) : 0;
  if (start >= len) {
    res.writeHead(416, { "Content-Range": `bytes */${len}`, "Content-Length": 0, Connection: "close" });
    return res.end();
  }
  const headers = { "Content-Type": "application/octet-stream", "Content-Length": len - start, "Accept-Ranges": "bytes", Connection: "close" };
  if (m) headers["Content-Range"] = `bytes ${start}-${len - 1}/${len}`;
  res.writeHead(m ? 206 : 200, headers);
  let closed = false;
  res.on("close", () => (closed = true));
  for (let pos = start; pos < len && !closed; pos += cfg.chunk) {
    const ok = res.write(file.data.subarray(pos, Math.min(len, pos + cfg.chunk)));
    if (!ok) await new Promise((r) => res.once("drain", r));
    if (cfg.delay > 0) await new Promise((r) => setTimeout(r, cfg.delay));
  }
  res.end();
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  const entry = { time: new Date().toISOString(), path: url.pathname, query: url.search ? "yes" : "", range: req.headers.range || null, hadApiKey: "apikey" in req.headers };
  if (!url.pathname.startsWith("/__mock/")) log.push(entry);
  res.on("finish", () => (entry.status = res.statusCode));
  if (url.pathname === "/__mock/set") {
    for (const k of ["delay", "chunk"]) if (url.searchParams.has(k)) cfg[k] = Number(url.searchParams.get(k));
    if (url.searchParams.has("premium")) cfg.premium = url.searchParams.get("premium") === "1";
    return send(res, 200, cfg);
  }
  if (url.pathname === "/__mock/log") return send(res, 200, log);
  if (url.pathname === "/__mock/quit") {
    send(res, 200, { bye: true });
    return setTimeout(() => process.exit(0), 50);
  }
  if (url.pathname.startsWith("/v1/")) return api(req, res, url);
  if (url.pathname.startsWith("/cdn/")) return void cdn(req, res, url);
  send(res, 404, { message: "not found" });
});
server.listen(port, "127.0.0.1", () => console.log(`MOCK READY ${server.address().port}`));
