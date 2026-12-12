import { ROOT_PATH } from './contract';
import type { DedupGroup, DxApi, FileOrigins, MeshPart, MeshPreview, ModRow, TextureInfo, TexturePreview, TextureView,
  VDataEntry, VDataFilters, VDataOrigin, VDataStatus, VDataWinner } from './contract';
import { unavailableVData } from './vdataCompat';

type Methods = Pick<DxApi, 'getVDataStatus' | 'listVData' | 'searchVData' | 'getFileOrigins' | 'compareOrigins' |
  'getTexturePreview' | 'getConflictPreview' | 'getMeshPreview' | 'revealVDataFile' | 'onVData'>;
export const normalizeDataPath = (path: string) => path.replace(/\//g, '\\').replace(/^\\|\\$/g, '').toLowerCase();
const n = normalizeDataPath;
const GRASS = 78378;

/** Browser-only fixtures. Large folders are generated per page; PNGs and binary buffers use blob URLs,
 * the browser equivalent of the real core's dxpreview protocol. No base64 crosses the API. */
export function createVDataMock(readMods: () => ModRow[], profile: () => string, key: () => string) {
  const custom = new Map<string, VDataOrigin[]>();
  const compared = new Set<string>();
  const dedupPaths = new Set<string>(), linkedPaths = new Set<string>();
  let stamp = '', generation = 0;
  const urls = new Map<string, string>();
  const modCache = new Map<string, ModRow>();
  const subscribers = new Set<(s: VDataStatus) => void>();
  const refresh = () => {
    if (stamp === key()) return;
    stamp = key(); generation++; compared.clear(); custom.clear(); modCache.clear(); dedupPaths.clear(); linkedPaths.clear();
    urls.forEach(url => URL.revokeObjectURL(url)); urls.clear();
  };
  const mod = (name: string) => {
    if (!modCache.has(name)) modCache.set(name, readMods().find(m => !m.isSeparator && m.name.toLowerCase().includes(name.toLowerCase())) ?? readMods().find(m => !m.isSeparator)!);
    return modCache.get(name)!;
  };
  const winner = (name: string): VDataWinner => {
    const m = mod(name); return { kind: 'mod', modId: m.id, name: m.displayName, archive: null };
  };
  const archive: VDataWinner = { kind: 'archive', modId: null, name: 'Файлы игры (Data)', archive: 'Skyrim - Textures0.bsa' };
  const grass = (i: number): VDataEntry => file(`grass\\tamriel.${String(i).padStart(5, '0')}.cgid`, winner('Seasonal Grass'), i < 17 ? 'loose' : 'none', 112640 + i % 96 * 1024);
  function file(path: string, from = winner('SMIM Quality'), conflict: VDataEntry['conflict'] = 'loose', sizeBytes = 22369621): VDataEntry {
    path = n(path);
    return { name: path.split('\\').slice(-1)[0]!, path, isFolder: false, files: 1, conflicts: conflict === 'none' ? 0 : 1,
      kind: /\.dds$/.test(path) ? 'texture' : /\.nif$/.test(path) ? 'mesh' : /\.pex$|\.psc$/.test(path) ? 'script' : /\.fuz$/.test(path) ? 'sound' : /\.bsa$/.test(path) ? 'archive' : 'other',
      sizeBytes, winner: from, providers: conflict === 'none' ? 1 : 3, conflict, identical: null };
  }
  const fixtures = () => [
    file('textures\\clutter\\smim\\smim_upperchest.dds'),
    file('textures\\clutter\\smim\\smim_upperchest_n.dds'),
    file('textures\\clutter\\smim\\identical.dds'),
    file('textures\\sky\\skyrimgalaxy.dds', winner('Stars'), 'loose', 33554432),
    file('textures\\sky\\clouds.dds', winner('Rally'), 'over-archive'),
    file('textures\\sky\\clouds_wide.dds', winner('Rally'), 'loose'),
    file('textures\\sky\\aurora.dds', archive, 'archives', 2796202),
    file('textures\\sky\\stars.dds', winner('Stars'), 'none', 5592405),
    file('textures\\sky\\stars_n.dds', winner('Stars'), 'none', 5592405),
    file('textures\\cubemaps\\gold.dds', archive, 'none', 32768),
    file('meshes\\clutter\\chest.nif', winner('PGpatcher'), 'loose', 146432),
    file('meshes\\clutter\\chest_le.nif', winner('Static Mesh'), 'none', 73472),
    file('meshes\\effects\\particles.nif', archive, 'none', 2048),
    file('scripts\\aaa_formlistaddspellonequipscript.pex', winner('Clavicus'), 'loose', 3480),
    file('sound\\voice\\skyrim.esm\\dialogue.fuz', { ...archive, archive: 'UHDAP - ru0.bsa' }, 'archives', 14208),
    file(`${ROOT_PATH}\\skse64_loader.exe`, winner('SKSE'), 'none', 234496),
    file(`${ROOT_PATH}\\d3dx9_42.dll`, winner('Engine Fixes'), 'loose', 108544),
    file('skyrim.esm', { kind: 'game', modId: null, name: 'Файлы игры (Data)', archive: null }, 'none', 249646977),
    file('skse\\plugins\\enginefixes.toml', { kind: 'overwrite', modId: null, name: 'Overwrite', archive: null }, 'none', 4096),
  ];
  function allFiles() {
    const files = new Map(fixtures().map(f => [f.path, f]));
    custom.forEach((origins, path) => files.set(path, file(path, origins[0], 'loose', origins[0].sizeBytes)));
    return [...files.values()];
  }
  const origin = (from: VDataWinner, path: string, i: number, size: number): VDataOrigin => ({ ...from,
    ref: `v${generation}:${path}:${i}`, loadedBy: from.kind === 'archive' ? from.modId === null ? null : 'SMIM-SE-Merged-All.esp' : null,
    sizeBytes: size, packed: from.kind === 'archive', modified: from.kind === 'archive' ? null : '2026-11-16T18:41:00Z',
    wins: i === 0, sameAsWinner: null });
  function copies(entry: VDataEntry): VDataOrigin[] {
    if (custom.has(entry.path)) return custom.get(entry.path)!;
    const first = origin(entry.winner!, entry.path, 0, entry.sizeBytes!);
    if (entry.conflict === 'none') return [first];
    const second = origin(entry.conflict === 'archives' || entry.conflict === 'over-archive' ? archive : winner('Static Mesh'), entry.path, 1, /identical/.test(entry.path) ? entry.sizeBytes! : Math.floor(entry.sizeBytes! / 8));
    return [first, second, origin({ ...archive, archive: 'SMIM.bsa', modId: mod('Static Mesh').id, name: mod('Static Mesh').displayName }, entry.path, 2, 2796202)];
  }
  function matches(entry: VDataEntry, opts: VDataFilters) {
    return (!opts.onlyConflicts || entry.conflicts > 0) && (!opts.kinds?.length || opts.kinds.includes(entry.kind!)) &&
      (!opts.extensions?.length || opts.extensions.some(ext => entry.path.endsWith(ext.toLowerCase()))) &&
      (opts.modId == null || copies(entry).some(o => o.modId === opts.modId)) &&
      (opts.source !== 'loose' || copies(entry).some(o => o.kind !== 'archive')) &&
      (opts.source !== 'archives' || copies(entry).some(o => o.kind === 'archive'));
  }
  const status = (): VDataStatus => {
    refresh(); const scenario = new URLSearchParams(location.search).get('vdata');
    if (scenario === 'legacy') return unavailableVData();
    return { generation, profile: profile(), state: 'ready', archiveLayer: scenario === 'building' ? 'building' : 'ready',
      files: 1259781, looseFiles: 855344, archiveFiles: 404437, folders: 32960, conflicts: 41669,
      archives: { loaded: 487, notLoaded: ['Skyrim - Voices_en0.bsa', 'MarketplaceTextures.bsa', 'Glorious Windstad Manor Modern - MeshScript.bsa', 'Glorious Windstad Manor Modern - Textures.bsa'], missingInIni: ['Skyrim - Voices_ru0.bsa', 'Skyrim - Patch.bsa'] }, builtMs: 615, message: null };
  };
  const check = () => { refresh(); if (new URLSearchParams(location.search).get('vdata') === 'legacy') throw new Error(unavailableVData().message!); };
  async function getFileOrigins(path: string): Promise<FileOrigins> {
    check(); path = n(path);
    const entry = allFiles().find(f => f.path === path) ?? (path.startsWith('grass\\') ? grass(Number(path.match(/\d+/)?.[0] ?? 0)) : null);
    if (!entry) throw new Error('Файл не найден в текущей карте файлов.');
    return { generation, path, kind: entry.kind!, origins: copies(entry).map(o => ({ ...o, sameAsWinner: linkedPaths.has(path) ? true : compared.has(path) ? o.wins || path.includes('identical') || dedupPaths.has(path) : null })),
      note: path.startsWith(ROOT_PATH) ? 'Файлы из папок Root модов. На время игры DXMod кладёт их рядом с SkyrimSE.exe.' : entry.winner?.kind === 'overwrite' ? 'Overwrite — файлы, созданные игрой и программами. Он важнее всех модов.' : entry.conflict === 'over-archive' ? 'Отдельные файлы всегда важнее архивов — так задумано игрой.' : null,
      preview: entry.kind === 'texture' || entry.kind === 'mesh' ? entry.kind : null };
  }
  function textureInfo(path: string, index: number): TextureInfo {
    if (path.includes('identical') || dedupPaths.has(n(path))) index = 0;
    const normal = /_(n|msn)\.dds$/.test(path), cube = path.includes('cubemaps');
    const width = cube ? 32 : index ? 2048 : 4096, height = path.includes('wide') && !index ? width / 2 : width;
    return { width, height, format: index ? 'BC1' : 'BC7', formatLabel: index ? 'BC1 — сжатая, без альфы' : 'BC7 — сжатая, с альфой', srgb: !normal, mips: cube ? 6 : index ? 12 : 13,
      cubemap: cube, layers: cube ? 6 : 1, sizeBytes: index ? 2796202 : 22369621, role: normal ? 'normal' : cube ? 'env' : 'diffuse', supported: true };
  }
  async function png(path: string, index: number, view: TextureView): Promise<string> {
    if (path.includes('identical') || dedupPaths.has(n(path))) index = 0;
    const cacheKey = `png:${path}:${index}:${view}`;
    if (urls.has(cacheKey)) return urls.get(cacheKey)!;
    const canvas = document.createElement('canvas'); canvas.width = 256; canvas.height = path.includes('cubemaps') ? 192 : path.includes('wide') && !index ? 128 : 256;
    const ctx = canvas.getContext('2d')!;
    const pixels = ctx.createImageData(canvas.width, canvas.height);
    for (let y = 0; y < canvas.height; y++) for (let x = 0; x < canvas.width; x++) {
      const i = (y * canvas.width + x) * 4, grain = Math.sin(x * .19 + Math.sin(y * .2) * 2) * 20 + Math.cos(y * .18) * 14;
      const seam = x % 64 < 3 || y % 48 < 3;
      if (path.includes('cubemaps')) {
        const col = Math.floor(x / 64), row = Math.floor(y / 64);
        if (row !== 1 && col !== 1) continue;
        pixels.data.set([70 + col * 35, 90 + row * 45, 180 - col * 18, 255], i); continue;
      }
      let rgb = /_(n|msn)\.dds$/.test(path) ? [128 + grain, 128 + grain / 2, 244] : path.includes('sky') ? [28 + grain / 2, 48 + grain / 2, 88 + grain] : [139 + grain - index * 32, 102 + grain - index * 18, 61 + grain];
      if (seam && !path.includes('sky')) rgb = rgb.map(c => c * .55);
      const alpha = Math.round(100 + (Math.sin(x * .04) + 1) * 77);
      if (view === 'alpha') rgb = [alpha, alpha, alpha];
      if (view === 'relief') { const shade = 120 + grain * 3; rgb = [shade, shade, shade]; }
      if (['r', 'g', 'b'].includes(view)) { const c = rgb[['r', 'g', 'b'].indexOf(view)]; rgb = [c, c, c]; }
      pixels.data.set([...rgb.map(v => Math.min(255, Math.max(0, v))), view === 'rgba' ? alpha : 255], i);
    }
    ctx.putImageData(pixels, 0, 0);
    if (path.includes('sky') && view === 'rgb') { ctx.fillStyle = '#f8edce'; for (let i = 0; i < 110; i++) { const x = (i * 73 + index * 17) % 256, y = (i * 131) % 256; ctx.fillRect(x, y, i % 17 ? 1 : 3, i % 17 ? 1 : 3); } }
    const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob(b => b ? resolve(b) : reject(new Error('Не удалось создать превью')), 'image/png'));
    const url = URL.createObjectURL(blob); urls.set(cacheKey, url); return url;
  }
  async function getTexturePreview(path: string, ref: string, _size: number, opts?: { view?: TextureView }): Promise<TexturePreview> {
    const origins = await getFileOrigins(path), index = origins.origins.findIndex(o => o.ref === ref);
    if (index < 0) throw new Error('Карта файлов обновилась. Выберите файл снова.');
    const view = opts?.view ?? 'rgb', info = textureInfo(n(path), index);
    return { info, url: await png(n(path), index, view), width: 256, height: info.cubemap ? 192 : info.height / info.width * 256, mipShown: 4, view,
      note: info.cubemap ? 'Кубическая карта: 6 граней развёрнуты крестом.' : 'Для просмотра взята уменьшенная копия. Демонстрационные данные.' };
  }
  async function getMeshPreview(path: string, ref: string): Promise<MeshPreview> {
    const origins = await getFileOrigins(path), index = origins.origins.findIndex(o => o.ref === ref);
    if (index < 0) throw new Error('Карта файлов обновилась. Выберите файл снова.');
    const particlesOnly = path.includes('particles'), le = path.includes('_le');
    const parts: MeshPart[] = []; const chunks: Uint8Array[] = []; let offset = 0;
    const append = (array: Float32Array | Uint32Array): [number, number] => { const span: [number, number] = [offset, array.byteLength]; chunks.push(new Uint8Array(array.buffer)); offset += array.byteLength; return span; };
    const scale = index ? .8 : 1;
    if (!particlesOnly) for (let side = 0; side < 2; side++) {
      const positions = side === 0 ? [-1,-.7,0, 1,-.7,0, 1,.7,0, -1,.7,0, -1,-.7,1.4, 1,-.7,1.4, 1,.7,1.4, -1,.7,1.4] : [-1.4,-1,0, 1.4,-1,0, 1.4,1,0, -1.4,1,0];
      const indices = side === 0 ? [0,2,1,0,3,2,4,5,6,4,6,7,0,1,5,0,5,4,1,2,6,1,6,5,2,3,7,2,7,6,3,0,4,3,4,7] : [0,1,2,0,2,3];
      const pos = append(new Float32Array(positions.map(v => v * scale))), uv = append(new Float32Array(Array.from({ length: positions.length / 3 }, (_, i) => [i % 2, Math.floor(i / 2) % 2]).flat()));
      parts.push({ name: side ? 'Основание' : 'Сундук', block: le ? 'NiTriShape' : 'BSTriShape', vertices: positions.length / 3, triangles: indices.length / 3, skinned: false,
        positions: pos, normals: null, uvs: uv, indices: append(new Uint32Array(indices)), diffuse: { slot: 0, path: 'textures\\clutter\\smim\\smim_upperchest.dds', resolvedPath: 'textures\\clutter\\smim\\smim_upperchest.dds', origin: winner('SMIM Quality'), url: await png('chest.dds', index, 'rgb') },
        normalMap: null, alpha: 'opaque', alphaThreshold: null, doubleSided: true, effectShader: false });
    }
    const cacheKey = `mesh:${path}:${index}`;
    if (!urls.has(cacheKey) && !particlesOnly) { const buffer = new Uint8Array(offset); let at = 0; chunks.forEach(c => { buffer.set(c, at); at += c.length; }); urls.set(cacheKey, URL.createObjectURL(new Blob([buffer], { type: 'application/octet-stream' }))); }
    return { geometryUrl: urls.get(cacheKey) ?? null, parts, info: { format: le ? 'le' : 'sse', bsVersion: le ? 83 : 100, blocks: 12, parts: parts.length,
      vertices: parts.reduce((s, p) => s + p.vertices, 0), triangles: parts.reduce((s, p) => s + p.triangles, 0), bounds: particlesOnly ? null : { min: [-1.4,-1,0], max: [1.4,1,1.4] },
      skipped: [{ type: particlesOnly ? 'NiParticleSystem' : 'bhkCollisionObject', count: 1, reason: particlesOnly ? 'Частицы не рисуются' : 'Коллизия не рисуется' }], particlesOnly, hasCollision: !particlesOnly },
      note: particlesOnly ? 'В этом меше только частицы (эффекты) — их DXMod не рисует.' : le ? 'Меш сохранён в формате Skyrim LE. Просмотр работает; совместимость с SE проверяется перед запуском.' : null };
  }
  const api: Methods = {
    async getVDataStatus() { return status(); },
    async listVData(path, opts) {
      check(); path = n(path); const limit = Math.min(500, Math.max(1, opts.limit));
      let entries: VDataEntry[], total: number;
      if (path === 'grass') {
        const filtered = opts.onlyConflicts || opts.modId != null || opts.kinds?.length || opts.extensions?.length || opts.source && opts.source !== 'all' || opts.sort && opts.sort !== 'name';
        if (filtered) {
          entries = Array.from({ length: GRASS }, (_, i) => grass(i)).filter(f => matches(f, opts));
          if (opts.sort && opts.sort !== 'name') entries.sort((a, b) => opts.sort === 'size' ? a.sizeBytes! - b.sizeBytes! : opts.sort === 'providers' ? a.providers - b.providers : a.winner!.name.localeCompare(b.winner!.name));
          if (opts.desc) entries.reverse(); total = entries.length; entries = entries.slice(opts.offset, opts.offset + limit);
        } else { total = GRASS; entries = Array.from({ length: Math.max(0, Math.min(limit, GRASS - opts.offset)) }, (_, i) => grass(opts.desc ? GRASS - 1 - opts.offset - i : opts.offset + i)); }
      } else {
        const prefix = path ? `${path}\\` : '', folders = new Map<string, VDataEntry>(); entries = [];
        for (const f of allFiles()) {
          if (!path && f.path.startsWith(ROOT_PATH) || !f.path.startsWith(prefix) || !matches(f, opts)) continue;
          const rest = f.path.slice(prefix.length), first = rest.split('\\')[0];
          if (!rest.includes('\\')) entries.push(f);
          else { const folder = folders.get(first) ?? { ...f, name: first, path: prefix + first, isFolder: true, kind: null, winner: null, sizeBytes: null, providers: 0, conflict: 'none' as const, files: 0, conflicts: 0 };
            folder.files++; folder.conflicts += f.conflicts; folders.set(first, folder); }
        }
        if (!path && matches(grass(0), opts)) folders.set('grass', { ...grass(0), name: 'grass', path: 'grass', isFolder: true, files: GRASS, conflicts: 17, kind: null, sizeBytes: null, winner: null, providers: 0, conflict: 'none' });
        entries = [...folders.values(), ...entries].sort((a, b) => Number(b.isFolder) - Number(a.isFolder) || (opts.desc ? -1 : 1) * (opts.sort === 'size' ? (a.sizeBytes ?? 0) - (b.sizeBytes ?? 0) : opts.sort === 'providers' ? a.providers - b.providers : opts.sort === 'winner' ? (a.winner?.name ?? '').localeCompare(b.winner?.name ?? '') : a.name.localeCompare(b.name)));
        total = entries.length; entries = entries.slice(opts.offset, opts.offset + limit);
      }
      return { generation, folder: { path, name: path.split('\\').slice(-1)[0] || 'Data', children: path === 'grass' ? GRASS : total, files: path === 'grass' ? GRASS : path ? total : 1259781, conflicts: path === 'grass' ? 17 : path ? entries.reduce((s, f) => s + f.conflicts, 0) : 41669, bytes: 463000000000 }, total, offset: opts.offset, entries, building: false };
    },
    async searchVData(query, opts) {
      check(); const escaped = n(query).replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.');
      const re = new RegExp(escaped, 'i'); let total = 0; const entries: VDataEntry[] = [], limit = Math.min(1000, opts.limit);
      const take = (f: VDataEntry) => { if ((!opts.under || f.path.startsWith(n(opts.under) + '\\')) && re.test(f.path) && matches(f, opts)) { total++; if (entries.length < limit) entries.push(f); } };
      allFiles().filter(f => opts.under === ROOT_PATH || !f.path.startsWith(ROOT_PATH)).forEach(take);
      if (!opts.under || opts.under === 'grass') for (let i = 0; i < GRASS; i++) take(grass(i));
      return { generation, total, capped: total > entries.length, entries };
    },
    getFileOrigins,
    async compareOrigins(path) { check(); await new Promise(resolve => setTimeout(resolve, 120)); compared.add(n(path)); return getFileOrigins(path); },
    getTexturePreview,
    async getConflictPreview(path, a, b, size) {
      const origins = await getFileOrigins(path), first = origins.origins.find(o => o.ref === a) ?? origins.origins[0], second = origins.origins.find(o => o.ref === b) ?? origins.origins[1] ?? first;
      const textures = origins.preview === 'texture' ? await Promise.all([getTexturePreview(path, first.ref, size), getTexturePreview(path, second.ref, size)]) as [TexturePreview, TexturePreview] : null;
      const ai = textures?.[0].info, bi = textures?.[1].info;
      return { path: n(path), kind: origins.preview ?? 'other', a: first, b: second, identical: linkedPaths.has(n(path)) ? true : compared.has(n(path)) ? n(path).includes('identical') || dedupPaths.has(n(path)) : null,
        textures, sizesDiffer: !!ai && !!bi && (ai.width !== bi.width || ai.height !== bi.height), aspectDiffers: !!ai && !!bi && ai.width / ai.height !== bi.width / bi.height,
        formatsDiffer: ai?.format !== bi?.format, summary: ai && bi ? `${ai.width}×${ai.height} ${ai.format} против ${bi.width}×${bi.height} ${bi.format}` : 'Сравнение геометрии' };
    },
    getMeshPreview,
    async revealVDataFile(path, ref) { const origins = await getFileOrigins(path); if (!origins.origins.some(o => o.ref === ref)) throw new Error('Копия больше недоступна'); },
    onVData(cb) { subscribers.add(cb); queueMicrotask(() => { if (subscribers.has(cb)) cb(status()); }); return () => { subscribers.delete(cb); }; },
  };
  return { api, changed() { refresh(); subscribers.forEach(cb => cb(status())); },
    addDedupGroups(groups: DedupGroup[]) {
      refresh();
      for (const g of groups) {
        const paths = new Map<string, typeof g.members>();
        g.members.filter(m => m.enabled).forEach(m => { const path = n(m.path); paths.set(path, [...paths.get(path) ?? [], m]); });
        paths.forEach((members, path) => {
          dedupPaths.add(path); if (members.filter(m => m.linked).length > 1) linkedPaths.add(path); else linkedPaths.delete(path);
          custom.set(path, [...members].sort((a, b) => Number(b.wins) - Number(a.wins)).map((m, i) => origin({ kind: 'mod', modId: m.modId, name: m.mod, archive: null }, path, i, g.sizeBytes)));
        });
      }
    },
    addConflict(path: string, self: ModRow, other: ModRow, wins: boolean) { refresh(); path = n(path); const from = (m: ModRow): VDataWinner => ({ kind: 'mod', modId: m.id, name: m.displayName, archive: null }); custom.set(path, [origin(from(wins ? self : other), path, 0, 22369621), origin(from(wins ? other : self), path, 1, 2796202)]); } };
}
