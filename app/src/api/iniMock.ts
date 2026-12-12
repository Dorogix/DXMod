import type { DxApi, IniDocument, IniEdit, IniEntry, IniFileGroups, IniFileKind, IniFileRow, IniHint, IniSavePlan, TimelineEvent } from './contract';
import { iniUnavailable, sameIniValue, unavailableIni } from './iniCompat';
import { bindingSetting, keymapFixture, readMockChord } from './keymapMock';
import { chordName } from '../components/keymapKeys';

type Methods = Pick<DxApi, 'listIniFiles' | 'getIniFile' | 'searchIni' | 'planIniEdits' | 'saveIniEdits' | 'undoIniEdit' | 'compareIniPreset' | 'openIniExternally'>;
const copy = <T,>(value: T): T => structuredClone(value);
const hint: IniHint = { title: 'Угол обзора мира', text: 'Угол обзора камеры в игровом мире, в градусах. Значение рук от первого лица задаётся отдельно.', type: 'float', range: { min: 60, max: 120 }, values: null, tags: ['interface'], caution: null, sources: [{ title: 'STEP: Skyrim INI / Display', url: 'https://stepmodifications.org/wiki/Guide:Skyrim_INI/Display' }], checkedOn: '2026-11-18' };
const entry = (section: string, key: string, value: string, extra: Partial<IniEntry> = {}): IniEntry => ({ section, key, value, line: 1, occurrences: 1, inlineComment: null, authorComment: null, effective: null, default: null, differsFromDefault: null, hint: null, issues: [], protected: null, ...extra });
const protectedText = 'Этот ключ нужен для запуска через DXMod и MO2 — они допишут его перед игрой.';

