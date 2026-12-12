import type { DownloadRow, DxApi, ModRow, SaveSummary, TryOnHistoryItem, TryOnItem, TryOnOptions, TryOnPlan, TryOnResult, TryOnSource, TryOnState } from './contract';
import { idleTryOn, tryOnReason, unavailableTryOn } from './tryOnCompat';

const copy = <T,>(v: T): T => structuredClone(v);
const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const GiB = 1073741824;
export const tryOnArchives: DownloadRow[] = ['21 NSFW Wallpaper', 'Cinematic OStim Camera', 'Fresh Loading Screens 3.0', 'Open Animations RE for OStim Standalone', 'Playable Dremora', 'Wine Duchess (3BA SMP) RUS', 'GR Inari EarsTails', 'GR Inari EarsTails SMP', 'Inari 2K textures', 'Inari 3BA BodySlide', 'CollisionConstable', 'Inari Tails RaceMenu_FOMOD Installer', 'MainMenuWallpapers', 'Lifecast - Prisma UI 1.6'].map((name, i) => ({ file: `${name}.zip`, path: `D:\\TrueAE\\TRUEAE_V54_EXT\\downloads\\${name}.zip`, sizeBytes: (i === 2 ? 79.6 : 32) * 1048576, modified: '2026-11-18T10:00:00+02:00', name, modName: name, version: i === 13 ? '1.6' : '1.0', nexusModId: i === 13 ? 189430 : null, nexusFileId: null, installed: false, installedAs: i === 13 ? 'Cinematic - Lifecast Prisma UI' : null }));

export function tryOnArchiveRows(mods: ModRow[]): DownloadRow[] {
  // Same-Nexus sources remain separate from the thirteen genuinely new archives.
  const matches = mods.filter(m => !m.isSeparator && m.enabled && !m.name.includes(':')).slice(0, 26).map((m, i) => ({ ...tryOnArchives[13], file: `${m.name}-source.zip`, path: `D:\\TrueAE\\TRUEAE_V54_EXT\\downloads\\${m.name}-source.zip`, name: m.displayName, modName: m.name, nexusModId: 200000 + i, installedAs: m.name, version: m.version }));
  return [...tryOnArchives, ...matches];
}

