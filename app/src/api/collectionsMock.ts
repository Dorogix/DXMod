// «Коллекции Nexus» E1 in the mock (collections-import-design.md): a collection link → its card → «Открыть план» turns it
// into a recipe (.dxrecipe); the recipes mock then plans it. Demo slugs:
//   tckf0m — «Северная классика» (248 + 12 optional, revision 12 latest; /revisions/10 → «есть новее»)
//   adlt18 — an 18+ collection on another game version
//   gone00 — a retracted revision (the card says so; «Открыть план» refuses)
// Any other slug → «не найдена»; a text that is no collection link → refused. A slug "offline" → «нет сети».
import type { CollectionImport, CollectionImportOptions, CollectionInfo, DxApi, TaskInfo } from './contract';

type CollectionsApi = Pick<DxApi, 'getCollectionInfo' | 'importCollection' | 'cancelCollectionImport'>;

const GB = 1024 ** 3;

function parse(link: string): { domain: string; slug: string; revision: number | null } {
  const text = link.trim();
  const web = text.match(/nexusmods\.com\/(?:games\/)?([a-z0-9]+)\/collections\/([a-z0-9]+)(?:\/revisions\/(\d+))?/i);
  if (web) return { domain: web[1].toLowerCase(), slug: web[2].toLowerCase(), revision: web[3] ? Number(web[3]) : null };
  const nxm = text.match(/^nxm:\/\/([a-z0-9]+)\/collections\/([a-z0-9]+)\/revisions\/(\d+|latest)/i);
  if (nxm) return { domain: nxm[1].toLowerCase(), slug: nxm[2].toLowerCase(), revision: nxm[3] === 'latest' ? null : Number(nxm[3]) };
  if (/^[a-z0-9]{6}$/i.test(text)) return { domain: 'skyrimspecialedition', slug: text.toLowerCase(), revision: null };
  throw new Error('Это не ссылка на коллекцию Nexus. Вставьте адрес страницы коллекции (…/collections/…) или её короткое имя.');
}

function demoInfo(link: string): CollectionInfo {
  const ref = parse(link);
  if (ref.domain !== 'skyrimspecialedition') throw new Error(`Это коллекция другой игры (${ref.domain}). DXMod открывает коллекции Skyrim Special Edition.`);
  if (ref.slug === 'offline') throw new Error('Nexus не отвечает: проверьте интернет и попробуйте ещё раз.');
  const base = { domain: ref.domain, slug: ref.slug, url: `https://www.nexusmods.com/games/skyrimspecialedition/collections/${ref.slug}`, premium: true };
  if (ref.slug === 'tckf0m') {
    const revision = ref.revision ?? 12;
    if (revision < 1 || revision > 12) throw new Error(`У коллекции «Северная классика» нет ревизии ${revision}.`);
    return { ...base, revision, latestRevision: 12, status: 'published', name: 'Северная классика', author: 'Iskra', summary: 'Ванильный Скайрим, только красивее и стабильнее: исправления, погода, освещение, города и интерфейс без перегрузки.',
      adult: false, gameVersions: ['1.6.1170'], game: { runtime: '1.6.1170', same: true, note: null }, mods: 248, optionalMods: 12, totalBytes: Math.round(41.7 * GB),
      installNotes: 'Ставьте на чистую игру. После установки один раз запустите игру и выйдите в меню — так создадутся настройки.' };
  }
  if (ref.slug === 'adlt18') {
    return { ...base, revision: ref.revision ?? 4, latestRevision: 4, status: 'published', name: 'Ночные истории', author: 'Velvet', summary: 'Сборка для взрослых: анимации, диалоги и тела.',
      adult: true, gameVersions: ['1.6.640'], game: { runtime: '1.6.1170', same: false, note: 'Коллекция сделана на игре 1.6.640, у вас 1.6.1170: DLL-моды (SKSE) могут не заработать.' }, mods: 131, optionalMods: 0, totalBytes: Math.round(23.2 * GB), installNotes: null };
  }
  if (ref.slug === 'gone00') {
    return { ...base, revision: ref.revision ?? 3, latestRevision: null, status: 'retracted', name: 'Старая сборка', author: 'Ghost', summary: null,
      adult: false, gameVersions: [], game: { runtime: '1.6.1170', same: null, note: 'Автор не указал версию игры.' }, mods: 57, optionalMods: 0, totalBytes: null, installNotes: null };
  }
  throw new Error(`Коллекция «${ref.slug}» не найдена на Nexus. Проверьте ссылку.`);
}

export function createCollectionsMock(task: (t: TaskInfo) => void, instancePath: () => string): CollectionsApi {
  let cancelled = false;
  let running = false;
  return {
    async getCollectionInfo(link) {
      await new Promise(r => setTimeout(r, 350));
      return structuredClone(demoInfo(link));
    },
    async importCollection(opts: CollectionImportOptions): Promise<CollectionImport> {
      const info = demoInfo(opts.link);
      if (opts.revision !== info.revision) info.revision = opts.revision;
      if (info.status === 'retracted') throw new Error('Эту ревизию автор отозвал: Nexus её больше не отдаёт. Откройте последнюю ревизию коллекции.');
      if (running) throw new Error('Импорт коллекции уже идёт.');
      running = true; cancelled = false;
      const total = Math.round(1.8 * 1024 ** 2);
      try {
        for (let i = 1; i <= 6; i++) {
          await new Promise(r => setTimeout(r, 220));
          if (cancelled) {
            task({ id: 'collection-import', title: 'Коллекция · отменено', progress: null, detail: null, outcome: 'cancelled' });
            throw new Error('Импорт коллекции отменён.');
          }
          const done = Math.round(total * i / 6);
          task({ id: 'collection-import', title: i < 5 ? 'Скачивание коллекции' : 'Перевод в рецепт', progress: i / 6, detail: i < 5 ? `${(done / 1024 ** 2).toFixed(1)} из ${(total / 1024 ** 2).toFixed(1)} МБ` : 'Чтение collection.json', outcome: null });
        }
        task({ id: 'collection-import', title: 'Коллекция · готово', progress: 1, detail: null, outcome: 'done' });
        const dir = `${instancePath()}\\dxmod\\collections\\${info.slug}-r${info.revision}`;
        const optionalTaken = opts.optional === 'all' ? info.optionalMods : 0;
        const adult = info.adult;
        return structuredClone({
          info,
          recipe: `${dir}\\${info.name}.dxrecipe`,
          archive: `${dir}\\collection.7z`,
          converted: {
            mods: info.mods + optionalTaken, nexus: info.mods + optionalTaken - (adult ? 2 : 6), bundled: adult ? 1 : 2, manual: adult ? 1 : 4,
            fomodChoices: adult ? 38 : 64, optionalLeftOut: info.optionalMods - optionalTaken, plugins: adult ? 212 : 431,
            rules: adult ? 96 : 377, rulesSkipped: adult ? 0 : 3, cycles: adult ? [] : [['Lux', 'Lux Orbis'], ['JK\'s Skyrim', 'Lux Via', 'Lux']],
            iniTweaks: adult ? [] : [`${info.name} [Skyrim].ini`, '(optional).Тени дальше [SkyrimPrefs].ini'],
            later: [],   // since E4 the core lists nothing here (patches, «как у автора» and policies are done)
          },
          warnings: adult ? ['В коллекции есть моды 18+.'] : [],
        });
      } finally { running = false; }
    },
    async cancelCollectionImport() { cancelled = true; },
  };
}
