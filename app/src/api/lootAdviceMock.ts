import type { DxApi, LootAdvice, LootAdviceItem } from './contract';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));

/** «Умные патчи» demo: invented mods and pages (no names from a real build), shaped like the stage A evaluation. */
const item = (i: Partial<LootAdviceItem> & Pick<LootAdviceItem, 'id' | 'group' | 'title' | 'text'>): LootAdviceItem => ({
  severity: 'say', plugin: null, mod: null, english: i.text, links: [], nexusModId: null, status: null, evidence: [], action: null, hidden: false, ...i,
});

const items = (): LootAdviceItem[] => [
  item({ id: 'Market Stalls.esp|patch3rdParty|a1', group: 'patch', plugin: 'Market Stalls.esp', mod: 'Market Stalls Expanded',
    title: 'Нет патча: Market Stalls Expanded + Northern Reach',
    text: 'Похоже, вы используете **Northern Reach**, но не включили для этого мода патч совместимости. Сторонний патч доступен здесь: [Market Stalls - Patches](https://www.nexusmods.com/skyrimspecialedition/mods/300001)',
    english: 'You seem to be using **Northern Reach**, but you have not enabled a compatibility patch for this mod. A third party patch is available here: [Market Stalls - Patches](https://www.nexusmods.com/skyrimspecialedition/mods/300001)',
    links: ['https://www.nexusmods.com/skyrimspecialedition/mods/300001'], nexusModId: 300001, status: 'absent',
    evidence: ['активны «Market Stalls.esp» и «Northern Reach.esm»', 'ни один активный плагин не использует оба как мастера', 'мода со страницей 300001 в сборке нет'],
    action: { kind: 'open-nexus', modId: 300001 } }),
  item({ id: 'Rune Magic.esp|patch3rdParty|a2', group: 'patch', plugin: 'Rune Magic.esp', mod: 'Rune Magic - RU',
    title: 'Нет патча: Rune Magic + Blood Visuals',
    text: 'Похоже, вы используете **Blood Visuals**, но не включили для этого мода патч совместимости. Сторонний патч доступен здесь: [Rune Magic - Blood Visuals Patch](https://www.nexusmods.com/skyrimspecialedition/mods/300002)',
    links: ['https://www.nexusmods.com/skyrimspecialedition/mods/300002'], nexusModId: 300002, status: 'absent',
    evidence: ['активны «Rune Magic.esp» и «Blood Visuals.esp»'], action: { kind: 'open-nexus', modId: 300002 } }),
  item({ id: 'Quiet Roads.esp|patch3rdParty|a3', group: 'patch', plugin: 'Quiet Roads.esp', mod: 'Quiet Roads',
    title: 'Патч выключен: Quiet Roads + Lantern Paths',
    text: 'Похоже, вы используете **Lantern Paths**, но не включили для этого мода патч совместимости.',
    nexusModId: 300003, status: 'disabled',
    evidence: ['«Quiet Roads - Lantern Patch.esp» есть в выключенном моде «Quiet Roads Patches»'],
    action: { kind: 'enable-plugin', plugin: 'Quiet Roads - Lantern Patch.esp' } }),
  item({ id: 'CampCookingPlus.esp|patchIncluded|a4', group: 'patch', plugin: 'CampCookingPlus.esp', mod: 'Camp Cooking Plus',
    title: 'Патч есть в установщике: Camp Cooking Plus + Hearth Tales',
    text: 'Патч для **Hearth Tales** входит в установщик этого мода — переустановите его и отметьте патч.',
    nexusModId: 100007, status: 'in-installer', evidence: ['архив «Camp Cooking Plus-100007-5-2.7z» есть в загрузках'],
    action: { kind: 'reinstall', mod: 'Camp Cooking Plus', archive: 'C:\\Demo\\Camp Cooking Plus-100007-5-2.7z' } }),
  item({ id: 'Ember Lights.esp|patch3rdParty|c1', group: 'patch', plugin: 'Ember Lights.esp', mod: 'Ember Lights',
    title: 'Похоже, уже есть: Ember Lights + Campfire Life',
    text: 'Похоже, вы используете **Campfire Life**, но не включили для этого мода патч совместимости.',
    nexusModId: 300004, status: 'covered',
    evidence: ['активен «Ember Lights - Patch - Campfire Life.esp» (мастера: Campfire Life.esm, Ember Lights.esp)', 'LOOT ищет старое имя «EmberLights-CampfireLife Patch.esp»'] }),
  item({ id: 'general|compatPatchForX|h1', group: 'patch-hub', title: 'Сборник патчей: Interior Patch Collection',
    text: 'Рекомендуется проверить сборник патчей совместимости для **Northern Interiors**: [Interior Patch Collection](https://www.nexusmods.com/skyrimspecialedition/mods/300010)',
    links: ['https://www.nexusmods.com/skyrimspecialedition/mods/300010'], nexusModId: 300010, status: 'absent', action: { kind: 'open-nexus', modId: 300010 } }),
  item({ id: 'Hearth Tales.esp|compatPatch|h2', group: 'patch-hub', plugin: 'HearthTales.esp', mod: 'Hearth Tales', title: 'Сборник патчей: Classic Patch Hub',
    text: 'Рекомендуется проверить сборник патчей совместимости для этого мода: [Classic Patch Hub](https://www.nexusmods.com/skyrimspecialedition/mods/300011)',
    nexusModId: 300011, status: 'hub-installed', evidence: ['стоит мод «Classic Patch Hub» (страница 300011)'] }),
  item({ id: 'Shrine of Dawn.esp|alreadyInX|r1', group: 'redundant', severity: 'error', plugin: 'Shrine of Dawn.esp', mod: 'Shrine of Dawn 2K',
    title: 'Лишний плагин: Shrine of Dawn.esp',
    text: 'Этот плагин уже входит в **Daedric Shrines AIO.esp**. Используйте только один из них.',
    evidence: ['активны «Shrine of Dawn.esp» и «Daedric Shrines AIO.esp»'], action: { kind: 'disable-plugin', plugin: 'Shrine of Dawn.esp' } }),
  item({ id: 'Grimoire Fire Patch.esp|alreadyInX|r2', group: 'redundant', severity: 'error', plugin: 'Grimoire Fire Patch.esp', mod: 'Grimoire Patches',
    title: 'Лишний плагин: Grimoire Fire Patch.esp',
    text: 'Этот плагин уже входит в **Grimoire All Patch.esp**.',
    evidence: ['активны «Grimoire Fire Patch.esp» и «Grimoire All Patch.esp»'], action: { kind: 'disable-plugin', plugin: 'Grimoire Fire Patch.esp' } }),
  item({ id: 'Frost.esp|req|e1', group: 'missing', severity: 'error', plugin: 'Frost.esp', mod: 'Frost Bells',
    title: 'Не хватает: Frost Core.esm', text: 'Плагину нужен «Frost Core.esm» — он есть в сборке, но выключен.',
    evidence: ['«Frost Core.esm» лежит в выключенном моде «Frost Core»'], action: { kind: 'enable-plugin', plugin: 'Frost Core.esm' } }),
  item({ id: 'Light Particles.esp|requiresResources|m1', group: 'missing', severity: 'warn', plugin: 'Light Particles.esp', mod: 'Light Particles',
    title: 'Не хватает ресурсов: Light Particles.esp', text: 'Требуются ресурсы мода [Particle Pack](https://www.nexusmods.com/skyrimspecialedition/mods/300020).',
    nexusModId: 300020, action: { kind: 'open-nexus', modId: 300020 } }),
  item({ id: 'Follower Frame.esp|compatIssuesWithX|k1', group: 'conflict', plugin: 'Follower Frame.esp', mod: 'Follower Frame',
    title: 'Совместимость: Follower Frame и Horse Comfort', text: 'Есть проблемы совместимости с **Horse Comfort**: подробности в описании мода.' }),
  item({ id: 'Northern Lanterns.esp|readCompatNotes|n1', group: 'note', plugin: 'NorthernLanterns.esp', mod: 'Northern Lanterns Expanded',
    title: 'Заметка LOOT: NorthernLanterns.esp', text: 'Прочитайте заметки о совместимости на странице мода.' }),
  item({ id: 'Wild Herbs.esp|optionalPlugin|n2', group: 'note', plugin: 'WildHerbsReach.esp', mod: 'Wild Herbs of the Reach',
    title: 'Заметка LOOT: WildHerbsReach.esp', text: 'Этот плагин необязательный.' }),
  item({ id: 'Occlusion.esp|rerunLodGen|n3', group: 'note', plugin: 'Occlusion.esp', mod: 'xLODGen Output',
    title: 'Заметка LOOT: Occlusion.esp', text: 'После изменения ландшафта пересоздайте xLODGen.' }),
];