/** Synthetic fixture matching the owner's census; no build files are read or written. */
export function createIniMock(bridge: { key: () => string; profile: () => string; path: () => string; blocked: () => string | null; record: (title: string, detail: string, fileEdits: TimelineEvent['fileEdits']) => TimelineEvent }): Methods {
  const scenario = new URLSearchParams(location.search).get('ini') ?? '';
  const stores = new Map<string, Map<string, IniDocument>>();
  const initializing = new Map<string, Promise<Map<string, IniDocument>>>();
  const history = new Map<string, { context: string; before: IniDocument; after: string }>();
  let conflictTriggered = false;
  const row = (id: string, name: string, kind: IniFileKind, extra: Partial<IniFileRow> = {}): IniFileRow => {
    const profile = ['game', 'prefs', 'custom'].includes(kind), editable = profile || kind === 'skse' || kind === 'mcm';
    const relPath = profile ? name : kind === 'skse' ? `SKSE\\Plugins\\${name}` : kind === 'mcm' ? `MCM\\Settings\\${name}` : name;
    return { id, name, kind, scope: profile ? 'profile' : 'mod', modId: profile ? null : 42, modName: profile ? null : name.replace(/\.ini$/, ''), relPath, path: profile ? `${bridge.path()}\\profiles\\${bridge.profile()}\\${name}` : `${bridge.path()}\\mods\\${name.replace(/\.ini$/, '')}\\${relPath}`, editable, readOnlyReason: editable ? null : kind === 'plugin-ini' ? 'INI плагинов доступны только для чтения. Их значения участвуют в цепочке.' : 'Этот тип INI доступен только для чтения.', overriddenBy: null, rewrittenByGame: false, keys: 0, issues: 0, encoding: 'ascii', bom: false, lineEnd: 'crlf', sizeBytes: 0, ...extra };
  };
  const digest = async (text: string) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)))].map(b => b.toString(16).padStart(2, '0')).join('');
  const refresh = async (doc: IniDocument, initial = false) => {
    if (initial) {
      let text = '', line = 1;
      for (const section of [...new Set(doc.entries.map(e => e.section))]) {
        if (section) { text += `[${section}]\r\n`; line++; }
        for (const e of doc.entries.filter(e => e.section === section)) {
          if (e.authorComment) { text += `; ${e.authorComment}\r\n`; line++; }
          e.line = line++; text += `${e.key}=${e.value}${e.inlineComment ? ' ' + e.inlineComment : ''}\r\n`;
        }
        if (section === 'NavMesh') { text += '[NavMesh]\r\n'; line++; for (const e of doc.entries.filter(e => e.section === section)) { text += `${e.key}=${e.value}\r\n`; line++; } }
      }
      doc.text = text;
    }
    doc.sections = [...new Set(doc.entries.map(e => e.section))].map(name => ({ name, line: Math.max(1, (doc.text ?? '').split(/\r?\n/).findIndex(l => l === `[${name}]`) + 1), keys: doc.entries.filter(e => e.section === name).length, duplicate: doc.entries.some(e => e.section === name && e.occurrences > 1) }));
    doc.file.keys = doc.entries.length; doc.file.issues = doc.entries.filter(e => e.issues.length).length; doc.file.sizeBytes = new TextEncoder().encode(doc.text ?? '').length;
    doc.sha256 = await digest(doc.text ?? '');
    for (const e of doc.entries) e.differsFromDefault = e.default ? !sameIniValue(e.value, e.default.value) : null;
  };
  const build = async () => {
    const context = bridge.key();
    if (stores.has(context)) return stores.get(context)!;
    const docs = new Map<string, IniDocument>();
    const add = async (file: IniFileRow, entries: IniEntry[]) => { const doc: IniDocument = { file, entries, sha256: '', text: '', sections: [] }; await refresh(doc, true); docs.set(file.id, doc); };
    const game = [entry('Display', 'fDefaultWorldFOV', '100', { hint, default: { value: '65', source: 'Skyrim_Default.ini' } }), entry('Camera', 'fMouseWheelZoomSpeed', '10.00', { default: { value: '10.00', source: 'Skyrim_Default.ini' } }), entry('Papyrus', 'fUpdateBudgetMS', '1.2', { default: { value: '1.2', source: 'Skyrim_Default.ini' } }), entry('Archive', 'bInvalidateOlderFiles', '0', { default: { value: '1', source: 'Skyrim_Default.ini' } }), entry('Launcher', 'bEnableFileSelection', '1', { protected: protectedText, issues: [{ kind: 'protected', severity: 'info', text: 'нужен для запуска' }] }), entry('General', 'sLanguage', 'RUSSIAN'), entry('Papyrus', 'bEnableLogging', '0')];
    const custom = [entry('Display', 'fDefaultWorldFOV', '96.42', { hint, default: { value: '65', source: 'Skyrim_Default.ini' } }), entry('Camera', 'fMouseWheelZoomSpeed', '10', { default: { value: '10.00', source: 'Skyrim_Default.ini' } })];
    game.push(entry('Display', 'fShadowLODMaxStartFade', '12288', { default: { value: '12288.0000', source: 'Skyrim_Default.ini' } }), entry('General', 'sIntroSequence', 'BGS_LOGO.BIK', { default: null }));
    custom.push(entry('Display', 'fShadowLODMaxStartFade', '12288.0000'), entry('General', 'sIntroSequence', 'BGS_LOGO.BIK', { default: null }));
    const clashes = [
      ['Display', 'fLightLODRange', '10240', '24576'], ['Grass', 'fGrassFadeRange', '3532', '6144'],
      ['Papyrus', 'bBackgroundLoadVMData', '0', '1'], ['Audio', 'uMaxSizeForCachedSound', '262144', '4096'],
      ['Display', 'fDefault1stPersonFOV', '75', '80'], ['Grass', 'fGrassMaxStartFadeDistance', '7000', '14000'],
      ['Grass', 'fGrassMinStartFadeDistance', '0', '400'], ['Grass', 'fGrassStartFadeDistance', '3500', '7000'],
      ['General', 'uExteriorCellBuffer', '36', '64'], ['General', 'uInteriorCellBuffer', '3', '6'],
      ['Decals', 'uMaxSkinDecals', '100', '200'], ['Decals', 'uMaxSkinDecalPerActor', '20', '40'],
      ['Display', 'fDecalLifetime', '30', '60'], ['Display', 'fShadowDistance', '4000', '8000'],
      ['Display', 'fInteriorShadowDistance', '3000', '4000'], ['LOD', 'fLODFadeOutMultActors', '6', '12'],
      ['LOD', 'fLODFadeOutMultItems', '3', '10'], ['LOD', 'fLODFadeOutMultObjects', '5', '15'],
      ['Display', 'fLightLODStartFade', '3500', '5000'],
    ];
    for (const [section, key, from, to] of clashes) { game.push(entry(section, key, from)); custom.push(entry(section, key, to)); }
    const prefs = Array.from({ length: 13 }, (_, i) => entry('Display', i === 0 ? 'bSAOEnable' : `iShadowQuality${i}`, i === 0 ? '1' : '2', { default: { value: i === 0 ? '1' : '1', source: 'Skyrim/SkyrimPrefs.ini' } }));
    for (let i = 0; i < 13; i++) prefs.push(entry('NavMesh', i === 0 ? 'fPointSize' : `fNavmeshDistance${i}`, '2.0', { occurrences: 2, issues: [{ kind: 'duplicate', severity: 'warning', text: 'Ключ записан дважды (раздел [NavMesh] повторяется). Какой из них читает игра, неизвестно — DXMod меняет оба.' }] }));
    for (let i = 0; i < 34; i++) game.push(entry('LightingShader', `fPluginSetting${i}`, '1'));
    game.push(entry('LightingShader', 'fPluginSameValue', '2.00'));
    await add(row('game', 'Skyrim.ini', 'game'), game); await add(row('prefs', 'SkyrimPrefs.ini', 'prefs'), prefs); await add(row('custom', 'SkyrimCustom.ini', 'custom'), custom);
    const overrides = [entry('Papyrus', 'fUpdateBudgetMS', '0.45'), ...prefs.slice(0, 13).map(e => entry(e.section, e.key, '0')), ...game.filter(e => e.section === 'LightingShader').map(e => entry(e.section, e.key, '2'))];
    for (let i = 0; i < 24; i++) await add(row(`plugin-${i}`, i === 0 ? 'NAT-ENB.ini' : `Plugin-${i + 1}.ini`, 'plugin-ini'), overrides.filter((_, j) => j % 24 === i));
    const keymap = keymapFixture(bridge.profile());
    const keyFiles = new Map<string, typeof keymap.bindings>();
    for (const b of [...keymap.bindings, ...keymap.possible]) if (b.file?.id && b.file.relPath.endsWith('.ini')) {
      const list = keyFiles.get(b.file.id) ?? []; list.push(b); keyFiles.set(b.file.id, list);
    }
    const addKeyFiles = async () => {
    for (const [id, bindings] of keyFiles) {
      const b = bindings[0], f = b.file!;
      const entries = bindings.map(b => entry(bindingSetting(b).section, bindingSetting(b).key, b.raw, { keyBindingId: b.source === 'possible' ? null : b.id, authorComment: b.note }));
      if (b.id === 'risa') entries.push(...['Ctrl','Shift','Alt'].map(m => entry('General', `Hotkey${m}`, '0')));
      await add(row(id, f.relPath.split('\\').pop()!, b.source === 'mcm-helper' ? 'mcm' : 'skse', { path: f.path, relPath: f.relPath, modName: b.owner, rewrittenByGame: b.rewrittenByGame }), entries);
    }
    };
    // Replace generic placeholders, preserving the INI census and stress fixtures.
    const keySkse = [...keyFiles.values()].filter(rows => rows[0].source !== 'mcm-helper').length;
    const keyMcm = keyFiles.size - keySkse;
    for (let i = 0; i < 918; i++) {
      if (i === 5) await addKeyFiles();
      if (i >= 5 && i < 5 + keySkse) continue;
      const name = i === 0 ? 'SSEDisplayTweaks.ini' : i === 1 || i === 4 ? 'wheeler-controls.ini' : i === 2 ? 'UTF16.ini' : i === 3 ? 'EngineFixes.ini' : `SKSE-Plugin-${String(i).padStart(3, '0')}.ini`;
      const extra: Partial<IniFileRow> = i === 1 ? { editable: false, overriddenBy: 'Codex - Wheeler TrueAE Settings', readOnlyReason: 'Этот файл перекрыт модом «Codex - Wheeler TrueAE Settings» (его копия стоит выше) — правка здесь в игре не видна.' } : i === 2 ? { editable: false, encoding: 'utf-16', bom: true, readOnlyReason: 'Файл в кодировке UTF-16 — DXMod показывает его только для чтения.' } : i === 4 ? { modName: 'Codex - Wheeler TrueAE Settings', path: `${bridge.path()}\\mods\\Codex - Wheeler TrueAE Settings\\SKSE\\Plugins\\wheeler-controls.ini` } : {};
      await add(row(`skse-${i}`, name, 'skse', { rewrittenByGame: i === 0, ...extra }), i === 0 ? Array.from({ length: 300 }, (_, j) => entry(j < 5 ? 'Render' : 'Advanced', j === 0 ? 'bBorderless' : j === 1 ? 'fResolutionScale' : `iSetting${j}`, j === 1 ? '1.0' : '1', { authorComment: j === 0 ? 'Enable borderless window mode. Requires fullscreen to be disabled.' : j === 1 ? 'Resolution scale. Applied at startup.' : null, inlineComment: j === 0 ? '; keep author comment' : null })) : [entry('General', i === 3 ? 'uMaxStdio' : 'bEnabled', i === 3 ? '8192' : '1', { authorComment: 'Configuration supplied by the mod author.' })]);
    }
    for (const [kind, count, prefix] of [['mcm', 38, 'MCM'], ['distributor', 576, 'Outfits_DISTR'], ['enb', 12, 'enbseries'], ['other', 904, 'Seasons']] as const) for (let i = 0; i < count - (kind === 'mcm' ? keyMcm : 0); i++) await add(row(`${kind}-${i}`, `${prefix}-${i}.ini`, kind), [entry('Settings', 'sValue', 'Default')]);
    stores.set(context, docs); return docs;
  };
  const init = async () => {
    const context = bridge.key();
    const existing = stores.get(context); if (existing) return existing;
    const pending = initializing.get(context); if (pending) return pending;
    const promise = build(); initializing.set(context, promise);
    try { return await promise; } finally { initializing.delete(context); }
  };
  const document = async (id: string) => { if (scenario === 'legacy') throw new Error(iniUnavailable); const doc = (await init()).get(id); if (!doc) throw new Error('Файл INI не найден. Обновите список.'); return doc; };
  const decorated = async (doc: IniDocument) => {
    const result = copy(doc), docs = await init();
    for (const e of result.entries) {
      if (!['game', 'prefs', 'custom', 'plugin-ini'].includes(doc.file.kind)) continue;
      const chain = [...docs.values()].filter(d => ['game', 'custom', 'plugin-ini', 'prefs'].includes(d.file.kind)).sort((a, b) => ['game', 'custom', 'plugin-ini', 'prefs'].indexOf(a.file.kind) - ['game', 'custom', 'plugin-ini', 'prefs'].indexOf(b.file.kind)).flatMap(d => d.entries.filter(k => k.section === e.section && k.key === e.key).map(k => ({ file: d.file.name, source: d.file.scope === 'profile' ? `${d.file.name} профиля` : `мод «${d.file.modName}»`, value: k.value, wins: false, uncertain: d.file.kind === 'plugin-ini' && docs.get('prefs')!.entries.some(p => p.key === e.key && p.section === e.section) })));
      const winner = chain[chain.length - 1]!; winner.wins = true;
      const decidedBy = winner.source.startsWith('мод «') ? `${winner.source} (${winner.file})` : winner.source;
      e.effective = { value: winner.value, decidedBy, chain };
      if (winner.file !== doc.file.name) e.issues.push({ kind: winner.file === 'SkyrimCustom.ini' ? 'custom-wins' : winner.file === 'SkyrimPrefs.ini' ? 'prefs-wins' : 'plugin-overrides', severity: 'info', text: `Действует: ${winner.value} · решает ${decidedBy}. Значение здесь (${e.value}) игра не использует.` });
      const uncertain = chain.find(l => l.uncertain);
      if (uncertain) e.issues.push({ kind: 'prefs-wins', severity: 'info', text: `${uncertain.file} тоже задаёт ${e.key}, но по описанию STEP значения из SkyrimPrefs.ini важнее INI плагинов. DXMod этого на вашей игре не проверял. По описанию STEP, не проверено.` });
    }
    return result;
  };
  const blocked = (doc: IniDocument) => bridge.blocked() ?? (scenario === 'game' ? 'Игра запущена — INI читаются при её запуске, и плагины переписывают свои файлы. Закройте игру.' : scenario === 'mo2' ? 'Mod Organizer 2 запущен (процесс 18420). Закройте MO2 — он тоже пишет INI профиля.' : !doc.file.editable ? doc.file.readOnlyReason : null);
  const validate = (doc: IniDocument, edits: IniEdit[]) => {
    for (const edit of edits) {
      const e = doc.entries.find(e => e.key === edit.key && e.section === edit.section);
      if (e?.protected) throw new Error(e.protected);
      const value = edit.op === 'reset' ? e?.default?.value : edit.value;
      if (value == null) throw new Error('Стандартное значение неизвестно.');
      if (/^[biuf]/.test(edit.key) && (!value.trim() || !Number.isFinite(Number(value)))) throw new Error(`${edit.key}: требуется число.`);
      if (/^[iu]/.test(edit.key) && !Number.isInteger(Number(value))) throw new Error(`${edit.key}: требуется целое число.`);
      if (edit.key.startsWith('u') && Number(value) < 0) throw new Error(`${edit.key}: требуется неотрицательное число.`);
      if (edit.key.startsWith('b') && !['0', '1'].includes(value)) throw new Error(`${edit.key}: допустимы 0 и 1.`);
      if (e?.hint?.range && (Number(value) < e.hint.range.min || Number(value) > e.hint.range.max)) throw new Error(`${edit.key}: значение вне диапазона ${e.hint.range.min}–${e.hint.range.max}.`);
      if (/[\r\n\0]/.test(value)) throw new Error('Значение должно занимать одну строку.');
    }
  };
  const api: Methods = {
    async listIniFiles() {
      if (scenario === 'legacy') return unavailableIni();
      const docs = await init();
      const groups: IniFileGroups['groups'] = [{ kind: 'profile', title: `Профиль «${bridge.profile()}» — свои INI (LocalSettings)`, files: [] }, ...([['plugin-ini', 'INI плагинов (только чтение)'], ['skse', 'Настройки SKSE-плагинов'], ['mcm', 'MCM'], ['distributor', 'Раздачи SPID/KID/SWAP/FLM (только чтение)'], ['enb', 'ENB и ReShade (только чтение)'], ['other', 'Другое']] as const).map(([kind, title]) => ({ kind, title, files: [] }))];
      for (const doc of docs.values()) groups.find(g => g.kind === (doc.file.scope === 'profile' ? 'profile' : doc.file.kind))!.files.push(copy(doc.file));
      return { generation: 1, profile: bridge.profile(), localSettings: true, groups };
    },
    async getIniFile(id) { return decorated(await document(id)); },
    async searchIni(query, opts) { const q = query.toLowerCase(); return [...(await init()).values()].filter(d => !opts.kinds || opts.kinds.includes(d.file.kind)).flatMap(d => d.entries.filter(e => `${e.section} ${e.key} ${e.value}`.toLowerCase().includes(q)).map(e => ({ fileId: d.file.id, section: e.section, key: e.key, value: e.value }))).slice(0, opts.limit); },
    async planIniEdits(id, sha256, edits) {
      const doc = await api.getIniFile(id); validate(doc, edits);
      const changes: IniSavePlan['changes'] = edits.map(edit => { const e = doc.entries.find(e => e.section === edit.section && e.key === edit.key); return { section: edit.section, key: edit.key, from: e?.value ?? null, to: edit.op === 'reset' ? e!.default!.value : edit.value, effectiveAfter: e?.effective?.chain.some(link => link.wins && link.file !== doc.file.name) ? e.effective.value : null }; });
      return { fileId: id, changes, noEffect: changes.filter(c => c.effectiveAfter !== null).map(c => `${c.key} — не повлияет: в игре ${c.effectiveAfter} · решает ${doc.entries.find(e => e.key === c.key && e.section === c.section)?.effective?.decidedBy}.`), undo: doc.file.scope === 'profile' ? 'снимок «Машины времени»' : 'копия в истории DXMod', changedOnDisk: sha256 !== doc.sha256, rebased: sha256 === doc.sha256 ? [] : changes.map(c => ({ section: c.section, key: c.key, theirs: c.from ?? '', yours: c.to })), blocked: blocked(doc), warnings: doc.file.rewrittenByGame ? ['Мод переписывает этот файл при запуске игры. Правьте его, когда игра закрыта.'] : [] };
    },
    async saveIniEdits(id, sha256, edits) {
      const doc = await document(id); const refusal = blocked(doc); if (refusal) throw new Error(refusal); validate(doc, edits);
      if (scenario === 'conflict' && !conflictTriggered) { conflictTriggered = true; const edit = edits[0]; if (edit) { const e = doc.entries.find(e => e.key === edit.key && e.section === edit.section)!; e.value = '88'; await refresh(doc, true); } }
      if (sha256 !== doc.sha256) throw new Error('INI_CHANGED: Файл изменился после того, как вы его открыли (MO2, игра или другой редактор).');
      const before = copy(doc); let section = '';
      const values = new Map(edits.map(edit => { const e = doc.entries.find(e => e.key === edit.key && e.section === edit.section); return [`${edit.section}\0${edit.key}`, edit.op === 'reset' ? e!.default!.value : edit.value]; }));
      doc.text = (doc.text ?? '').split(/(?<=\n)/).map(line => { const header = line.match(/^\[([^\]]+)\]/); if (header) section = header[1]; const m = line.match(/^(\s*([^=;]+?)\s*=\s*)([^;\r\n]*?)(\s*(?:;[^\r\n]*)?\r?\n?)$/); const value = m && values.get(`${section}\0${m[2].trim()}`); return value != null && m ? `${m[1]}${value}${m[4]}` : line; }).join('');
      for (const edit of edits) { const e = doc.entries.find(e => e.key === edit.key && e.section === edit.section); if (e) e.value = values.get(`${edit.section}\0${edit.key}`)!; else { const added = entry(edit.section, edit.key, values.get(`${edit.section}\0${edit.key}`)!); doc.entries.push(added); doc.text += `\r\n[${edit.section}]\r\n${edit.key}=${added.value}\r\n`; } }
      await refresh(doc);
      const editedKey = edits[0], keyId = editedKey && doc.entries.find(e => e.key === editedKey.key && e.section === editedKey.section)?.keyBindingId;
      const kb = keyId ? keymapFixture().bindings.find(b => b.id === keyId) : null;
      const from = editedKey && before.entries.find(e => e.key === editedKey.key && e.section === editedKey.section)?.value;
      const to = editedKey && doc.entries.find(e => e.key === editedKey.key && e.section === editedKey.section)?.value;
      const title = kb ? `Клавиша «${kb.action}» (${kb.owner}): ${chordName(readMockChord(kb, from ?? '')[0])} → ${chordName(readMockChord(kb, to ?? '')[0])}` : doc.file.scope === 'profile' ? `INI: ${doc.file.name} — изменено ${edits.length} ключей` : `INI мода «${doc.file.modName}»: ${doc.file.name} — ${edits.length} ключей`;
      const event = bridge.record(title, edits.map(e => `${e.key}: ${before.entries.find(k => k.key === e.key && k.section === e.section)?.value ?? '—'} → ${doc.entries.find(k => k.key === e.key && k.section === e.section)?.value}`).join('; '), doc.file.scope === 'profile' ? [] : [{ path: doc.file.path, label: doc.file.name, undoable: true }]);
      history.set(event.id, { context: bridge.key(), before, after: doc.sha256 });
      return decorated(doc);
    },
    async undoIniEdit(eventId, file) {
      const h = history.get(eventId); if (!h || h.context !== bridge.key()) throw new Error('Правка не найдена в этом профиле.');
      const doc = await document(h.before.file.id); if (file && ![doc.file.path, doc.file.name].includes(file)) throw new Error('Файл не относится к этой правке.');
      const refusal = blocked(doc); if (refusal) throw new Error(refusal);
      if (scenario === 'undo-changed' && doc.sha256 === h.after) { doc.entries.push(entry('External', 'sExternalEdit', 'MO2')); doc.text += '\r\n; Changed by another editor\r\n[External]\r\nsExternalEdit=MO2\r\n'; await refresh(doc); }
      if (doc.sha256 !== h.after) throw new Error('Файл менялся после этой правки — показываю разницу, решите сами. Откройте INI и сравните текущую версию; автоматический возврат остановлен.');
      (await init()).set(h.before.file.id, copy(h.before));
      bridge.record(`INI: возвращён ${doc.file.name}`, 'Предыдущие значения восстановлены.', []); history.delete(eventId);
      return decorated(h.before);
    },
    async compareIniPreset(preset) { const prefs = await api.getIniFile('prefs'); return { preset, rows: prefs.entries.filter(e => e.section === 'Display').map(e => ({ section: e.section, key: e.key, current: e.value, effective: e.effective?.value ?? null, preset: preset === 'ultra' ? '4' : preset === 'high' ? '3' : preset === 'medium' ? '2' : '1' })) }; },
    async openIniExternally(id) { await document(id); },
  };
  return api;
}
