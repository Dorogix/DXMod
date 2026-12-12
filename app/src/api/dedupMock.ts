import type { DedupChange, DedupGroup, DedupKind, DedupPlan, DedupPlanOptions, DedupResult, DedupStatus, DxApi, ModRow } from './contract';
import { unavailableDedup } from './dedupCompat';

type Methods = Pick<DxApi, 'getDedupStatus' | 'scanDuplicates' | 'cancelDedupScan' | 'getDedupPlan' | 'getDedupGroup' | 'applyDedup' | 'splitLinks' | 'checkLinks' | 'getDedupChanges' | 'resolveDedupChange' | 'setDedupSettings' | 'onDedup'>;
const GB = 1073741824, stamp = '2026-11-18T01:20:00+02:00';
const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));
const defaults: DedupKind[] = ['textures', 'meshes', 'animations', 'sounds', 'scripts', 'archives', 'interface', 'code'];

/** Browser-only simulation of the measured 473 GiB build (49.4 GiB raw duplicates).
 * All 9,593 groups / 24,259 files are materialised, so filtering and per-group undo
 * use the same records as the totals. Never reads or writes the owner's mods. */
export function createDedupMock(bridge: { mods: () => ModRow[]; key: () => string; blocked: () => boolean; changed: () => void; record: (title: string, detail: string) => void }): Methods & { sharedByMod: () => Map<number, number> } {
  const listeners = new Set<(s: DedupStatus) => void>();
  let key = '', groups: DedupGroup[] = [], changes: DedupChange[] = [], scanToken = 0, baseFree = 255.6 * GB;
  let settings = { minSizeBytes: 65536, kinds: defaults, protect: true };
  let status: DedupStatus = unavailableDedup();
  const scenario = () => new URLSearchParams(location.search).get('dedup');
  const free = () => Math.round(baseFree + status.savedBytes);
  function syncMembers() {
    const mods = new Map(bridge.mods().map(m => [m.id, m]));
    groups.forEach(g => {
      g.members.forEach(m => m.enabled = m.modId !== null && !!mods.get(m.modId)?.enabled);
      const winner = g.members.filter(m => m.enabled).sort((a, b) => (mods.get(b.modId!)?.priority ?? 0) - (mods.get(a.modId!)?.priority ?? 0))[0];
      g.members.forEach(m => { m.wins = m.enabled && (!g.samePath || m === winner); if (g.state === 'candidate' || g.state === 'split') m.keeper = m === (winner ?? g.members[0]); });
    });
  }
  function refresh() {
    if (key === bridge.key()) { syncMembers(); return; }
    key = bridge.key(); scanToken++; settings = { minSizeBytes: 65536, kinds: defaults, protect: true };
    const mods = bridge.mods().filter(m => !m.isSeparator);
    // A new or nearly empty build: nothing to deduplicate, never scanned (the demo groups need a few mods to point at).
    if (mods.length < 3) {
      groups = []; changes = [];
      status = { state: 'idle', blockedReason: null, linkedGroups: 0, linkedFiles: 0, savedBytes: 0, availableBytes: 0, changes: 0, protect: true, lastScanAt: null, lastCheckAt: null, journalPending: false, scan: null };
      syncMembers(); recount(); baseFree = 255.6 * GB;
      return;
    }
    const find = (name: string) => mods.find(m => m.name.toLowerCase().includes(name.toLowerCase())) ?? mods[0];
    const disabled = mods.find(m => !m.enabled) ?? mods[0];
    const kinds: [DedupKind, number, number][] = [['textures', 8400, 18.13], ['animations', 520, .89], ['meshes', 420, .86], ['sounds', 150, .26], ['interface', 103, .07]];
    const specs: [string, number, number, string[], string | null][] = [
      ['textures\\actors\\character\\adelaisa\\femalehead_msn.dds', 22369621, 18, ['BnP female', 'Cinematic - Physics', 'QUSTR'], 'Кожа персонажей: перед обработкой в Outfit Studio разделите связи.'],
      ['textures\\actors\\character\\adelaisa\\femalehead.dds', 22369621, 13, ['BnP female', 'QUSTR'], null],
      ['meshes\\actors\\character\\animations\\OpenAnimationReplacer\\900 kill\\paired_1hmbleedoutkill.hkx', 1747627, 70, ['Greatswordskill'], 'Папки OAR: разные пути и условия анимаций сохраняются.'],
      ['textures\\actors\\character\\facegendata\\facetint\\Akavir.esm\\0008FEDF.dds', 1048576, 103, ['Akavir', 'Alternate Perspective', 'Bruma'], 'FaceGen: экспорт лиц из Creation Kit переписывает файлы на месте. Есть отключённый мод.'],
      ['textures\\clutter\\smim\\smim_upperchest.dds', 22369621, 3, ['SMIM Quality', 'Static Mesh'], null],
    ];
    let serial = 0;
    groups = kinds.flatMap(([kind, count]) => Array.from({ length: count }, (_, i): DedupGroup => {
      const index = serial++, spec = index < specs.length ? specs[index] : null;
      const ext = kind === 'textures' ? 'dds' : kind === 'animations' ? 'hkx' : kind === 'meshes' ? 'nif' : kind === 'sounds' ? 'fuz' : 'swf';
      const path = spec?.[0] ?? `${kind === 'textures' ? 'textures' : kind === 'sounds' ? 'sound' : kind === 'interface' ? 'interface' : 'meshes'}\\dxmod\\asset_${i}.${ext}`;
      const copies = spec?.[2] ?? 2;
      const providers = spec ? spec[3].map(find) : [mods[(index * 7) % mods.length], mods[(index * 7 + 93) % mods.length]];
      if (index === 4) providers.push(mods.find(m => !providers.some(p => p.id === m.id))!);
      const samePath = index === 4 || !spec && index % 3 === 0;
      const members = Array.from({ length: copies }, (_, j) => {
        const mod = index === 3 && j === copies - 1 ? disabled : providers[j % providers.length];
        return { modId: mod.id, mod: mod.name, path: samePath || j === 0 ? path : path.replace(/\\([^\\]+)$/, `\\variant_${j}\\$1`), enabled: mod.enabled, wins: false, keeper: false, linked: false };
      });
      return { id: `${(index + 1).toString(16).padStart(16, '0')}-${spec?.[1] ?? 1048576}`, kind: spec && index === 2 ? 'animations' : kind, sizeBytes: spec?.[1] ?? 1048576, copies, savingBytes: 0, samePath, insideOneMod: new Set(members.map(m => m.modId)).size === 1, state: 'candidate', members, membersTotal: copies, skipped: [], note: spec?.[4] ?? null };
    }));
    // Add the remaining third copies until the measured file count is exact.
    const fileCount = scenario() === 'all-linked' ? 24257 : 24259;
    let remaining = fileCount - groups.reduce((s, g) => s + g.copies, 0);
    for (let i = 5; remaining > 0; i++, remaining--) {
      const g = groups[i % groups.length], third = mods.find(m => !g.members.some(p => p.modId === m.id))!;
      g.members.push({ ...g.members[1], ...(g.samePath ? { modId: third.id, mod: third.name, enabled: third.enabled } : {}), path: g.samePath ? g.members[1].path : g.members[1].path.replace('variant_1', 'variant_2') }); g.copies++; g.membersTotal++;
    }
    const fixedGroups = new Set(groups.slice(0, 5));
    for (const [kind, , gb] of kinds) {
      const rows = groups.filter(g => g.kind === kind);
      const fixed = rows.filter(g => fixedGroups.has(g)).reduce((s, g) => s + g.sizeBytes * (g.copies - 1), 0);
      const extras = rows.filter(g => !fixedGroups.has(g)).reduce((s, g) => s + g.copies - 1, 0);
      const size = Math.floor((gb * GB - fixed) / extras);
      rows.forEach(g => { if (!fixedGroups.has(g)) g.sizeBytes = size; g.savingBytes = g.sizeBytes * (g.copies - 1); });
    }
    groups.forEach(g => {
      const keeper = g.members.filter(m => m.enabled).sort((a, b) => (b.modId ?? 0) - (a.modId ?? 0))[0] ?? g.members[0]; keeper.keeper = true;
      g.members.forEach(m => { m.wins = m.enabled && (g.samePath ? m === keeper : true); });
      g.id = `${g.id.split('-')[0]}-${g.sizeBytes}`;
    });
    changes = [];
    status = { state: 'idle', blockedReason: null, linkedGroups: 0, linkedFiles: 0, savedBytes: 0, availableBytes: 0, changes: 0, protect: true, lastScanAt: stamp, lastCheckAt: stamp, journalPending: false,
      scan: { state: 'ready', startedAt: stamp, finishedAt: stamp, progress: 1, filesSeen: 131521, filesHashed: 21142, bytesRead: Math.round(61.9 * GB), durationMs: 57000, message: null } };
    if (scenario() === 'unscanned') { status.lastScanAt = null; status.scan = null; }
    if (['changes', 'linked', 'low-space'].includes(scenario() ?? '')) {
      [groups[4], ...(scenario() === 'changes' ? [groups[5]] : [])].forEach((g, i) => {
        g.state = scenario() === 'changes' ? 'changed' : 'linked'; g.members.forEach(m => m.linked = true);
        if (scenario() === 'changes') changes.push({ groupId: g.id, detectedAt: stamp, path: g.members[0].path, sizeBefore: g.sizeBytes, sizeAfter: g.sizeBytes + 1024, writtenAt: stamp, writtenVia: i === 0 ? { mod: 'Cathedral Assets Optimizer → ' + g.members[0].mod, path: g.members[0].path, how: 'tool' } : null, members: copy(g.members), restorable: i === 0 ? [{ mod: g.members[0].mod, path: g.members[0].path, archive: 'SMIM-2-08.7z' }] : [] });
      });
    }
    if (scenario() === 'partial') { const g = groups[0]; g.state = 'partial'; g.members.forEach((m, i) => m.linked = m.keeper || i < 4); }
    // The build still has candidates, but the animation filter is fully linked.
    if (scenario() === 'filter-linked') groups.filter(g => g.kind === 'animations').forEach(g => { g.state = 'linked'; g.members.forEach(m => m.linked = true); });
    if (scenario() === 'all-linked') groups.forEach(g => { g.state = 'linked'; g.members.forEach(m => m.linked = true); });
    if (scenario() === 'nothing-found') groups = [];
    if (scenario() === 'recovering') { status.state = 'recovering'; status.journalPending = true; status.blockedReason = 'Работа со складом прервалась — DXMod восстанавливает журнал. Изменения и запуск заблокированы до завершения.'; }
    if (scenario() === 'blocked') { status.state = 'blocked'; status.blockedReason = 'Сначала закройте MO2 — DXMod не трогает файлы модов, пока они открыты.'; }
    syncMembers(); recount(); baseFree = scenario() === 'low-space' ? .001 * GB - status.savedBytes : 255.6 * GB;
  }
  function recount() {
    status.linkedGroups = groups.filter(g => g.members.some(m => m.linked)).length;
    status.linkedFiles = groups.reduce((s, g) => s + g.members.filter(m => m.linked).length, 0);
    status.savedBytes = groups.reduce((s, g) => s + Math.max(0, g.members.filter(m => m.linked).length - 1) * g.sizeBytes, 0);
    groups.forEach(g => g.savingBytes = g.state === 'changed' ? 0 : (g.copies - 1) * g.sizeBytes - Math.max(0, g.members.filter(m => m.linked).length - 1) * g.sizeBytes);
    status.availableBytes = status.lastScanAt ? groups.reduce((s, g) => s + g.savingBytes, 0) : null; status.changes = changes.length;
  }
  function emit() { recount(); listeners.forEach(cb => cb(copy(status))); }
  function guard() {
    refresh(); if (scenario() === 'legacy') throw new Error('Command apply_dedup not found');
    if (bridge.blocked()) throw new Error('Сначала закройте игру или инструмент — файлы модов открыты.');
    if (status.state !== 'idle') throw new Error(status.blockedReason ?? 'Дождитесь завершения работы склада.');
  }
  const selected = (opts: DedupPlanOptions = {}) => {
    const kinds = opts.kinds ?? settings.kinds, min = opts.minSizeBytes ?? settings.minSizeBytes;
    return groups.filter(g => kinds.includes(g.kind) && g.sizeBytes >= min && (!opts.mods?.length || g.members.some(m => m.modId !== null && opts.mods!.includes(m.modId))) && (opts.includeDisabledMods !== false || g.members.every(m => m.enabled)));
  };
  async function operate(op: 'apply' | 'split', rows: DedupGroup[], onlyModId?: number): Promise<DedupResult> {
    guard(); const scope = key;
    const splitCopies = (g: DedupGroup) => Math.min(Math.max(0, g.members.filter(m => m.linked).length - 1), g.members.filter(m => m.linked && (onlyModId === undefined || m.modId === onlyModId)).length);
    const eligible = rows.filter(g => op === 'apply' ? g.savingBytes > 0 && g.state !== 'changed' : splitCopies(g) > 0);
    const bytes = eligible.reduce((s, g) => s + (op === 'apply' ? g.savingBytes : splitCopies(g) * g.sizeBytes), 0);
    if (op === 'split' && bytes > free()) throw new Error('Недостаточно свободного места для независимых копий.');
    status.state = op === 'apply' ? 'applying' : 'splitting'; emit();
    await wait(1100); if (scope !== bridge.key()) throw new Error('Сборка изменилась.');
    const skipped: DedupResult['skipped'] = [];
    let files = 0, doneBytes = 0;
    for (const g of eligible) {
      if (op === 'apply' && scenario() === 'skipped' && skipped.length === 0) { skipped.push({ groupId: g.id, mod: g.members[0].mod, path: g.members[0].path, reason: 'changed', detail: 'Файл изменился после поиска. Запустите поиск ещё раз.' }); continue; }
      files += op === 'apply' ? g.members.filter(m => !m.linked && !m.keeper).length : splitCopies(g);
      doneBytes += op === 'apply' ? g.savingBytes : splitCopies(g) * g.sizeBytes;
      g.members.forEach(m => { if (op === 'apply' || onlyModId === undefined || m.modId === onlyModId) m.linked = op === 'apply'; });
      if (op === 'split' && g.members.filter(m => m.linked).length <= 1) g.members.forEach(m => m.linked = false);
      g.state = op === 'apply' ? 'linked' : g.members.some(m => m.linked) ? 'partial' : 'split';
    }
    status.state = 'idle'; status.lastCheckAt = new Date().toISOString(); emit(); bridge.changed();
    const result: DedupResult = { op, groups: eligible.length - skipped.length, files, bytes: doneBytes, skipped, interrupted: false, durationMs: 1100, message: op === 'apply' ? 'Копии связаны. Для отката используйте «Разделить».' : 'Связи разделены. Каждая копия снова независима; даты и атрибуты возвращены.' };
    bridge.record(op === 'apply' ? 'Склад: копии связаны' : 'Склад: связи разделены', `${files.toLocaleString('ru-RU')} файлов · ${(doneBytes / GB).toLocaleString('ru-RU', { maximumFractionDigits: 1 })} ГБ`);
    return copy(result);
  }
  return {
    sharedByMod() { refresh(); const shared = new Map<number, number>(); groups.forEach(g => {
      const linked = g.members.filter(m => m.linked && m.modId !== null), crossMod = new Set(linked.map(m => m.modId)).size > 1;
      linked.filter((_, i) => crossMod || i > 0).forEach(m => shared.set(m.modId!, (shared.get(m.modId!) ?? 0) + g.sizeBytes));
    }); return shared; },
    async getDedupStatus() { refresh(); return scenario() === 'legacy' ? unavailableDedup() : copy(status); },
    async scanDuplicates() {
      guard(); const token = ++scanToken, scope = key;
      status.state = 'scanning'; status.scan = { state: 'scanning', startedAt: new Date().toISOString(), finishedAt: null, progress: 0, filesSeen: 0, filesHashed: 0, bytesRead: 0, durationMs: null, message: null }; emit();
      const initial = copy(status.scan);
      void (async () => {
        for (let i = 1; i <= 10; i++) {
          await wait(280); if (token !== scanToken || scope !== bridge.key()) return;
          if (bridge.blocked()) { status.scan!.state = 'paused'; status.scan!.message = 'Игра или инструмент запущены — поиск продолжится после них'; emit(); i--; continue; }
          Object.assign(status.scan!, { state: 'scanning', message: null, progress: i / 10, filesSeen: Math.round(131521 * i / 10), filesHashed: Math.round(21142 * i / 10), bytesRead: Math.round(61.9 * GB * i / 10) }); emit();
        }
        status.state = 'idle'; status.lastScanAt = new Date().toISOString(); Object.assign(status.scan!, { state: 'ready', finishedAt: status.lastScanAt, durationMs: 2800 }); emit();
      })();
      return initial;
    },
    async cancelDedupScan() { refresh(); scanToken++; status.state = 'idle'; if (status.scan) { status.scan.state = 'idle'; status.scan.message = 'Поиск остановлен. Показан последний завершённый план.'; } emit(); },
    async getDedupPlan(opts = {}) {
      refresh(); if (scenario() === 'legacy') throw new Error('Command get_dedup_plan not found');
      if (!status.lastScanAt) throw new Error('Сначала найдите одинаковые файлы.');
      // The real core's completed plan is empty; retain linked records for splitting.
      const rows = selected(opts).filter(g => scenario() !== 'all-linked' || g.savingBytes > 0), savingBytes = rows.reduce((s, g) => s + g.savingBytes, 0);
      const byMod = new Map<number | null, DedupPlan['byMod'][number]>();
      rows.forEach(g => g.members.forEach(m => { const row = byMod.get(m.modId) ?? { modId: m.modId, mod: m.mod, files: 0, savingBytes: 0 }; row.files++; row.savingBytes += g.savingBytes / g.copies; byMod.set(m.modId, row); }));
      return copy({ scannedAt: status.lastScanAt, options: { minSizeBytes: opts.minSizeBytes ?? settings.minSizeBytes, kinds: opts.kinds ?? settings.kinds, mods: opts.mods ?? null, includeDisabledMods: opts.includeDisabledMods ?? true }, groups: rows.length, files: rows.reduce((s, g) => s + g.copies, 0), savingBytes, alreadyLinkedBytes: status.savedBytes,
        samePathBytes: rows.filter(g => g.samePath).reduce((s, g) => s + g.savingBytes, 0), differentPathBytes: rows.filter(g => !g.samePath).reduce((s, g) => s + g.savingBytes, 0), insideOneModBytes: rows.filter(g => g.insideOneMod).reduce((s, g) => s + g.savingBytes, 0),
        byKind: defaults.map(kind => ({ kind, groups: rows.filter(g => g.kind === kind).length, files: rows.filter(g => g.kind === kind).reduce((s, g) => s + g.copies, 0), savingBytes: rows.filter(g => g.kind === kind).reduce((s, g) => s + g.savingBytes, 0) })), byMod: [...byMod.values()].sort((a, b) => b.savingBytes - a.savingBytes).slice(0, 200),
        leftOut: [['generator-output', 265990, 24.07], ['bodyslide-off', 2314, 2.05], ['generator-target', 6930, .86], ['small', 39348, .47], ['tool-data', 7500, .22], ['config', 2800, .04], ['root', 400, .03], ['overwrite', 800, .02], ['plugin', 4120, 0]].map(([reason, files, gb]) => ({ reason, files, bytes: Math.round(Number(gb) * GB) })) as DedupPlan['leftOut'],
        top: [...rows].sort((a, b) => b.savingBytes - a.savingBytes || b.sizeBytes - a.sizeBytes).slice(0, 200).map(g => ({ ...g, members: g.members.slice(0, 50) })), freeSpaceBytes: free(), volume: 'D:\\', warnings: ['Резервные копии, Stock Game и папки вне mods не связываются.'] } satisfies DedupPlan);
    },
    async getDedupGroup(id) { refresh(); const g = groups.find(g => g.id === id); if (!g) throw new Error('Группа больше не найдена. Обновите план.'); return copy(g); },
    async applyDedup(target, opts) { refresh(); if (!status.lastScanAt) throw new Error('Нужен завершённый поиск.'); return operate('apply', selected(opts).filter(g => target === 'all' || target.includes(g.id))); },
    async splitLinks(target) { refresh(); const modId = typeof target === 'object' && !Array.isArray(target) ? target.modId : undefined; return operate('split', groups.filter(g => target === 'all' || Array.isArray(target) ? target === 'all' || target.includes(g.id) : g.members.some(m => m.modId === target.modId)), modId); },
    async checkLinks() { refresh(); if (scenario() === 'legacy') return unavailableDedup(); status.lastCheckAt = new Date().toISOString(); emit(); return copy(status); },
    async getDedupChanges() { refresh(); return copy(changes); },
    async resolveDedupChange(groupId, action) {
      refresh(); guard(); const change = changes.find(c => c.groupId === groupId), g = groups.find(g => g.id === groupId);
      if (!change || !g) throw new Error('Изменение уже обработано.');
      if (action === 'restore-from-archive' && !change.restorable.length) throw new Error('Проверенного архива с прежним содержимым нет.');
      const result = await operate('split', [g]); changes = changes.filter(c => c.groupId !== groupId); emit();
      result.message = action === 'restore-from-archive' ? 'Прежнее содержимое возвращено из проверенного архива; связи разделены.' : 'Новое содержимое оставлено у всех; связи разделены для следующих записей.'; return result;
    },
    async setDedupSettings(s) { guard(); settings = { ...settings, ...s }; status.protect = settings.protect; emit(); return copy(status); },
    onDedup(cb) { refresh(); listeners.add(cb); cb(scenario() === 'legacy' ? unavailableDedup() : copy(status)); return () => { listeners.delete(cb); }; },
  };
}