const counted = (a: LootAdvice): LootAdvice => {
  const shown = a.items.filter(i => !i.hidden);
  a.counts = {
    patches: shown.filter(i => i.group === 'patch' && (i.status === 'absent' || i.status === 'disabled' || i.status === 'in-installer')).length,
    errors: shown.filter(i => i.severity === 'error').length,
    notes: shown.filter(i => i.group === 'note').length,
    hidden: a.items.filter(i => i.hidden).length,
  };
  return a;
};

export function createLootAdviceMock() {
  let state: LootAdvice | null = null;
  const fresh = (): LootAdvice => counted({
    masterlist: { present: true, source: 'https://raw.githubusercontent.com/loot/skyrimse/v0.29/masterlist.yaml', updated: new Date(Date.now() - 8 * 86400000).toISOString(), revision: 'demo' },
    items: items(), counts: { patches: 0, errors: 0, notes: 0, hidden: 0 }, checkedAt: new Date().toISOString(), running: false, ms: 980, notes: [],
  });
  const api: Pick<DxApi, 'getLootAdvice' | 'hideLootAdvice' | 'applyLootAdvice'> = {
    async getLootAdvice(refresh) {
      if (!state || refresh) {
        await wait(refresh ? 700 : 250);
        const hidden = new Set((state?.items ?? []).filter(i => i.hidden).map(i => i.id));
        const gone = new Set(state ? items().map(i => i.id).filter(id => !state!.items.some(i => i.id === id)) : []);
        state = fresh();
        state.items = state.items.filter(i => !gone.has(i.id)).map(i => ({ ...i, hidden: hidden.has(i.id) }));
        counted(state);
      }
      return copy(state);
    },
    async hideLootAdvice(id, hidden) {
      const s = await api.getLootAdvice(false);
      state = counted({ ...s, items: s.items.map(i => (i.id === id ? { ...i, hidden } : i)) });
      return copy(state);
    },
    async applyLootAdvice(id) {
      const s = await api.getLootAdvice(false);
      const it = s.items.find(i => i.id === id);
      if (!it || !it.action || (it.action.kind !== 'enable-plugin' && it.action.kind !== 'disable-plugin')) throw new Error('Этот совет нельзя применить в DXMod');
      await wait(500);
      state = counted({ ...s, items: s.items.filter(i => i.id !== id), checkedAt: new Date().toISOString() });
      return copy(state);
    },
  };
  return api;
}