export function createTryOnMock(env: { mods: () => ModRow[]; profile: () => string; key: () => string; changed: () => void; blocked: () => Promise<string | null>; record: (kept: boolean, title: string) => void; fomod: (session: string, consume: boolean) => void }) {
  const scenario = new URLSearchParams(location.search).get('tryon') || 'idle';
  const sessions = new Map<string, { state: TryOnState; history: TryOnHistoryItem[]; source: TryOnSource | null }>();
  const listeners = new Set<(s: TryOnState) => void>();
  const seedSave = (n: number): SaveSummary => ({ file: `Save${n}_Лунарис_Tamriel.ess`, name: `Save${n}`, time: '2026-11-16T21:53:00Z', sizeBytes: 36227936, character: 'Лунарис', level: 2, location: 'Тамриэль' });
  const item = (mod: ModRow, role: TryOnItem['role'] = 'tried'): TryOnItem => ({ role, name: mod.name, displayName: mod.displayName, modId: mod.id, staged: false, hasRoot: mod.hasRoot, sizeBytes: mod.sizeBytes ?? 0, placement: `На своём месте, раздел «${mod.category ?? 'Геймплей'}»`, plugins: mod.hasPlugins ? [{ name: mod.name.includes('СТАМИНА') ? 'Infinite Stamina Out of Combat.esp' : `${mod.name}.esp`, light: !mod.name.includes('ДАГОТ'), loadIndex: 'FE:D80', after: null }] : [] });
  function session() {
    const key = env.key();
    if (!sessions.has(key)) {
      const mod = env.mods().find(m => m.name === 'БЕСКОНЕЧНАЯ СТАМИНА') ?? env.mods().find(m => !m.enabled && !m.isSeparator)!;
      let state = scenario === 'legacy' ? unavailableTryOn() : idleTryOn();
      const lastResult = 'Последняя примерка «БЕСКОНЕЧНАЯ СТАМИНА» — выброшена: профиль не менялся. Сохранения и новые файлы: «D:\\TrueAE\\Моя сборка\\dxmod\\replaced\\tryon\\previous». Сейвы не перенесены.';
      if (['idle-message', 'idle-both'].includes(scenario)) state.message = lastResult;
      if (['idle-recovery', 'idle-both'].includes(scenario)) state.recovery = lastResult;
      if (scenario === 'idle-same') state.message = 'Сейчас ничего не примеряется';
      if (scenario === 'idle-sentence') state.message = 'Сейчас ничего не примеряется.';
      if (scenario === 'idle-spaces') state.message = '  Сейчас ничего не примеряется  .  ';
      if (scenario === 'idle-prefixed') state.message = `Сейчас ничего не примеряется. ${lastResult}`;
      if (scenario === 'idle-plain') state.message = 'Последняя примерка «X» — оставлена. Копия профиля сохранена.';
      if (['preparing', 'ready', 'running', 'deciding', 'crash', 'keeping', 'discarding', 'recovering', 'archive-decision'].includes(scenario)) {
        state = { ...state, active: true, id: 'mock-tryon', phase: scenario === 'crash' || scenario === 'archive-decision' ? 'deciding' : scenario as TryOnState['phase'], title: mod.displayName, profile: 'DXMod — Примерочная', realProfile: env.profile(), items: [item(mod)], save: seedSave(42).file, startedAt: '2026-11-18T12:00:00Z', message: scenario === 'preparing' ? 'Копия Overwrite · 48 % · 1,37 ГБ' : 'Примерка готова. Ваш профиль не меняется.' };
        if (scenario === 'archive-decision') { state.title = 'Inari Tails RaceMenu'; state.items = [{ ...state.items[0], name: state.title, displayName: state.title, modId: null, staged: true }]; }
        if (!['preparing', 'ready'].includes(scenario)) complete(state, scenario === 'crash', scenario === 'running');
        if (scenario === 'recovering') { state.phase = 'recovering'; state.recovery = 'Примерка прервалась (отключение света или DXMod был закрыт). Ваш профиль не менялся. DXMod возвращает файлы, изменённые игрой, и ждёт вашего решения.'; }
      }
      sessions.set(key, { state, source: state.active ? { kind: 'mod', modId: mod.id } : null, history: [{ id: 'previous', title: "Vel'dun UI 21X9", startedAt: '2026-11-17T18:00:00Z', endedAt: '2026-11-17T18:12:00Z', decision: 'discarded', runs: 1, playedMs: 720000, crashes: 0, archived: 'D:\\TrueAE\\dxmod\\replaced\\tryon\\previous' }] });
      if (scenario === 'plurals') sessions.get(key)!.history = [1, 2, 5, 0, 11, 14, 21, 22, 25, 111].map(n => ({ ...sessions.get(key)!.history[0], id: `plural-${n}`, title: `Примерка · ${n}`, runs: n, crashes: n }));
    }
    return sessions.get(key)!;
  }
  function complete(s: TryOnState, crash = false, running = false) {
    const live = s.runs.find(r => r.outcome === 'running');
    s.runs = [...s.runs.filter(r => r.outcome !== 'running'), { n: live?.n ?? s.runs.length + 1, at: live?.at ?? new Date().toISOString(), durationMs: running ? null : 724000, outcome: running ? 'running' : crash ? 'crash' : 'ok', eventId: null, crashId: crash ? 'tryon-crash.log' : null, note: null }];
    s.playedMs = s.runs.reduce((total, r) => total + (r.durationMs ?? 0), 0); s.newSaves = [seedSave(43)];
    s.files = [{ path: 'MCM\\Settings\\TryOn.ini', bytes: 1984, kind: 'settings', suggested: true, changed: false }, { path: 'SKSE\\Plugins\\Cache.decomp', bytes: 146400000, kind: 'cache', suggested: false, changed: false }, { path: 'SKSE\\Plugins\\TryOn.log', bytes: 2048, kind: 'log', suggested: false, changed: false }, { path: 'SKSE\\Plugins\\StorageUtilData\\Лунарис.json', bytes: 512, kind: 'save-data', suggested: false, changed: false }, { path: 'Root\\enblocal.ini', bytes: 2048, kind: 'settings', suggested: false, changed: true }]; s.filesTotal = s.files.length;
    s.guardNotes = ['Во время игры изменились 3 файла настроек в модах — DXMod вернул их как было. Версии примерки сохранены отдельно.'];
    if (crash) s.crash = { crashId: 'tryon-crash.log', time: new Date().toISOString(), signature: 'SkyrimSE.exe+01B29F0', probableCause: 'В стеке есть мод из набора примерки. Это зацепка, а не доказательство причины.', suspects: [{ kind: 'plugin', name: s.items[0]?.plugins[0]?.name ?? 'Infinite Stamina Out of Combat.esp', mod: s.title, weight: .42, evidence: 'форма из плагина упомянута в регистре; это ещё не доказывает причину вылета' }], setSuspected: true, seenBefore: { count: 2, last: '2026-11-14T00:34:00Z' } };
    s.baseChanged = !running; s.message = running ? 'Идёт примерка. Сохраняться можно: сейвы останутся в примерочной.' : 'Игра закончилась. Решите, оставить мод или выбросить.';
  }
  function emit() { const s = session().state; for (const m of env.mods()) m.tryOn = s.active ? s.items.find(i => i.modId === m.id)?.role ?? null : null; listeners.forEach(cb => cb(copy(s))); env.changed(); return copy(s); }
  const requirePhase = (...phases: TryOnState['phase'][]) => { if (!phases.includes(session().state.phase)) throw new Error('Дождитесь завершения текущего этапа примерки.'); };
  const blocked = async () => scenario === 'blocked-mo2' ? 'Сначала закройте MO2 — DXMod не готовит примерку, пока он открыт.' : scenario === 'blocked-hunt' ? 'Идёт охота на виновника вылета. Завершите её, затем начинайте примерку.' : env.blocked();
  async function finish(kept: boolean, opts?: Parameters<DxApi['keepTryOn']>[0]): Promise<TryOnResult> {
    requirePhase('ready', 'deciding'); const reason = await blocked(); if (reason) throw new Error(reason);
    const current = session(), s = current.state; s.phase = kept ? 'keeping' : 'discarding'; s.message = kept ? 'Сохраняем копию профиля и применяем выбранные изменения…' : 'Переносим сейвы и новые файлы в dxmod\\replaced\\tryon…'; emit(); await delay(650);
    const archived = `D:\\TrueAE\\dxmod\\replaced\\tryon\\${s.id}`;
    if (kept && s.update) {
      const mod = env.mods().find(m => m.id === s.update!.modId);
      if (mod) { mod.enabled = true; mod.version = s.update.versionTo ?? mod.version; }
    } else if (kept) {
      for (const i of s.items) { const mod = env.mods().find(m => m.id === i.modId); if (mod) mod.enabled = i.role !== 'instead'; }
      if (s.items[0]?.staged) { const template = env.mods().find(m => !m.isSeparator)!; env.mods().push({ ...copy(template), id: Math.max(...env.mods().map(m => m.id)) + 1, name: opts?.name || s.title!, displayName: opts?.name || s.title!, enabled: true, category: opts?.section || 'Геймплей', tryOn: null }); }
    }
    current.history.unshift({ id: s.id!, title: s.title!, startedAt: s.startedAt!, endedAt: new Date().toISOString(), decision: kept ? 'kept' : 'discarded', runs: s.runs.length, playedMs: s.playedMs, crashes: s.runs.filter(r => r.outcome === 'crash').length, archived });
    env.record(kept, s.title!); current.state = { ...idleTryOn(), message: `Последняя примерка «${s.title}» — ${kept ? 'оставлена' : 'выброшена'}: ${kept ? 'копия профиля сохранена' : 'профиль не менялся'}. Сохранения и новые файлы: «${archived}».` }; emit();
    return { ok: true, message: kept && s.update ? `Обновление «${s.update.name}» оставлено: мод заменён новой версией, прежняя папка — в dxmod\replaced. Перенесено сохранений: ${opts?.copySaves.length ?? 0}, файлов: ${opts?.carryFiles.length ?? 0}.` : kept ? `Мод оставлен в «${env.profile()}». Перенесено сохранений: ${opts?.copySaves.length ?? 0}, файлов: ${opts?.carryFiles.length ?? 0}. Копия профиля сохранена.` : 'Примерка выброшена. Ваш профиль не менялся. Сохранения и новые файлы оставлены в dxmod\\replaced\\tryon; исходный архив остаётся в Загрузках.', eventId: 'tryon-result', archived, state: copy(current.state) };
  }
  const api: Pick<DxApi, 'planTryOn' | 'startTryOn' | 'buildTryOnPandora' | 'tryOnLaunch' | 'getTryOn' | 'planKeepTryOn' | 'keepTryOn' | 'discardTryOn' | 'listTryOnHistory' | 'onTryOn'> = {
    async planTryOn(source): Promise<TryOnPlan> {
      if (source.kind === 'update') {
        const old = env.mods().find(m => m.id === source.modId && !m.isSeparator);
        if (!old) throw new Error('Установленный мод больше не существует.');
        const base = await api.planTryOn({ kind: 'archive', archive: source.archive, fomodSession: source.fomodSession });
        const versionTo = (source.archive.split(/[\\/]/).pop()!.match(/(\d+(?:\.\d+)+)/) || [])[1] ?? null;
        const staged = { ...base.items[0], name: old.name, displayName: `${old.displayName} (новая версия)`, modId: null, staged: true, placement: `Вместо «${old.displayName}», на его месте` };
        return { ...base, source, title: `Обновление «${old.displayName}»`, items: [staged, item(old, 'instead')], suggestions: [], installedAs: null,
          update: { modId: old.id, name: old.name, displayName: old.displayName, versionFrom: old.version, versionTo } };
      }
      if (scenario === 'legacy') throw new Error(unavailableTryOn().message);
      if (source.kind === 'archive' && /FOMOD/i.test(source.archive)) { if (!source.fomodSession) throw new Error('Сначала пройдите мастер FOMOD.'); env.fomod(source.fomodSession, false); }
      const mod = source.kind === 'mod' ? env.mods().find(m => m.id === source.modId) : null;
      const title = mod?.displayName ?? (source.kind === 'archive' ? source.archive.split(/[\\/]/).pop()!.replace(/\.(zip|7z|rar)$/i, '') : 'Мод пропал');
      const variant = /21X9|32X9|16X10/.test(title), animation = /Flufy|A-Pose|Animations RE/i.test(title), dagoth = /ДАГОТ/.test(title);
      const needsLifecast = /Lifecast Headpart Refresh/i.test(title);
      const other = env.mods().find(m => variant ? m.enabled && m.name.includes("Vel'dun UI 16X9") : needsLifecast && !m.enabled && m.name === 'Cinematic - Lifecast Prisma UI');
      const suggestions: TryOnPlan['suggestions'] = other ? [{ role: variant ? 'instead' : 'requirement', modId: other.id, name: other.displayName, reason: variant ? 'Замена 16X9 на 21X9 — перекрывает 96 % файлов' : 'Мод не работает без Lifecast — включить на время примерки', checked: true }] : [];
      const archiveRow = source.kind === 'archive' ? tryOnArchiveRows(env.mods()).find(d => d.path === source.archive) : null;
      const installed = archiveRow?.installedAs ? env.mods().find(m => m.name === archiveRow.installedAs) : null;
      const saves = Array.from({ length: 43 }, (_, i) => seedSave(i === 0 ? 42 : i === 1 ? 43 : 43 - i));
      const selected: TryOnItem = mod ? item(mod) : { role: 'tried', name: title, displayName: title, modId: null, staged: true, hasRoot: false, sizeBytes: 98566144, placement: 'Раздел «Геймплей», перед выводами генераторов', plugins: [] };
      return { source, title, items: [selected, ...suggestions.map(s => item(env.mods().find(m => m.id === s.modId)!, s.role))], suggestions, installedAs: installed ? { modId: installed.id, name: installed.name, enabled: installed.enabled, version: '1.6' } : null, issues: [], warnings: [], generators: animation ? [{ tool: 'pandora', need: 'needed', text: 'В моде есть анимации для Pandora (2 патча, 3 списка FNIS). Без пересборки они не заработают — возможны Т-позы. Ваш «Pandora_Output OSTIM» не меняется.', build: { estimateSec: 50, blocked: null }, built: false }] : [], slots: { full: dagoth ? 255 : 253, fullMax: 254, light: 3456, lightMax: 4096 }, saves, defaultSave: saves[0].file, needsBytes: 1.37 * GiB + 36227936 + (source.kind === 'archive' ? 94 * 1048576 : 0), freeBytes: 271.29 * GiB, blocked: await blocked() ?? (session().state.active ? `Примерка уже идёт: «${session().state.title}». Сначала решите, оставить его или выбросить.` : null) ?? (mod ? tryOnReason(mod) : null) ?? (dagoth ? 'Полных плагинов будет 255 из 254 — игра не загрузит лишние. Освободите полный слот.' : null) };
    },
    async startTryOn(opts: TryOnOptions) {
      const plan = await api.planTryOn(opts.source); if (plan.blocked) throw new Error(plan.blocked); if (plan.installedAs) throw new Error('Примерьте уже установленный мод.');
      if (plan.suggestions.some(s => s.role === 'requirement' && !opts.requirements.includes(s.modId))) throw new Error('Включите требуемые моды на время примерки.');
      if (opts.source.kind !== 'mod' && opts.source.fomodSession) env.fomod(opts.source.fomodSession, true);
      const current = session(); current.source = opts.source; current.state = { ...idleTryOn(), active: true, id: crypto.randomUUID(), phase: 'preparing', title: plan.title, profile: 'DXMod — Примерочная', realProfile: env.profile(), update: plan.update ?? null, items: plan.items.filter(i => i.role === 'tried' || (plan.update && i.role === 'instead' && i.modId === plan.update.modId) || (i.role === 'requirement' ? opts.requirements : opts.instead).includes(i.modId!)), save: opts.save, generators: plan.generators, startedAt: new Date().toISOString(), message: 'Примерочная: распаковка · 10 %' }; emit();
      await delay(450); current.state.message = 'Примерочная: копия Overwrite · 48 % · 1,37 ГБ'; emit(); await delay(600);
      if (opts.pandora) { current.state.message = 'Pandora для примерки · 75 %'; emit(); await delay(600); current.state.generators.forEach(g => { g.built = true; }); }
      current.state.phase = 'ready'; current.state.message = 'Примерка готова. Ваш профиль не меняется.'; return emit();
    },
    async buildTryOnPandora() { requirePhase('ready', 'deciding'); const s = session().state, phase = s.phase; s.phase = 'preparing'; s.message = 'Pandora для примерки · 50 %'; emit(); await delay(700); s.generators.forEach(g => { g.built = true; }); s.phase = phase; return emit(); },
    async tryOnLaunch() { requirePhase('ready', 'deciding'); const reason = await blocked(); if (reason) throw new Error(reason); const s = session().state; s.phase = 'launching'; s.message = 'Запускаем игру в отдельном профиле…'; emit(); await delay(450); s.phase = 'running'; s.runs.push({ n: s.runs.length + 1, at: new Date().toISOString(), durationMs: null, outcome: 'running', eventId: null, crashId: null, note: null }); emit(); await delay(1600); complete(s, scenario === 'crash'); s.phase = 'deciding'; emit(); },
    async getTryOn() { return copy(session().state); },
    async planKeepTryOn() { const s = session().state; requirePhase('ready', 'deciding');
      if (s.update) {
        const u = s.update;
        return { changes: [`Заменит «${u.name}»${u.versionFrom || u.versionTo ? ` (${u.versionFrom ?? '—'} → ${u.versionTo ?? '—'})` : ''}: прежняя папка уедет в dxmod\\replaced, вернуть можно в «Машине времени».`, 'Мод останется на своём месте и включённым, ваши поля сведений сохранятся.', 'Перед изменением DXMod сохранит копию профиля и откроет пачку обновлений.'],
          name: null, nameTaken: false, section: null, saves: s.newSaves.map(save => ({ file: save.file, target: save.file.replace('Save43_', 'Save44_') })), files: s.files.filter(f => !f.changed), blocked: await blocked(),
          warnings: env.mods().some(m => m.id === u.modId && m.name === u.name) ? [] : ['Установленный мод переименован или удалён после начала примерки — оставить обновление нельзя.'] };
      }
      return { changes: [`Мод будет включён в «${s.realProfile}» на своём месте.`, ...s.items.filter(i => i.role === 'instead').map(i => `Будет выключен: «${i.displayName}».`), 'Перед изменением DXMod сохранит копию профиля. Машина времени запишет событие — его можно откатить.'], name: s.items[0]?.staged ? s.title : null, nameTaken: false, section: s.items[0]?.staged ? 'Геймплей' : null, saves: s.newSaves.map(save => ({ file: save.file, target: save.file.replace('Save43_', 'Save44_') })), files: s.files.filter(f => !f.changed), blocked: await blocked(), warnings: s.baseChanged ? ['Профиль изменился после начала примерки: плагины встанут по правилам заново.'] : [] }; },
    keepTryOn: opts => finish(true, opts), discardTryOn: () => finish(false),
    async listTryOnHistory() { return copy(session().history); },
    onTryOn(cb) { listeners.add(cb); cb(copy(session().state)); if (scenario === 'recovering') { const current = session(); setTimeout(() => { current.state.phase = 'deciding'; current.state.recovery = 'DXMod вернул файлы, изменённые игрой (3). Ваш профиль не менялся.'; emit(); }, 2200); } return () => { listeners.delete(cb); }; },
  };
  return api;
}
