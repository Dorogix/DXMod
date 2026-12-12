import type { DxApi, LevelUpPlan, SaveCleanPlan, SaveCounts, SaveDiagnosis, SaveFix, SaveInfo } from './contract';

const copy = <T,>(value: T): T => structuredClone(value);
const mb = 1024 * 1024;
const pause = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

/** Small, deliberately illustrated save-header thumbnails, never presented as gameplay proof. */
function thumbnail(interior: boolean, seed: number) {
  const canvas = document.createElement('canvas'); canvas.width = 480; canvas.height = 200;
  const ctx = canvas.getContext('2d')!;
  const sky = ctx.createLinearGradient(0, 0, 480, 200);
  sky.addColorStop(0, interior ? '#4b393d' : '#8398a6'); sky.addColorStop(1, interior ? '#b18b63' : '#d8c5ab');
  ctx.fillStyle = sky; ctx.fillRect(0, 0, 480, 200);
  if (interior) {
    ctx.fillStyle = '#342d32'; ctx.fillRect(0, 0, 480, 16); ctx.fillRect(35, 0, 17, 200); ctx.fillRect(370, 0, 20, 200);
    ctx.fillStyle = '#c9ab75'; ctx.fillRect(195, 40, 64, 90); ctx.fillStyle = '#554542'; ctx.fillRect(223, 40, 6, 90); ctx.fillRect(195, 80, 64, 6);
    ctx.fillStyle = '#59433b'; ctx.beginPath(); ctx.moveTo(80, 158); ctx.lineTo(320, 150); ctx.lineTo(367, 195); ctx.lineTo(55, 200); ctx.fill();
    ctx.fillStyle = '#e2b976'; ctx.fillRect(135, 132, 5, 26); ctx.beginPath(); ctx.ellipse(137, 128, 3, 8, 0, 0, Math.PI * 2); ctx.fill();
  } else {
    for (let i = 0; i < 3; i++) {
      ctx.fillStyle = ['#7c8792', '#66767b', '#435957'][i]; ctx.beginPath(); ctx.moveTo(0, 200);
      for (let x = 0; x <= 500; x += 55) ctx.lineTo(x, 60 + i * 35 + Math.sin(x * .04 + seed + i) * 28);
      ctx.lineTo(480, 200); ctx.fill();
    }
    ctx.fillStyle = '#6b5850'; ctx.fillRect(270, 112, 105, 88); ctx.fillStyle = '#413e41'; ctx.beginPath(); ctx.moveTo(251, 120); ctx.lineTo(319, 66); ctx.lineTo(392, 120); ctx.fill();
    ctx.fillStyle = '#d7b17c'; ctx.fillRect(289, 139, 18, 22); ctx.fillRect(337, 139, 18, 22);
  }
  const shade = ctx.createLinearGradient(0, 80, 0, 200); shade.addColorStop(0, '#15152000'); shade.addColorStop(1, '#15152070'); ctx.fillStyle = shade; ctx.fillRect(0, 0, 480, 200);
  return canvas.toDataURL('image/png');
}

