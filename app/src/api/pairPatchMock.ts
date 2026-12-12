import type { DxApi, PairPatchCandidate, PairPatchSearch } from './contract';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
const url = (id: number) => `https://www.nexusmods.com/skyrimspecialedition/mods/${id}`;
const daysAgo = (d: number) => new Date(Date.now() - d * 86400000).toISOString();

/** «Умные патчи» stage B demo: invented Nexus pages (300100+ and the demo downloads' ids), no real requests. */
const cand = (c: Partial<PairPatchCandidate> & Pick<PairPatchCandidate, 'nexusModId' | 'title' | 'partners'>): PairPatchCandidate => ({
  author: 'Demo Author', version: '1.0', updatedAt: daysAgo(40), adult: false, url: url(c.nexusModId), downloads: 1200,
  missing: [], requirementsUnread: 0, looksLikePatch: true,
  why: c.partners.map(p => `требует ваш мод «${p.name}»`), ...c,
});

type Shape = Omit<PairPatchSearch, 'checkedAt' | 'requests' | 'fromCache'>;

/** The demo answer of a Nexus id (ids of the demo build: Prisma UI 300101, USSEP 300100, SkyUI 300102, Sakura 75695). */
function demo(id: number): Shape {
  const base: Pick<Shape, 'nexusModId' | 'candidates' | 'installed' | 'note'> = { nexusModId: id, candidates: [], installed: [], note: null };
  switch (id) {
    case 300101:
      return {
        ...base, state: 'found', title: 'Prisma UI', requirersTotal: 46, requirersRead: 46,
        candidates: [
          cand({ nexusModId: 300201, title: 'Prisma UI - Lifecast Patch', author: 'Lantern Works', version: '1.2', updatedAt: daysAgo(12), downloads: 8400,
            partners: [{ nexusModId: 189430, name: 'Cinematic - Lifecast Prisma UI', enabled: true }],
            why: ['требует ваш мод «Cinematic - Lifecast Prisma UI»', 'в названии: patch'] }),
          cand({ nexusModId: 300203, title: 'Prisma UI - Bijin Warmaidens Compatibility', author: 'Quiet Fox', adult: true, version: '0.9', updatedAt: daysAgo(90), downloads: 2100,
            partners: [{ nexusModId: 300103, name: 'Bijin Warmaidens SE', enabled: false }],
            why: ['требует ваш мод «Bijin Warmaidens SE» (выключен)', 'в названии: compatibility'] }),
          cand({ nexusModId: 300202, title: 'Prisma Widgets for SkyUI', author: 'Northwind', looksLikePatch: false, version: '2.0', updatedAt: daysAgo(5), downloads: 15300,
            partners: [{ nexusModId: 300102, name: 'SkyUI 6.11', enabled: true }],
            missing: [{ nexusModId: 300190, name: 'Prisma Widgets Core' }],
            why: ['требует ваш мод «SkyUI 6.11»', 'в названии нет слов «patch» / «патч» — может быть дополнением'] }),
        ],
        installed: [{ nexusModId: 189430, name: 'Cinematic - Lifecast Prisma UI', enabled: true }],
      };
    case 75695:
      return {
        ...base, state: 'found', title: 'Sakura Combat', requirersTotal: 12, requirersRead: 12,
        candidates: [cand({ nexusModId: 300210, title: 'Sakura Combat - Prisma UI Patch', author: 'Sakura Collective', version: '3.2', updatedAt: daysAgo(3), downloads: 640,
          partners: [{ nexusModId: 300101, name: 'Prisma UI', enabled: true }], why: ['требует ваш мод «Prisma UI»', 'в названии: patch'] })],
      };
    case 300100:
      return {
        ...base, state: 'framework', title: 'Unofficial Skyrim Special Edition Patch', requirersTotal: 6120, requirersRead: 0,
        note: 'От этого мода зависят 6 120 модов на Nexus — за одно нажатие их не прочитать. Ищите патч с кнопки у второго мода: его зависимые моды тоже проверяются на этот.',
      };
    case 300102:
      return { ...base, state: 'error', title: null, requirersTotal: 0, requirersRead: 0, note: 'Nexus: лимит запросов — попробуйте позже' };
    default:
      return { ...base, state: 'none', title: null, requirersTotal: id % 7, requirersRead: id % 7 };
  }
}

export function createPairPatchMock() {
  const cache = new Map<number, PairPatchSearch>();
  const api: Pick<DxApi, 'findPairPatches'> = {
    async findPairPatches(nexusModId, refresh) {
      if (!Number.isInteger(nexusModId) || nexusModId <= 0) throw new Error('У мода нет страницы на Nexus');
      const hit = cache.get(nexusModId);
      if (hit && !refresh) return copy({ ...hit, requests: 0, fromCache: true });
      const shape = demo(nexusModId);
      await wait(shape.state === 'found' ? 900 : 500);
      const r: PairPatchSearch = { ...shape, checkedAt: new Date().toISOString(), requests: shape.state === 'found' ? 2 : 1, fromCache: false };
      if (r.state !== 'error') cache.set(nexusModId, r);
      return copy(r);
    },
  };
  return api;
}
