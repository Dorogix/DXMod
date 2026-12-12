import type { DxApi, WorldCell, WorldCellClass, WorldCellDetail, WorldLayer, WorldList, WorldMap, WorldSummary } from './contract';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
const LAYERS: WorldLayer[] = ['land', 'navmesh', 'objects', 'cell'];
const zero = (): Record<WorldLayer, number> => ({ land: 0, navmesh: 0, objects: 0, cell: 0 });

/** Deterministic noise so the demo map is the same on every run. */
function rand(x: number, y: number, salt: number) {
  const s = Math.sin(x * 127.1 + y * 311.7 + salt * 74.7) * 43758.5453;
  return s - Math.floor(s);
}

/**
 * «Карта мира конфликтов» demo: invented worlds, plugins and a drawn picture (no game or mod art). Tamriel has a
 * picture (stage B shape), Solstheim and the mod world are grids (stage A shape).
 */
type DemoWorld = { summary: Omit<WorldSummary, 'plugins' | 'cells' | 'lostCells' | 'generatorCells'>; bounds: WorldMap['bounds']; land: (x: number, y: number) => boolean; roads: [number, number, number, number][]; pictureScale: number | null };

const DEMO: DemoWorld[] = [
  {
    summary: { key: 'Skyrim.esm|0000003C', editorId: 'Tamriel', name: 'Скайрим', owner: 'Skyrim.esm', picture: 'relief' },
    bounds: { minX: -57, maxX: 61, minY: -43, maxY: 50 },
    land: (x, y) => ((x - 2) / 52) ** 2 + ((y - 2) / 40) ** 2 < 1 + (rand(x, y, 1) - 0.5) * 0.25,
    roads: [[-40, -10, 40, 20], [-30, 30, 35, -25], [0, -35, 5, 40], [-45, 15, 20, 35]],
    pictureScale: 8,
  },
  {
    summary: { key: 'Dragonborn.esm|00000800', editorId: 'DLC2SolstheimWorld', name: 'Солстхейм', owner: 'Dragonborn.esm', picture: 'grid' },
    bounds: { minX: -10, maxX: 30, minY: -30, maxY: 12 },
    land: (x, y) => ((x - 10) / 18) ** 2 + ((y + 9) / 19) ** 2 < 1,
    roads: [[-2, -25, 24, 6]],
    pictureScale: null,
  },
  {
    summary: { key: 'Lantern Isles.esp|00000D62', editorId: 'LanternIslesWorld', name: 'Острова Фонарей', owner: 'Lantern Isles.esp', picture: 'grid' },
    bounds: { minX: -8, maxX: 8, minY: -6, maxY: 6 },
    land: (x, y) => (x / 7) ** 2 + (y / 5) ** 2 < 1,
    roads: [],
    pictureScale: null,
  },
];

const MODS = ['Old Roads Overhaul.esp', 'Lantern Paths.esp', 'Stonewalls of the North.esp', 'Quiet Waters.esp', 'Hearthfire Hamlets.esp', 'Grass Fixes.esp', 'Roads Patch Hub.esp'];
const GENERATOR = 'Occlusion.esp';

function nearRoad(w: DemoWorld, x: number, y: number) {
  return w.roads.some(([x1, y1, x2, y2]) => {
    const dx = x2 - x1, dy = y2 - y1, len = dx * dx + dy * dy;
    const t = Math.max(0, Math.min(1, ((x - x1) * dx + (y - y1) * dy) / len));
    return Math.hypot(x - (x1 + t * dx), y - (y1 + t * dy)) < 1.6;
  });
}

function cellsOf(w: DemoWorld): WorldCell[] {
  const out: WorldCell[] = [];
  for (let x = w.bounds.minX; x <= w.bounds.maxX; x++) {
    for (let y = w.bounds.minY; y <= w.bounds.maxY; y++) {
      if (!w.land(x, y)) continue;
      const r = rand(x, y, 2), road = nearRoad(w, x, y);
      if (!road && r > 0.38) continue;
      const cls = { land: null, navmesh: null, objects: null, cell: null } as Record<WorldLayer, WorldCellClass | null>;
      const lost = zero(), kept = zero();
      const pick = (layer: WorldLayer, salt: number) => {
        const q = rand(x, y, salt);
        const c: WorldCellClass = road && q < 0.45 ? 'lost' : q < 0.05 ? 'generator' : q < 0.3 ? 'kept' : q < 0.6 ? 'overlap' : 'single';
        cls[layer] = c;
        if (c === 'lost' || c === 'generator') lost[layer] = 1 + Math.floor(rand(x, y, salt + 9) * (layer === 'objects' ? 60 : 3));
        if (c === 'kept') kept[layer] = 1 + Math.floor(rand(x, y, salt + 7) * 20);
      };
      pick('objects', 3);
      if (road || r < 0.15) pick('land', 4);
      if (road) pick('navmesh', 5);
      if (r < 0.5) pick('cell', 6);
      const seams: ('e' | 'n')[] = [];
      if (cls.land === 'lost' && rand(x, y, 8) < 0.3) seams.push(rand(x, y, 10) < 0.5 ? 'e' : 'n');
      out.push({ x, y, cls, lost, kept, plugins: 1 + Math.floor(rand(x, y, 11) * (road ? 9 : 3)), seams, deletedNavmesh: cls.navmesh === 'lost' && rand(x, y, 12) < 0.04 ? 1 : 0, twoLand: cls.land === 'lost' && rand(x, y, 13) < 0.02 });
    }
  }
  return out;
}

