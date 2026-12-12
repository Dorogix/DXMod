import type { DxApi, PreflightIssue, RegenOptions, RegenPlan, RegenReason, RegenReport, RegenResult, RegenRun, RegenSettings, RegenStatus, RegenTool, TimelineEvent } from './contract';
import { emptyRegen, regenDefaults, regenNames } from './regenCompat';

const copy = <T,>(v: T): T => structuredClone(v);
const stamp = '2026-11-16T20:41:43+02:00';
const werewolf = 'ANIM - Werewolf and Vampire Lord for OStim (Lirael)';
const reason = (kind: RegenReason['kind'], text: string, certainty: RegenReason['certainty'], mods: string[] = [], count: number | null = null): RegenReason => ({ id: `${kind}:${mods[0] ?? 'plugins'}`, kind, text, certainty, mods, count, plugins: [], severity: certainty === 'maybe' ? 'info' : 'warning', at: null });

function fixtures(profile: string): RegenReport {
  const scenario = new URLSearchParams(location.search).get('regen') ?? 'fresh';
  const lore = profile === 'V5.4 LORE';
  const plan = (tool: RegenTool): RegenPlan => ({ mode: ['pandora', 'bodyslide'].includes(tool) ? 'unattended' : 'window', blocked: null,
    estimateSec: tool === 'pandora' ? 40 : null, estimateText: tool === 'pandora' ? '≈ 40 с' : tool === 'bodyslide' ? '≈ 2 с для 44 комплектов; полная сборка не измерялась' : tool === 'synthesis' ? '≈ 80 с по журналу автора' : 'часы; на этом ПК не измерялось',
    newPatches: [], presets: [], preset: null, outfits: null, needsBytes: tool === 'pandora' ? 88800000 : tool === 'bodyslide' ? 19880000000 : null, warnings: [] });
  const row = (tool: RegenTool, mod: string, bytes: number, files: number, verdict: RegenStatus['verdict'], basis: RegenStatus['basis'], reasons: RegenReason[], notes: string[]): RegenStatus => ({ tool, name: regenNames[tool], profile, verdict, basis, reasons, reasonCount: reasons.length, notes,
    output: { mod, enabled: true, bytes, files, builtAt: null, builtAtSource: 'unknown', builtBy: 'elsewhere', builtForProfile: null, sharedWithProfiles: tool === 'pandora' ? [] : [lore ? 'V5.4 NO-LORE' : 'V5.4 LORE'] },
    inputs: { units: 0, files: 0 }, rebuild: plan(tool), undo: { available: false, builtAt: null, reason: 'DXMod этот вывод не пересобирал' }, checkedAt: stamp });
  const pandora = row('pandora', lore ? 'Pandora_Output' : 'Pandora_Output OSTIM', lore ? 15800000 : 44400000, lore ? 239 : 318, 'fresh', lore ? 'log' : 'record', [], [
    'Патч «Fill Her Up» выключен в Pandora — это ваш выбор, DXMod его не меняет.',
    '8 списков FNIS Pandora не берёт: нет файла поведения (например, «OJailbang»). На устаревание это не влияет.',
    ...(lore ? ['Вывод «Pandora_Output» собран не на этом ПК, у автора сборки. Набор патчей и списков совпадает, но версии файлов DXMod проверить не может.'] : ['Последний запуск DXMod: 16.11 20:41 · 39 с · 188 списков FNIS.'])]);
  pandora.inputs = { units: lore ? 53 : 295, files: 87143 };
  if (!lore) {
    Object.assign(pandora.output!, { builtAt: stamp, builtAtSource: 'dxmod', builtBy: 'dxmod', builtForProfile: profile });
    pandora.undo.reason = 'Прежний вывод не сохранён.';
  }
  if (!lore && ['stale', 'patches', 'running', 'queued', 'recovery', 'notice', 'failed'].includes(scenario)) {
    pandora.verdict = 'stale';
    pandora.reasons = [reason('mod-enabled', `После сборки Pandora (16.11 20:41, по записи DXMod) включён мод «${werewolf}»: 4 списка FNIS, 843 анимации.`, 'exact', [werewolf], 843)];
    pandora.reasonCount = 1;
    if (scenario === 'patches') {
      pandora.rebuild.newPatches = [{ code: 'estrus', name: 'Estrus OStim', mod: 'GMPL - Estrus - OStim Edition' }, { code: 'iommar', name: 'Immersive OStim', mod: 'Immersive OStim' }];
      pandora.reasons.push(reason('patch-new', 'Новый патч Estrus OStim (estrus) ещё не отмечен в Pandora. Без выбора он не войдёт в сборку.', 'exact', ['GMPL - Estrus - OStim Edition'])); pandora.reasonCount++;
    }
  }
  const body = row('bodyslide', 'Bodyslide Output ORIGINAL', 9940000000, 11776, 'likely-stale', 'log', [reason('set-new-unbuilt', '41 модель BodySlide никогда не собиралась. Вещи без моделей могут быть невидимыми.', 'likely', ['GMPL - BaboDialogue OStim'], 41)], [
    '3 733 модели собраны: ORIGINAL — 3 705, 6 Clothing Sets — 26, OSTIM — 2.',
    'С каким пресетом собран «Bodyslide Output ORIGINAL», DXMod не знает: сборку делал автор. При пересборке выберите пресет.',
    'Cinematic - BodySlide Character Parts: 170 готовых моделей. Можно отметить этот мод как папку вывода.' ]);
  Object.assign(body.rebuild, { presets: ['- Zeroed Sliders -', '_ClothingSets6 Zeroed', '_Anatomica Current Body'], outfits: 41,
    warnings: ['Пресет ORIGINAL неизвестен. Последний выбранный в окне BodySlide: «- Zeroed Sliders -» — это подсказка, а не рецепт.', 'BodySlide 5.8.2: если появилось окно с ошибками, закройте его — DXMod дождётся.', 'Вывод общий с другим профилем: пересборка изменит его и там.'] });
  body.inputs = { units: 5877, files: 13089 };
  const synthesis = row('synthesis', 'Synthesis_Output', 2100000, 28, 'likely-stale', 'log', [reason('plugin-added', 'Synthesis.esp собран 29.10 автором сборки (по журналу Synthesis). С тех пор появились 104 новых плагина, из них 46 с записями, которые патчеры правят: OStim.esp, ZaZAnimationPack.esm, Obi’s Elven Assassin.esp.', 'likely', ['OStim Standalone'], 104)], ['Патчеры не видели новые вещи. Убраны Chocolate Poise - Reforged.esp и ещё 2 плагина.']);
  Object.assign(synthesis.output!, { builtAt: '2026-10-29T15:48:48+03:00', builtAtSource: 'tool-log' });
  const dyn = row('dyndolod', 'Seasonal DynDOLOD_Output', 40500000000, 5524, 'maybe-stale', 'times', [reason('plugin-added', 'После генерации LOD появились 12 плагинов с объектами в открытом мире. BaboInteractiveDia.esp: 4 803 объекта, 1 136 участков земли. Дальние объекты могут не совпадать с миром.', 'maybe', ['GMPL - BaboDialogue OStim'], 12)], ['Когда собран вывод, неизвестно: он пришёл со сборкой, журнала нет. Время файлов — время распаковки.', 'Пересобирать не обязательно: делайте это, если заметны ошибки вдали.']);
  const tex = row('texgen', 'Seasonal TexGen_Output', 465000000, 8197, 'maybe-stale', 'times', [reason('resources-updated', 'После установки вывода менялись ресурсы дальних объектов; проверено только по времени файлов.', 'maybe')], ['Дата генерации неизвестна. TexGen → DynDOLOD: запускайте последовательно.']);
  const xlod = row('xlodgen', 'Seasonal SSE_LodGen', 21100000000, 237909, 'maybe-stale', 'log', [reason('plugin-added', 'LOD земли, вероятно, собран 11.09 на 2 194 плагинах. Сейчас 39 новых плагинов меняют землю: 2 786 участков. Связь журнала с выводом не доказана.', 'maybe', [], 39)], ['Журнал xLODGen: 26 мин 32 с у автора сборки.']);
  for (const item of [synthesis, dyn, tex, xlod]) item.rebuild.warnings = ['Вывод включён также в другом профиле. Пересборка изменит его и там.'];
  dyn.rebuild.needsBytes = dyn.output!.bytes; tex.rebuild.needsBytes = tex.output!.bytes; xlod.rebuild.needsBytes = xlod.output!.bytes;
  dyn.rebuild.blocked = 'DynDOLOD не найден — скачайте инструмент в этой карточке.';
  tex.rebuild.blocked = 'TexGen не найден — скачайте инструмент в этой карточке.';
  synthesis.rebuild.warnings.push('Synthesis откроется с окном. Нажмите Run; DXMod проверит результат, когда окно закроется.');
  if (scenario === 'no-output') { tex.verdict = 'no-output'; tex.output = null; }
  if (scenario === 'output-off') { pandora.verdict = 'output-off'; pandora.output!.enabled = false; pandora.rebuild.blocked = 'Мод вывода выключен в профиле.'; }
  if (scenario === 'unknown') { pandora.verdict = 'unknown'; pandora.basis = 'none'; }
  const run: RegenRun = { tool: 'pandora', unattended: true, phase: 'running', startedAt: stamp, detail: 'Собираем поведение · 188 списков FNIS', eventId: null };
  return { ...emptyRegen(), profile, items: [pandora, body, synthesis, tex, dyn, xlod], checkedAt: stamp, durationMs: 246,
    running: ['running', 'queued'].includes(scenario) ? run : null, queued: scenario === 'queued' ? { ...run, tool: 'bodyslide', phase: 'queued', startedAt: null, detail: 'Ожидает завершения Pandora' } : null,
    recovery: scenario === 'recovery' ? 'Завершаем откат прерванной сборки Pandora. Прежний вывод восстанавливается из резервной копии.' : null,
    notice: scenario === 'notice' ? { tool: 'pandora', text: 'Вывод Pandora устарел: включён новый мод с 843 анимациями.', at: stamp } : null };
}

