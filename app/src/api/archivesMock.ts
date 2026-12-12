import type { ArchiveCheck, ArchiveEntry, ArchiveList, ArchiveRow, DxApi, ExtractSelection, ModRow, TaskInfo } from './contract';
import { unavailableArchives, archivesUnavailable } from './archivesCompat';

type Methods = Pick<DxApi, 'listArchives' | 'listArchive' | 'searchArchives' | 'previewArchiveEntry' | 'checkArchive' | 'planExtract' | 'extractArchive' | 'cancelArchiveTask' | 'pickExtractFolder' | 'revealArchive' | 'onArchives'>;
const GB = 1073741824, copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise<void>(r => setTimeout(r, ms));
const clean = (s: string) => s.replace(/\//g, '\\').replace(/^\\|\\$/g, '').toLowerCase();
const samples = ['textures\\sky\\aurora.dds', 'meshes\\clutter\\chest.nif', 'docs\\readme.txt', 'scripts\\source\\dragonborn.psc', 'textures\\clutter\\smim\\smim_upperchest_n.dds'];

/** The measured NO-LORE census: 499 BSA / 656,987 entries; BA2 and corruption are explicit QA scenarios.
 * Large directories generate only the requested page. All operations stay in browser memory. */
export function createArchivesMock(bridge: { mods: () => ModRow[]; profile: () => string; key: () => string; vdata: Pick<DxApi, 'getFileOrigins' | 'getTexturePreview' | 'getMeshPreview'>; task: (task: TaskInfo) => void; blocked: () => string | null; created: (name: string, source: ArchiveRow, bytes: number) => number }): Methods {
  const listeners = new Set<(s: ArchiveList) => void>();
  let state: ArchiveList = unavailableArchives(), key = '', generation = 0, running = false, cancelled = false;
  const scenario = () => new URLSearchParams(location.search).get('archives');
  function refresh() {
    if (key === bridge.key()) return;
    key = bridge.key(); generation++;
    const mods = bridge.mods().filter(m => !m.isSeparator);
    const rows: ArchiveRow[] = [];
    const add = (name: string, status: ArchiveRow['state'], origin?: string, files = 800) => {
      const mod = mods.find(m => m.name === origin || m.displayName === origin) ?? mods[rows.length % mods.length];
      const game = origin === 'Файлы игры (Data)';
      const order = status === 'loaded' ? rows.filter(r => r.state === 'loaded').length + 1 : null;
      rows.push({ id: `a${generation}-${rows.length}`, name, modId: game ? null : mod?.id ?? null, origin: origin ?? mod?.displayName ?? 'Ресурсы мода', state: status,
        loadedBy: status === 'loaded' && !game ? name.replace(/(?: - Textures)?\.bsa$/i, '.esp') : null, loadOrder: order,
        shadowedBy: status === 'shadowed' ? name.startsWith('Lux') ? 'Lux Via meshes update' : 'Midnight Sun - Update' : null,
        format: 'bsa', version: 105, compressed: rows.length < 183, embedNames: rows.length < 24, files, folders: 8,
        sizeBytes: Math.round(files * 164252), sharedEntries: 0, scripts: rows.length < 249 ? 18 : 0, hiddenByLoose: status === 'loaded' ? 12 : null, problem: null, check: null });
    };
    for (const name of ['Animations', 'Interface', 'Meshes0', 'Meshes1', 'Misc', 'Shaders', 'Sounds', 'Textures0', 'Textures1', 'Textures2', 'Textures3', 'Textures4', 'Textures5', 'Textures6', 'Textures7', 'Voices_ru1']) add(`Skyrim - ${name}.bsa`, 'loaded', 'Файлы игры (Data)');
    add('BSHeartland - Textures.bsa', 'loaded', 'Beyond Skyrim - Bruma', 18128);
    add('3DNPC.bsa', 'loaded', 'Interesting NPCs', 42060);
    add('BSHeartland.bsa', 'loaded', 'Beyond Skyrim - Bruma', 30036);
    add('Midnight Sun - Textures.bsa', 'loaded', 'Midnight Sun', 1430);
    add('Lux Via.bsa', 'loaded', 'Lux Via meshes update', 320);
    add('Midnight Sun - Update.bsa', 'loaded', 'Midnight Sun - Update', 80);
    while (rows.length < 487) { const m = mods[(rows.length - 22) % mods.length]; add(`${m?.name ?? 'Resources'}${rows.some(r => r.name === `${m?.name}.bsa`) ? ' - Textures' : ''}.bsa`, 'loaded'); }
    add('Skyrim - Voices_en0.bsa', 'not-loaded', 'Файлы игры (Data)', 75408);
    add('MarketplaceTextures.bsa', 'not-loaded', 'Creation Club', 112);
    add('Glorious Windstad Manor Modern - MeshScript.bsa', 'not-loaded', 'Glorious Windstad Manor Modern', 50);
    add('Glorious Windstad Manor Modern - Textures.bsa', 'not-loaded', 'Glorious Windstad Manor Modern', 120);
    add('Lux Via.bsa', 'shadowed', 'Lux - Via', 320);
    add('Midnight Sun - Update.bsa', 'shadowed', 'Midnight Sun', 80);
    for (const name of ['TheCleaner', 'UnreadBooksGlow', 'LootandDegradation', 'LootandDegradation - Textures', 'DU01DagothUrFollower', 'DU01DagothUrFollower - Textures']) add(`${name}.bsa`, 'disabled-mod', name.split(' - ')[0], 40);
    const remaining = 656987 - rows.reduce((s, r) => s + r.files, 0);
    for (let i = 22; i < 487; i++) rows[i].files += Math.floor(remaining / 465) + (i - 22 < remaining % 465 ? 1 : 0);
    rows.forEach(r => { r.sizeBytes = Math.min(Math.round(1.9 * GB), r.files * 195000); });
    rows[16].sizeBytes = Math.round(1.99 * GB); rows[17].sizeBytes = Math.round(1.97 * GB);
    const flexible = rows.filter((_, i) => i !== 16 && i !== 17 && i !== 487), fixedBytes = rows[16].sizeBytes + rows[17].sizeBytes + rows[487].sizeBytes;
    const scale = (100.5 * GB - fixedBytes) / flexible.reduce((n, r) => n + r.sizeBytes, 0);
    flexible.forEach(r => { r.sizeBytes = Math.round(r.sizeBytes * scale); });
    rows[19].sharedEntries = 900;
    for (let i = 20; i < 48; i++) rows[i].sharedEntries = 36;
    rows[20].sharedEntries += 20;
    if (scenario() === 'ba2') { add('Fallout4 - Textures.ba2', 'other-game', 'Демонстрация другого формата', 240); Object.assign(rows[499], { format: 'ba2', version: 1, problem: 'Архив Fallout 4/Starfield (BA2). Skyrim SE такие не загружает' }); }
    state = { generation, profile: bridge.profile(), archives: rows, missingInIni: ['Skyrim - Voices_ru0.bsa', 'Skyrim - Patch.bsa'], building: false };
  }
  const emit = () => listeners.forEach(cb => cb(copy(state)));
  const guard = () => { refresh(); if (scenario() === 'legacy') throw new Error(archivesUnavailable); };
  const row = (id: string) => { guard(); const r = state.archives.find(r => r.id === id); if (!r) throw new Error('Список архивов устарел. Выберите архив снова.'); return r; };
  const supported = (r: ArchiveRow) => { if (r.format === 'ba2') throw new Error(r.problem!); };
  const pathAt = (r: ArchiveRow, i: number) => r.name === 'Skyrim - Voices_en0.bsa' ? `sound\\voice\\skyrim.esm\\dialogue_${String(i).padStart(5, '0')}.fuz` : samples[i] ?? `textures\\archive\\asset_${String(i).padStart(6, '0')}.dds`;
  function entry(r: ArchiveRow, path: string, folder = false, files = 1): ArchiveEntry {
    const kind = /\.dds$/.test(path) ? 'texture' : /\.nif$/.test(path) ? 'mesh' : /\.p[es][xc]$/.test(path) ? 'script' : /\.fuz$/.test(path) ? 'sound' : 'other';
    const hidden = r.state === 'loaded' && path === samples[0];
    const generated = path.startsWith('textures\\archive\\');
    return { path, name: path.split('\\').pop()!, isFolder: folder, files, storedBytes: folder ? files * 128000 : generated ? 128000 : kind === 'texture' ? 2796202 : 64000, unpackedBytes: folder ? files * 192000 : generated ? 192000 : kind === 'texture' ? 5592405 : 128000,
      packed: r.compressed, kind: folder ? null : kind, state: folder ? null : r.state !== 'loaded' ? 'unused' : hidden ? 'hidden-by-loose' : path === samples[1] ? 'hidden-by-archive' : 'used',
      winner: hidden ? { kind: 'mod', name: 'Rally', archive: null, modId: 1 } : path === samples[1] && r.state === 'loaded' ? { kind: 'archive', name: 'SMIM', archive: 'SMIM.bsa', modId: 2 } : null, ref: folder ? null : `${r.id}|${path}` };
  }
  function children(r: ArchiveRow, folder: string): { total: number; at: (i: number) => ArchiveEntry } {
    if (r.name === 'Skyrim - Voices_en0.bsa') {
      const parts = ['sound', 'sound\\voice', 'sound\\voice\\skyrim.esm'];
      const index = parts.indexOf(folder);
      if (folder === parts[2]) return { total: r.files, at: i => entry(r, pathAt(r, i)) };
      const next = folder === '' ? parts[0] : parts[index + 1];
      return { total: next ? 1 : 0, at: () => entry(r, next, true, r.files) };
    }
    const values = new Map<string, ArchiveEntry>();
    for (const path of samples) { if (folder && !path.startsWith(folder + '\\')) continue; const rest = folder ? path.slice(folder.length + 1) : path, head = rest.split('\\')[0]; if (!head) continue; const p = folder ? `${folder}\\${head}` : head; values.set(p, entry(r, p, rest.includes('\\'), 1)); }
    const generated = Math.max(0, r.files - samples.length);
    if (folder === 'textures\\archive') return { total: generated, at: i => entry(r, pathAt(r, i + samples.length)) };
    if (folder === '' || folder === 'textures') { const p = folder ? 'textures\\archive' : 'textures'; values.set(p, entry(r, p, true, generated + 2)); }
    const list = [...values.values()].sort((a, b) => Number(b.isFolder) - Number(a.isFolder) || a.name.localeCompare(b.name));
    return { total: list.length, at: i => list[i] };
  }
  const selectionStats = (r: ArchiveRow, selection: ExtractSelection) => {
    const paths = selection === 'all' ? null : selection.paths.map(clean); let files = 0, unpackedBytes = 0;
    for (let i = 0; i < r.files; i++) { const path = pathAt(r, i); if (!paths || paths.some(p => path === p || path.startsWith(p + '\\'))) { files++; unpackedBytes += entry(r, path).unpackedBytes ?? 0; } }
    return { files, unpackedBytes };
  };
  const task = (kind: 'check' | 'extract', progress: number, outcome: TaskInfo['outcome'] = null) => bridge.task({ id: `archive-${kind}`, title: kind === 'check' ? 'Проверка архива' : 'Распаковка архива', progress, detail: `${Math.round(progress * 100)}%`, outcome });
  async function perform(kind: 'check' | 'extract') {
    if (running) throw new Error('Уже идёт задача архива. Дождитесь её завершения.');
    running = true; cancelled = false;
    try { for (let i = 0; i <= 12; i++) { task(kind, i / 12); await wait(160); if (cancelled) { task(kind, i / 12, 'cancelled'); return false; } } task(kind, 1, 'done'); return true; }
    finally { running = false; }
  }
  const methods: Methods = {
    async listArchives() { refresh(); return copy(scenario() === 'legacy' ? unavailableArchives() : state); },
    async listArchive(id, folder, opts) {
      const r = row(id); supported(r); const list = children(r, clean(folder)), offset = Math.max(0, opts.offset), limit = Math.min(500, Math.max(0, opts.limit));
      const small = list.total < 20 ? Array.from({ length: list.total }, (_, i) => list.at(i)).sort((a, b) => Number(b.isFolder) - Number(a.isFolder) || (opts.sort === 'size' ? a.storedBytes - b.storedBytes : opts.sort === 'state' ? (a.state ?? '').localeCompare(b.state ?? '') : a.name.localeCompare(b.name)) * (opts.desc ? -1 : 1) || a.name.localeCompare(b.name)) : null;
      return { generation, archiveId: id, folder, total: list.total, offset, entries: Array.from({ length: Math.min(limit, Math.max(0, list.total - offset)) }, (_, i) => small ? small[offset + i] : list.at(opts.sort === 'name' && opts.desc ? list.total - 1 - offset - i : offset + i)) };
    },
    async searchArchives(query, opts) {
      guard(); const escaped = clean(query).replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.'); const match = new RegExp(escaped, 'i');
      const hits = []; let total = 0; const limit = Math.min(1000, opts.limit);
      for (const r of state.archives) { if (r.format === 'ba2' || opts.archiveId && opts.archiveId !== r.id) continue; for (let i = 0; i < r.files; i++) { const path = pathAt(r, i); if (!match.test(path)) continue; total++; if (hits.length < limit) hits.push({ archiveId: r.id, archive: r.name, path, storedBytes: 64000, packed: r.compressed, ref: `${r.id}|${path}` }); } }
      return { generation, total, capped: total > hits.length, hits };
    },
    async previewArchiveEntry(ref, size, opts) {
      const [id, path] = ref.split('|'), r = row(id); supported(r);
      if (!path) throw new Error('Запись архива устарела.');
      const base = { texture: null, mesh: null, text: null, note: null };
      if (/\.(txt|psc|ini|json|xml)$/.test(path)) return { ...base, text: path.endsWith('.psc') ? 'Scriptname DragonbornArchive extends Quest\n; Исходный текст из архива\nEvent OnInit()\n  Debug.Trace("Dragonborn")\nEndEvent' : 'Midnight Sun — ресурсы сборки\n\nЭтот текст прочитан прямо из архива.\nОбщие блоки данных — штатная экономия места.\nРаспаковка создаёт отдельные файлы.' };
      const sourcePath = /\.dds$/.test(path) ? path === samples[4] ? path : samples[0] : samples[1];
      if (!/\.(dds|nif)$/.test(path)) return { ...base, note: 'Для этого типа файла доступна информация о записи.' };
      const origins = await bridge.vdata.getFileOrigins(sourcePath), source = origins.origins[0].ref;
      if (/\.dds$/.test(path)) return { ...base, texture: await bridge.vdata.getTexturePreview(sourcePath, source, size, opts) };
      return { ...base, mesh: await bridge.vdata.getMeshPreview(sourcePath, source) };
    },
    async checkArchive(id) {
      guard(); const targets = id === 'all' ? state.archives.filter(r => r.format === 'bsa') : [row(id)]; targets.forEach(supported);
      if (!await perform('check')) return [];
      const results: ArchiveCheck[] = targets.map(r => {
        const bad = scenario() === 'errors'; const summary = { checkedAt: new Date().toISOString(), ok: !bad, errors: bad ? 2 : 0, warnings: 0, stale: false }; r.check = summary;
        return { archiveId: r.id, summary, entries: r.files, unpackedBytes: selectionStats(r, 'all').unpackedBytes, checksums: Math.round(r.files * .28), ms: 2100,
          problems: [...(bad ? [{ kind: 'checksum' as const, severity: 'error' as const, path: samples[0], text: `Файл «${samples[0]}» не распаковывается: контрольная сумма LZ4 не сходится. Игра на нём может вылететь или не увидеть его.` }, { kind: 'hash' as const, severity: 'error' as const, path: samples[1], text: `Имя «${samples[1]}» не совпадает с записью в оглавлении — игра этот файл не найдёт.` }] : []), ...(r.sharedEntries ? [{ kind: 'shared' as const, severity: 'info' as const, path: null, text: `${r.sharedEntries} файлов хранят общие данные (так упаковщик экономит место) — это нормально.` }] : [])] };
      }); emit(); return copy(results);
    },
    async planExtract(id, selection, target) {
      const r = row(id); supported(r); const { files, unpackedBytes } = selectionStats(r, selection);
      const path = target.kind === 'folder' ? target.path.replace(/\//g, '\\') : '';
      let name = target.kind === 'new-mod' ? target.name.trim() : '';
      if (target.kind === 'new-mod') { let suffix = 2; while (bridge.mods().some(m => m.name.toLowerCase() === name.toLowerCase())) name = `${target.name.trim()} ${suffix++}`; }
      const invalidName = target.kind === 'new-mod' && (!target.name.trim() || /[<>:"/\\|?*]|[. ]$/.test(target.name) || /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(target.name) || target.name === '.' || target.name === '..');
      const freeBytes = scenario() === 'low-space' ? 200000 : 255.6 * GB;
      const blocked = bridge.blocked() ?? (scenario() === 'blocked-mo2' ? 'Сначала закройте MO2.' : invalidName ? 'Введите допустимое имя нового мода.' : target.kind === 'folder' && !/^[a-z]:\\/i.test(path) && !/^\\\\[^\\]+\\[^\\]+/.test(path) ? 'Выберите папку вне сборки.' : /\\overwrite(?:\\|$)/i.test(path) ? 'В Overwrite DXMod не распаковывает: там файлы важнее всех модов, и туда пишет сама игра.' : path && (clean(path).startsWith('d:\\trueae') || /\\(mods|profiles|dxmod|stock game|downloads)(\\|$)/i.test(path)) ? 'Эта папка внутри сборки. Выберите «В новый мод» или папку вне сборки.' : freeBytes < unpackedBytes + GB ? 'Мало места на диске D: для распаковки и запаса 1 ГБ.' : !files ? 'Выберите файлы для распаковки.' : null);
      return { archiveId: id, files, unpackedBytes, target: copy(target), resolvedPath: target.kind === 'new-mod' ? `D:\\TrueAE\\mods\\${name}` : `${path}\\${r.name.replace(/\.bsa$/i, '')} (распаковано 18-11-2026)`, placement: target.kind === 'new-mod' ? `выключен, над «${r.origin}»` : null, alreadyLoose: 1, freeBytes, blocked, warnings: ['Совпавшие имена будут пропущены. Существующие файлы не перезаписываются.', ...(r.sharedEntries ? ['Общие блоки станут отдельными файлами — место рассчитано для каждой записи.'] : [])] };
    },
    async extractArchive(id, selection, target) {
      const plan = await methods.planExtract(id, selection, target); if (plan.blocked) throw new Error(plan.blocked);
      const completed = await perform('extract');
      let skippedPath = samples[2];
      if (selection !== 'all') { const r = row(id); for (let i = 0; i < r.files; i++) { const p = pathAt(r, i); if (selection.paths.some(s => p === clean(s) || p.startsWith(clean(s) + '\\'))) { skippedPath = p; break; } } }
      const bytes = completed ? Math.max(0, plan.unpackedBytes - (entry(row(id), skippedPath).unpackedBytes ?? 0)) : 0;
      const modId = completed && target.kind === 'new-mod' ? bridge.created(plan.resolvedPath.split('\\').pop()!, row(id), bytes) : null;
      return { files: completed ? Math.max(0, plan.files - 1) : 0, bytes, ms: 2100, path: completed ? plan.resolvedPath : '', modId,
        skipped: completed ? [{ path: skippedPath, reason: 'Файл уже существует — пропущен без перезаписи.' }] : [], cancelled: !completed, message: completed ? target.kind === 'new-mod' ? 'Распаковка завершена. Новый мод выключен.' : 'Распаковка завершена в новой папке вне сборки.' : target.kind === 'new-mod' ? 'Распаковка остановлена — в папке модов ничего не появилось.' : 'Распаковка остановлена — незавершённая папка удалена.' };
    },
    async cancelArchiveTask() { guard(); cancelled = true; },
    async pickExtractFolder() { guard(); return scenario() === 'inside-folder' ? 'D:\\TrueAE\\mods' : 'D:\\Archive exports'; },
    async revealArchive(id) { row(id); },
    onArchives(cb) { listeners.add(cb); void methods.listArchives().then(s => { if (listeners.has(cb)) cb(s); }); return () => { listeners.delete(cb); }; },
  };
  return methods;
}