const worst = (c: WorldCell) => {
  const order: WorldCellClass[] = ['lost', 'generator', 'kept', 'overlap', 'single'];
  return order.find(k => LAYERS.some(l => c.cls[l] === k)) ?? null;
};

/** A drawn relief for the demo Tamriel (SVG, no game art). */
function picture(w: DemoWorld): WorldMap['image'] {
  if (!w.pictureScale) return null;
  const s = w.pictureScale, b = w.bounds;
  const width = (b.maxX - b.minX + 1) * s, height = (b.maxY - b.minY + 1) * s;
  const cx = (2 - b.minX) * s, cy = (b.maxY + 1 - 2) * s;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"><defs><radialGradient id="g" cx="50%" cy="45%" r="60%"><stop offset="0" stop-color="#c9c3a8"/><stop offset=".6" stop-color="#9aa38a"/><stop offset="1" stop-color="#6f7f78"/></radialGradient></defs><rect width="100%" height="100%" fill="#5f7d8c"/><ellipse cx="${cx}" cy="${cy}" rx="${52 * s}" ry="${40 * s}" fill="url(#g)"/><path d="M${cx - 30 * s} ${cy + 10 * s} q ${25 * s} ${-30 * s} ${60 * s} ${-5 * s}" stroke="#7d6f5a" stroke-width="${2 * s}" fill="none" opacity=".5"/><path d="M${cx + 5 * s} ${cy - 35 * s} l ${10 * s} ${20 * s} l ${12 * s} ${-14 * s}" stroke="#e8e4da" stroke-width="${1.5 * s}" fill="none" opacity=".7"/></svg>`;
  return { url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`, width, height, transform: { ax: s, bx: -b.minX * s, ay: -s, by: (b.maxY + 1) * s }, source: typeof window !== 'undefined' && new URLSearchParams(window.location.search).has('shots') ? 'Бумажная карта мира' : 'Демо: рисунок для примера (в сборке — ваша бумажная карта или рельеф)' };
}

export function createWorldMapMock() {
  let generation = 0;
  let built: { list: WorldList; maps: Map<string, WorldMap> } | null = null;
  const build = (): { list: WorldList; maps: Map<string, WorldMap> } => {
    generation += 1;
    const maps = new Map<string, WorldMap>();
    const worlds: WorldSummary[] = DEMO.map(w => {
      const cells = cellsOf(w);
      const summary: WorldSummary = {
        ...w.summary,
        plugins: w.summary.key.startsWith('Lantern') ? 2 : 40 + Math.floor(rand(w.bounds.minX, 0, 3) * 60),
        cells: cells.length,
        lostCells: cells.filter(c => worst(c) === 'lost').length,
        generatorCells: cells.filter(c => worst(c) === 'generator').length,
      };
      const lostOf = (layer: WorldLayer) => cells.reduce((a, c) => a + c.lost[layer], 0);
      maps.set(summary.key, {
        world: summary, cells, bounds: w.bounds, image: picture(w), generation,
        pairs: summary.lostCells === 0 ? [] : [
          { loser: 'Old Roads Overhaul.esp', winner: 'Lantern Paths.esp', lost: { land: Math.round(lostOf('land') * 0.5), navmesh: 4, objects: Math.round(lostOf('objects') * 0.4), cell: 2 }, cells: Math.round(summary.lostCells * 0.45), generator: false, loserMod: 'Old Roads Overhaul', loserNexusModId: 300300, winnerMod: 'Lantern Paths', winnerNexusModId: 300301, regenTool: null },
          { loser: 'Quiet Waters.esp', winner: 'Stonewalls of the North.esp', lost: { land: 12, navmesh: 0, objects: Math.round(lostOf('objects') * 0.2), cell: 0 }, cells: Math.round(summary.lostCells * 0.2), generator: false, loserMod: 'Quiet Waters', loserNexusModId: 300303, winnerMod: 'Stonewalls of the North', winnerNexusModId: 300302, regenTool: null },
          { loser: 'Hearthfire Hamlets.esp', winner: GENERATOR, lost: { land: 0, navmesh: 0, objects: 0, cell: summary.generatorCells }, cells: summary.generatorCells, generator: true, loserMod: 'Hearthfire Hamlets', loserNexusModId: 300304, winnerMod: 'Occlusion Output', winnerNexusModId: null, regenTool: 'dyndolod' },
        ],
      });
      return summary;
    }).sort((a, b) => (a.editorId === 'Tamriel' ? -1 : b.editorId === 'Tamriel' ? 1 : b.lostCells - a.lostCells || b.cells - a.cells));
    return { list: { worlds, scannedAt: new Date().toISOString(), ms: 2380, plugins: 3710, pluginsWithWorld: 1384, unreadable: [], notes: [] }, maps };
  };

  const api: Pick<DxApi, 'listWorlds' | 'getWorldMap' | 'getWorldCell'> = {
    async listWorlds(refresh) {
      if (!built || refresh) { await wait(refresh ? 900 : 1200); built = build(); }
      return copy(built.list);
    },
    async getWorldMap(key) {
      if (!built) built = build();
      const m = built.maps.get(key);
      if (!m) throw new Error('Такого мира в сборке нет');
      await wait(120);
      return copy(m);
    },
    async getWorldCell(key, x, y) {
      if (!built) built = build();
      const m = built.maps.get(key);
      const c = m?.cells.find(c => c.x === x && c.y === y);
      if (!m || !c) throw new Error('В этой ячейке нет данных модов');
      await wait(80);
      const mods = MODS.filter((_, i) => rand(x, y, 20 + i) < 0.55).slice(0, Math.max(2, c.plugins));
      const lostAny = LAYERS.some(l => c.cls[l] === 'lost');
      const loser = mods[0] ?? MODS[0], winner = mods[1] ?? MODS[1];
      const counts = (n: number) => ({ land: { added: 0, changed: c.cls.land ? 1 : 0, wins: n % 2 }, navmesh: { added: 0, changed: c.cls.navmesh ? 1 : 0, wins: 0 }, objects: { added: n * 3, changed: 10 + n * 7, wins: n * 4 }, cell: { added: 0, changed: 1, wins: n === mods.length - 1 ? 1 : 0 } });
      const detail: WorldCellDetail = {
        world: key, x, y, title: `${m.world.name ?? m.world.editorId} (${x}, ${y})`,
        plugins: [
          { plugin: 'Skyrim.esm', mod: null, nexusModId: null, index: '00', isBase: true, generator: false, counts: counts(0), lostEdits: 0, movedRefs: 0, deletedRefs: 0 },
          { plugin: 'Update.esm', mod: null, nexusModId: null, index: '01', isBase: true, generator: false, counts: counts(0), lostEdits: 0, movedRefs: 0, deletedRefs: 0 },
          ...mods.map((p, i) => ({ plugin: p, mod: p.replace(/\.esp$/, ''), nexusModId: 300300 + i, index: i % 3 === 2 ? `FE:${(i * 37).toString(16).toUpperCase().padStart(3, '0')}` : (0x1a + i).toString(16).toUpperCase(), isBase: false, generator: false, counts: counts(i + 1), lostEdits: p === loser && lostAny ? c.lost.objects + c.lost.land + c.lost.navmesh + c.lost.cell : 0, movedRefs: i === 1 ? 2 : 0, deletedRefs: 0 })),
          ...(LAYERS.some(l => c.cls[l] === 'generator') ? [{ plugin: GENERATOR, mod: 'Occlusion Output', nexusModId: null, index: 'FD', isBase: false, generator: true, counts: counts(1), lostEdits: 0, movedRefs: 0, deletedRefs: 0 }] : []),
        ],
        pairs: [
          ...(lostAny ? [{ loser, winner, lost: c.lost.objects + c.lost.land + c.lost.navmesh + c.lost.cell, what: ['позиция', 'высоты', 'отключение'].slice(0, 1 + (x & 1) + (y & 1)), generator: false,
            loserMod: loser.replace(/\.esp$/, ''), loserNexusModId: 300101, winnerMod: winner.replace(/\.esp$/, ''), winnerNexusModId: 189430, regenTool: null }] : []),
          ...(LAYERS.some(l => c.cls[l] === 'generator') ? [{ loser: mods[mods.length - 1] ?? MODS[2], winner: GENERATOR, lost: 1 + (x & 3), what: ['отключение'], generator: true,
            loserMod: (mods[mods.length - 1] ?? MODS[2]).replace(/\.esp$/, ''), loserNexusModId: null, winnerMod: 'Occlusion Output', winnerNexusModId: null, regenTool: 'dyndolod' as const }] : []),
        ],
        records: lostAny ? Array.from({ length: Math.min(12, c.lost.objects + c.lost.land) }, (_, i) => ({
          formId: (0x0001a000 + x * 97 + y * 13 + i).toString(16).toUpperCase().padStart(8, '0'), owner: 'Skyrim.esm', kind: i === 0 && c.lost.land ? 'LAND' : 'REFR',
          editorId: null, baseName: i === 0 && c.lost.land ? null : ['Фонарь у дороги', 'Камень', 'Ограда', 'Куст'][i % 4], winner,
          losers: [{ plugin: loser, lost: i === 0 && c.lost.land ? ['высоты', 'раскраска текстур'] : ['позиция'], generator: false }],
        })) : [],
        recordsTotal: c.lost.objects + c.lost.land,
        lostRecords: c.lost.objects + c.lost.land + c.lost.navmesh + c.lost.cell,
        generation: m.generation,
        seams: c.seams.map(side => ({ side, units: 48 + Math.round(rand(x, y, 30) * 90), winner, neighbourWinner: MODS[4] })),
      };
      return copy(detail);
    },
  };
  return api;
}