export function createRegenMock(bridge: { key: () => string; profile: () => string; blocked: () => boolean; record: (badge: NonNullable<TimelineEvent['regen']>, detail: string) => string }) {
  const states = new Map<string, RegenReport>(), settings = new Map<string, RegenSettings>(), backups = new Map<string, RegenStatus>();
  const listeners = new Set<(r: RegenReport) => void>();
  const supported = () => { if (new URLSearchParams(location.search).has('regenLegacy')) throw new Error('Command get_regen_status not found'); };
  const state = () => { const key = bridge.key(); if (!states.has(key)) states.set(key, fixtures(bridge.profile())); return states.get(key)!; };
  const emit = () => listeners.forEach(cb => cb(copy(state())));
  let active: { key: string; cancelled: boolean } | null = null;
  let waiting: { key: string; tool: RegenTool; unattended: boolean; opts?: Omit<RegenOptions, 'unattended'>; resolve: (r: RegenResult) => void; reject: (e: unknown) => void } | null = null;
  const service = {
    async getRegenStatus() { supported(); return copy(state()); },
    async planRebuild(tool: RegenTool) { supported(); const plan = copy(state().items.find(s => s.tool === tool)!.rebuild); if (bridge.blocked()) plan.blocked = 'Игра или MO2 запущены.'; if (new URLSearchParams(location.search).has('regenBlocked')) plan.blocked = 'Недостаточно свободного места для резервной копии вывода.'; if (state().recovery) plan.blocked = state().recovery; return plan; },
    async rebuildOutput(tool: RegenTool, unattended: boolean, opts?: Omit<RegenOptions, 'unattended'>): Promise<RegenResult> {
      const plan = await service.planRebuild(tool);
      if (plan.blocked) throw new Error(plan.blocked);
      if (plan.mode === 'none' || unattended && plan.mode !== 'unattended') throw new Error('Доступен только запуск с окном.');
      if (unattended && tool === 'bodyslide' && !opts?.preset) throw new Error('Выберите пресет BodySlide.');
      const report = state(), item = report.items.find(s => s.tool === tool)!;
      if (active || report.running) {
        if (waiting || report.queued) throw new Error('В очереди уже есть пересборка.');
        return new Promise<RegenResult>((resolve, reject) => {
          waiting = { key: bridge.key(), tool, unattended, opts: copy(opts), resolve, reject };
          report.queued = { tool, unattended, phase: 'queued', startedAt: null, detail: 'Ожидает завершения текущего инструмента', eventId: null }; emit();
        });
      }
      const run = { key: bridge.key(), cancelled: false }; active = run;
      const previous = copy(item);
      report.running = { tool, unattended, phase: 'preparing', startedAt: new Date().toISOString(), detail: 'Сохраняем прежний вывод', eventId: null }; emit();
      try {
        for (const [phase, detail] of [['running', unattended ? 'Собираем выбранные входные данные' : 'Инструмент открыт. Завершите сборку и закройте окно.'], ['verifying', 'Проверяем файлы и журнал инструмента'], ['merging', 'Переносим проверенный вывод']] as const) {
          await new Promise(resolve => setTimeout(resolve, 900));
          if (run.cancelled) break;
          report.running = { ...report.running!, phase, detail }; if (bridge.key() === run.key) emit();
        }
        const failed = new URLSearchParams(location.search).get('regen') === 'failed';
        const result = run.cancelled ? 'interrupted' : failed ? 'failed' : 'ok';
        const message = result === 'ok' ? `${regenNames[tool]}: вывод пересобран. 4 новых, 150 изменённых файлов.` : result === 'failed' ? 'Проверка вывода не пройдена. Прежние файлы сохранены.' : 'Пересборка отменена. Прежний вывод восстановлен.';
        const eventId = bridge.key() === run.key ? bridge.record({ tool, result, reasons: item.reasonCount }, item.reasons.map(r => r.text).join(' ') + ' ' + message) : null;
        if (result === 'ok') {
          Object.assign(item, { verdict: 'fresh', basis: 'record', reasons: [], reasonCount: 0 });
          item.rebuild.newPatches = [];
          if (tool === 'pandora' && previous.output) {
            backups.set(`${run.key}:${tool}`, previous);
            item.undo = { available: true, builtAt: previous.output.builtAt, reason: null };
          } else item.undo = { available: false, builtAt: null, reason: `Возврат прежнего вывода ${regenNames[tool]} недоступен.` };
          if (item.output) Object.assign(item.output, { builtAt: new Date().toISOString(), builtBy: 'dxmod', builtAtSource: 'dxmod' });
        }
        return { ok: result === 'ok', message, run: null, eventId, status: copy(item) };
      } finally {
        report.running = null; active = null;
        const next = waiting; waiting = null;
        if (next) {
          states.get(next.key)!.queued = null;
          if (bridge.key() === next.key) void service.rebuildOutput(next.tool, next.unattended, next.opts).then(next.resolve, next.reject);
          else next.reject(new Error('Профиль изменён. Ожидающая пересборка отменена.'));
        }
        if (bridge.key() === run.key) emit();
      }
    },
    async cancelRebuild() {
      supported();
      if (state().queued) {
        state().queued = null;
        if (waiting) { const next = waiting; waiting = null; next.resolve({ ok: false, message: 'Пересборка удалена из очереди.', run: null, eventId: null, status: copy(state().items.find(s => s.tool === next.tool)!) }); }
      } else if (active) active.cancelled = true;
      else state().running = null;
      emit();
    },
    async undoRebuild(tool: RegenTool): Promise<RegenResult> {
      supported();
      if (bridge.blocked() || state().running || state().recovery) throw new Error('Дождитесь завершения игры или инструмента.');
      const key = `${bridge.key()}:${tool}`, previous = backups.get(key), current = state().items.find(s => s.tool === tool)!;
      if (!current.undo?.available || !previous) throw new Error(current.undo?.reason ?? 'Прежний вывод недоступен или изменён после сборки.');
      const restored = copy(previous);
      restored.undo = { available: false, builtAt: null, reason: 'Прежний вывод уже возвращён.' };
      state().items = state().items.map(s => s.tool === tool ? restored : s);
      backups.delete(key); emit();
      return { ok: true, message: 'Прежний вывод возвращён.', run: null, eventId: null, status: copy(restored) };
    },
    async setRegenOutputMod(tool: RegenTool, mod: string, isOutput: boolean) { supported(); if (bridge.blocked() || state().running) throw new Error('Дождитесь завершения игры или инструмента.'); const s = state().items.find(s => s.tool === tool)!; s.notes = [...s.notes.filter(n => !n.startsWith(`${mod}:`)), `${mod}: ${isOutput ? 'отмечен как папка вывода' : 'снята отметка папки вывода'}.`]; emit(); return copy(s); },
    async getRegenSettings() { supported(); return copy(settings.get(bridge.key()) ?? regenDefaults); },
    async setRegenSettings(s: RegenSettings) { supported(); settings.set(bridge.key(), copy(s)); emit(); return copy(s); },
    onRegen(cb: (r: RegenReport) => void) { listeners.add(cb); cb(copy(new URLSearchParams(location.search).has('regenLegacy') ? emptyRegen() : state())); return () => { listeners.delete(cb); }; },
  } satisfies Pick<DxApi, 'getRegenStatus' | 'planRebuild' | 'rebuildOutput' | 'cancelRebuild' | 'undoRebuild' | 'setRegenOutputMod' | 'getRegenSettings' | 'setRegenSettings' | 'onRegen'>;
  return { ...service, preflightIssues(): PreflightIssue[] {
    if (new URLSearchParams(location.search).has('regenLegacy')) return [];
    return state().items.filter(s => s.verdict !== 'fresh' && s.verdict !== 'unknown').map(s => ({
      id: `regen:${s.tool}`, regenTool: s.tool, severity: ['pandora', 'bodyslide'].includes(s.tool) ? 'warning' : 'info', category: 'generators',
      title: `${regenNames[s.tool]}: ${s.verdict === 'stale' ? 'вывод устарел' : s.verdict === 'maybe-stale' ? 'вывод может быть устаревшим' : s.verdict === 'output-off' ? 'вывод выключен' : s.verdict === 'no-output' ? 'нет вывода' : 'вывод вероятно устарел'}`,
      detail: s.reasons.map(r => r.text).join(' ') || s.notes[0] || '', items: [], itemCount: 0, fixLabel: null, fixRisk: null, ignorable: true,
    }));
  } };
}