export function createSavesMock(bridge: { path: () => string; key: () => string; blocked: () => boolean }): Pick<DxApi, 'listSaveInfos' | 'diagnoseSave' | 'planSaveClean' | 'cleanSave' | 'restoreSaveBackup' | 'trashSave' | 'onSaves' | 'planLevelUp' | 'applyLevelUp'> {
  type State = { rows: SaveInfo[]; diagnoses: Map<string, SaveDiagnosis>; xp: Map<string, number>; backups: Map<string, SaveDiagnosis>; replaced: Map<string, SaveDiagnosis[]>; scanned: number; timer?: ReturnType<typeof setTimeout> };
  const states = new Map<string, State>();
  const listeners = new Set<{ key: string; cb: (rows: SaveInfo[]) => void }>();
  const unsupported = (command: string) => {
    const params = new URLSearchParams(location.search);
    if (params.has('savesLegacy') || params.get('saveMissing') === command) throw new Error(`Command ${command} not found`);
    if (params.get('saveError') === command) throw new Error('Не удалось прочитать сейв: доступ к файлу закрыт.');
  };
  const state = () => {
    const key = bridge.key(); const existing = states.get(key); if (existing) return existing;
    const rows: SaveInfo[] = Array.from({ length: 41 }, (_, i) => {
      const n = 41 - i;
      return { file: `${bridge.path()}\\profiles\\V5.4 NO-LORE\\saves\\Save${n}_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_${n % 3 === 0 ? 'RiverwoodSleepingGiantInn' : 'RiverwoodRiverwoodTrader'}_000141_20261113235104_2_1.ess`, name: `Save${n}`, number: n,
        character: 'Лунарис', level: n === 39 ? 81 : n < 12 ? 1 : 2, race: 'Норд', location: n % 3 === 0 ? 'Таверна Спящий великан' : 'Riverwood Trader',
        time: new Date(Date.parse('2026-11-14T23:42:00+02:00') - i * 19 * 60_000).toISOString(), gameDate: `17 Последнего зерна, 4Э 201 · ${String(8 + n % 14).padStart(2, '0')}:24`,
        sizeBytes: Math.round((n === 35 ? 35.4 : n === 34 ? 34.2 : 33.6 + n * .019) * mb), coSaveBytes: Math.round((1.16 + n * .001) * mb),
        screenshot: thumbnail(n % 3 === 0, n), plugins: 1837, health: 'unknown', healthNote: null, hasBackup: false };
    });
    const diagnoses = new Map<string, SaveDiagnosis>();
    for (const row of rows) {
      const bad = row.number === 35, removed = row.number === 29, unattached = row.number === 40;
      const counts: SaveCounts = { scriptInstances: 96420 + (row.number ?? 0) * 18, unattachedInstances: unattached ? 8 : 0, references: 148602, arrays: 3174,
        activeThreads: bad ? 209 : row.number === 41 ? 17 : row.number === 34 ? 29 : 14 + (row.number ?? 0) % 12, suspendedStacks: bad ? 198 : 4, functionMessages: bad ? 12 : 0, undefinedScripts: removed ? 64 : 0 };
      diagnoses.set(row.file, { file: row.file, sizeBytes: row.sizeBytes, papyrusBytes: Math.round(18.6 * mb), counts,
        threadGroups: bad ? [
          { script: 'OCollectorMCM', event: 'OnConfigManagerReady', count: 193, suspended: 193, mod: 'The Collector' },
          { script: 'SKI_ConfigManager', event: 'OnUpdate', count: 9, suspended: 1, mod: 'SkyUI' },
          { script: 'ocollectormain', event: 'OnSceneEnd', count: 4, suspended: 4, mod: 'The Collector' },
          { script: 'OCollectorMCM', event: 'OnInit', count: 1, suspended: 0, mod: 'The Collector' },
          { script: 'ocollectormain', event: 'OnInit', count: 1, suspended: 0, mod: 'The Collector' },
          { script: 'WIFunctionsScript', event: 'OnUpdate', count: 1, suspended: 0, mod: null },
        ] : [{ script: 'SKI_ConfigManager', event: 'OnUpdate', count: counts.activeThreads - 4, suspended: 0, mod: 'SkyUI' }, { script: 'WIFunctionsScript', event: 'OnUpdate', count: 4, suspended: 4, mod: null }],
        undefinedScripts: removed ? [{ script: 'OldCampfireQuest', instances: 48 }, { script: 'OldCampfireAlias', instances: 16 }] : [],
        missingPlugins: removed ? ['OldCampfire.esp'] : [],
        growth: row.number === 1 ? null : { prevFile: rows.find(prev => prev.number === row.number! - 1)!.file, sizeDelta: bad ? Math.round(1.2 * mb) : Math.round(.019 * mb), threadsDelta: bad ? 180 : 1, instancesDelta: bad ? 362 : 18 },
        problems: bad ? [
          { id: 'collector-stacks', severity: 'error', title: '193 зависших потока OCollectorMCM.OnConfigManagerReady', detail: 'Группа приостановлена в ожидании MCM. Обнуление выполняющихся потоков не удаляет эти стеки.', fix: null },
          { id: 'collector-running', severity: 'warning', title: '2 выполняющихся потока The Collector', detail: 'OCollectorMCM.OnInit и ocollectormain.OnInit. Их текущую работу можно остановить, как при очистке сейва в ReSaver.', fix: 'zero-threads' },
        ] : removed ? [
          { id: 'undefined', severity: 'warning', title: '64 экземпляра скриптов удалённого мода', detail: 'OldCampfire больше нет в текущей Data. Если мод нужен, сначала верните его и зависимые плагины.', fix: 'remove-undefined' },
          { id: 'missing-plugin', severity: 'warning', title: 'Отсутствует OldCampfire.esp', detail: 'Очистка скриптов не восстанавливает отсутствующий плагин и его формы.', fix: null },
        ] : unattached ? [{ id: 'unattached', severity: 'warning', title: '8 экземпляров без привязки', detail: 'У этих экземпляров скриптов больше нет объекта владельца.', fix: 'remove-unattached' }] : [],
      });
    }
    // Keep one old file without metadata to demonstrate the filename fallback.
    const source = rows[0];
    const legacy: SaveInfo = { ...copy(source), file: source.file.replace(/Save41_/i, 'Save42_').replace(/\.ess$/i, '_DXModLv5.ess'),
      name: source.file.split(/[\\/]/).pop()!.replace(/^Save41_/i, 'Save42_').replace(/\.ess$/i, '_DXModLv5'),
      time: new Date(Date.parse(source.time) + 60_000).toISOString() };
    rows.unshift(legacy); diagnoses.set(legacy.file, { ...copy(diagnoses.get(source.file)!), file: legacy.file });
    const created = { rows, diagnoses, xp: new Map(rows.map(row => [row.file, row === legacy ? 553 : row.level === 2 ? 103 : 22])), backups: new Map(), replaced: new Map(), scanned: 0 }; states.set(key, created); return created;
  };
  const updateHealth = (s: State, row: SaveInfo) => {
    const d = s.diagnoses.get(row.file)!;
    row.health = d.problems.some(p => p.severity === 'error') ? 'bad' : d.problems.some(p => p.severity === 'warning') ? 'warning' : 'ok';
    const collectorStopped = row.number === 35 && row.hasBackup && !d.threadGroups.some(g => g.mod === 'The Collector' && g.count > g.suspended);
    row.healthNote = collectorStopped ? '2 выполнявшихся потока обнулены · 193 приостановленных остаются' : d.problems[0]?.title ?? `${d.counts.activeThreads} потоков · резкого роста нет`;
  };
  const emit = (s: State, key = bridge.key()) => listeners.forEach(listener => { if (listener.key === key) listener.cb(copy(s.rows)); });
  const scan = (s: State, key: string) => {
    if (s.timer || s.scanned >= s.rows.length) return;
    s.timer = setTimeout(() => { s.timer = undefined; s.scanned = Math.min(s.rows.length, s.scanned + 8); s.rows.slice(0, s.scanned).forEach(row => updateHealth(s, row)); emit(s, key); scan(s, key); }, new URLSearchParams(location.search).has('saveScan') ? 1600 : 230);
  };
  const diagnosis = (file: string) => { const d = state().diagnoses.get(file); if (!d || !state().rows.some(row => row.file === file)) throw new Error('Сейв больше не найден. Обновите список.'); return d; };
  const levelPlan = (file: string, targetLevel: number): LevelUpPlan => {
    diagnosis(file);
    const s = state(), row = s.rows.find(row => row.file === file)!, currentLevel = row.level ?? 1, currentXp = s.xp.get(file) ?? 0;
    const threshold = 75 + 25 * currentLevel;
    const valid = Number.isInteger(targetLevel) && targetLevel > currentLevel && targetLevel <= 81;
    const blocked = currentLevel >= 81 ? `Персонаж уже на уровне ${currentLevel}. DXMod поднимает уровень только до 81 — это все навыки на 100.`
      : currentXp >= threshold ? `В этом сейве уже есть неиспользованное повышение уровня (опыт ${currentXp} из ${threshold}): игра предложит его сама. Загрузите сейв, поднимите уровень в меню навыков, сохранитесь и выберите для редактора уже новый сейв.`
      : targetLevel > 81 ? 'Самый высокий уровень, который поднимает DXMod, — 81 (все навыки на 100).'
      : bridge.blocked() ? 'Игра запущена. Закройте Skyrim перед созданием сейва.'
      : row.number === 40 || new URLSearchParams(location.search).has('levelUpBlocked') ? 'Этот сейв сжат. Добавление опыта в сжатые сейвы пока не поддерживается.'
      : !valid ? 'Выберите целый уровень выше текущего, до 81.' : null;
    if (blocked) return { file, currentLevel, currentXp, threshold, targetLevel, xpToAdd: 0, newXp: currentXp, levelUps: 0, newFile: '', warnings: [], blocked };
    let xpToAdd = 0;
    if (valid) for (let level = currentLevel; level < targetLevel; level++) xpToAdd += 75 + 25 * level;
    const number = Math.max(0, ...s.rows.map(save => Number(save.file.split(/[\\/]/).pop()?.match(/^Save(\d+)_/i)?.[1] ?? 0))) + 1;
    const fields = file.split(/[\\/]/).pop()!.replace(/\.ess$/i, '').replace(/(?:_DXModLv\d+)+$/i, '').replace(/^Save\d+_/i, '').replace(/[^A-Za-z0-9_-]/g, '_');
    const newFile = `Save${number}_${fields}.ess`, levelUps = valid ? targetLevel - currentLevel : 0;
    return { file, currentLevel, currentXp, threshold, targetLevel, xpToAdd, newXp: currentXp + xpToAdd,
      levelUps, newFile,
      warnings: [
        `Ваш сейв не меняется: DXMod создаст рядом новый — ${newFile} (с копией его .skse).`,
        `Уровни поднимаются в меню навыков по одному: загрузите новый сейв, откройте меню навыков (Tab → Навыки), и игра предложит повысить уровень ${levelUps} раз(а) — каждый раз выбор здоровья, магии или запаса сил и очко перка, как при обычной игре.`,
        'После повышений сохранитесь в новую ячейку.',
        `В меню загрузки игры новый сейв выглядит точно как исходный${row.number === null ? '' : `: «Сохранение ${row.number}»`}, тот же уровень, место и время. Узнать его можно так: после загрузки откройте меню навыков — у нового сейва игра сразу предложит повысить уровень.`,
      ],
      blocked: null };
  };
  const plan = (file: string, fixes: SaveFix[], threadScripts: string[]): SaveCleanPlan => {
    const d = diagnosis(file);
    return { file, threadScripts: [...new Set(threadScripts)], fixes: [...new Set(fixes)].map(fix => {
      const count = fix === 'zero-threads' ? d.threadGroups.filter(g => threadScripts.includes(g.script)).reduce((sum, g) => sum + Math.max(0, g.count - g.suspended), 0) : fix === 'remove-unattached' ? d.counts.unattachedInstances : d.counts.undefinedScripts;
      return { fix, count, detail: fix === 'zero-threads' ? `${count} выполняющихся потока: ${threadScripts.join(', ') || 'скрипты не выбраны'}. Приостановленные стеки сохраняются.` : fix === 'remove-unattached' ? `${count} экземпляров скриптов без объекта владельца` : `${count} экземпляров скриптов, отсутствующих в текущей Data` };
    }), warnings: ['Обнуление потоков останавливает текущую работу выбранных скриптов. Состояние квестов нужно проверить в игре.', ...(d.missingPlugins.length ? ['В сейве есть отсутствующие плагины. Очистка их не восстанавливает.'] : [])],
    blocked: bridge.blocked() || new URLSearchParams(location.search).has('saveBlocked') ? 'Игра запущена. Закройте Skyrim перед изменением сейва.' : !fixes.length ? 'Выберите хотя бы одно действие.' : fixes.includes('zero-threads') && !threadScripts.length ? 'Выберите скрипты для обнуления потоков.' : null };
  };
  return {
    async listSaveInfos() { unsupported('list_save_infos'); const s = state(); scan(s, bridge.key()); return copy(s.rows); },
    async diagnoseSave(file) { unsupported('diagnose_save'); await pause(220); return copy(diagnosis(file)); },
    async planLevelUp(file, targetLevel) { unsupported('plan_level_up'); await pause(200); return copy(levelPlan(file, targetLevel)); },
    async applyLevelUp(file, targetLevel) {
      unsupported('apply_level_up'); const key = bridge.key();
      const preview = levelPlan(file, targetLevel); if (preview.blocked) throw new Error(preview.blocked);
      await pause(300);
      if (key !== bridge.key()) throw new Error('Профиль изменился. Выберите сейв заново.');
      const fresh = levelPlan(file, targetLevel); if (fresh.blocked) throw new Error(fresh.blocked);
      const s = state(), source = s.rows.find(row => row.file === file)!;
      // Save43_… keeps Save41's header number 41 and level 2; only XP changes.
      // The game grants the levels, attributes and perk points after loading.
      const created: SaveInfo = { ...copy(source), file: file.replace(/[^\\/]+$/, fresh.newFile), name: fresh.newFile.replace(/\.ess$/i, ''),
        time: new Date().toISOString(), hasBackup: false, levelUp: { source: file.split(/[\\/]/).pop()!, targetLevel } };
      s.xp.set(created.file, fresh.newXp); s.diagnoses.set(created.file, { ...copy(diagnosis(file)), file: created.file });
      s.rows.unshift(created); updateHealth(s, created); emit(s); return copy(created);
    },
    async planSaveClean(file, fixes, threadScripts) { unsupported('plan_save_clean'); await pause(200); return copy(plan(file, fixes, threadScripts)); },
    async cleanSave(file, fixes, threadScripts) {
      unsupported('clean_save'); const preview = plan(file, fixes, threadScripts); if (preview.blocked) throw new Error(preview.blocked);
      await pause(300); const latest = plan(file, fixes, threadScripts); if (latest.blocked) throw new Error(latest.blocked);
      const s = state(), d = diagnosis(file), before = copy(d.counts);
      // Preserve the first original even when the user performs another cleaning pass.
      if (!s.backups.has(file)) s.backups.set(file, copy(d));
      for (const fix of latest.fixes) {
        if (fix.fix === 'zero-threads') { d.counts.activeThreads -= fix.count; d.threadGroups = d.threadGroups.map(g => threadScripts.includes(g.script) ? { ...g, count: g.suspended } : g).filter(g => g.count > 0); }
        if (fix.fix === 'remove-unattached') { d.counts.scriptInstances -= d.counts.unattachedInstances; d.counts.unattachedInstances = 0; }
        if (fix.fix === 'remove-undefined') { d.counts.scriptInstances -= d.counts.undefinedScripts; d.counts.undefinedScripts = 0; d.undefinedScripts = []; }
      }
      if (d.growth) { d.growth.threadsDelta -= before.activeThreads - d.counts.activeThreads; d.growth.instancesDelta -= before.scriptInstances - d.counts.scriptInstances; }
      d.problems = d.problems.filter(p => !p.fix || !fixes.includes(p.fix));
      const collectorRunning = d.threadGroups.filter(g => g.mod === 'The Collector' && g.count > g.suspended);
      if (s.rows.find(row => row.file === file)?.number === 35 && fixes.includes('zero-threads') && collectorRunning.length) {
        const count = collectorRunning.reduce((sum, g) => sum + g.count - g.suspended, 0);
        d.problems.push({ id: 'collector-running', severity: 'warning', title: `${count} ${count === 1 ? 'выполняющийся поток' : 'выполняющихся потока'} The Collector`, detail: `Остались: ${collectorRunning.map(g => `${g.script}.${g.event}`).join(', ')}.`, fix: 'zero-threads' });
      }
      const row = s.rows.find(row => row.file === file)!; row.hasBackup = true; updateHealth(s, row); emit(s);
      return { file, backup: `${bridge.path()}\\dxmod\\saves-backup\\${row.name}.ess`, before, after: copy(d.counts), message: `Сейв очищен. ${latest.fixes.map(f => `${f.count} ${f.fix === 'zero-threads' ? 'выполняющихся потока обнулены' : 'экземпляров удалено'}`).join('; ')}. Оригинал сохранён.` };
    },
    async restoreSaveBackup(file) {
      unsupported('restore_save_backup'); if (bridge.blocked()) throw new Error('Закройте игру перед восстановлением.');
      const s = state(), backup = s.backups.get(file); if (!backup) throw new Error('Оригинал не найден.');
      s.replaced.set(file, [...(s.replaced.get(file) ?? []), copy(diagnosis(file))]); s.diagnoses.set(file, copy(backup)); const row = s.rows.find(row => row.file === file)!; row.hasBackup = true; updateHealth(s, row); row.healthNote = 'Оригинал восстановлен · очищенная версия сохранена в резервной папке'; emit(s);
    },
    async trashSave(file) { unsupported('trash_save'); if (bridge.blocked()) throw new Error('Закройте игру перед переносом.'); const s = state(); diagnosis(file); s.rows = s.rows.filter(row => row.file !== file); emit(s); },
    onSaves(cb) { const key = bridge.key(), listener = { key, cb }; listeners.add(listener); try { unsupported('list_save_infos'); const s = state(); cb(copy(s.rows)); scan(s, key); } catch { /* Read errors are surfaced by listSaveInfos in the screen. */ } return () => { listeners.delete(listener); }; },
  };
}
