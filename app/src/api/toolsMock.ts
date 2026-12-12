import type { DotnetSdkPlan, DxApi, TaskInfo, ToolId, ToolInfo, ToolRunResult } from './contract';
import { simulateToolDownload, mockNexusPremium } from './nexusMock';

const clone = <T,>(value: T): T => structuredClone(value);
const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));
type ToolApi = Pick<DxApi, 'listTools' | 'onTools' | 'runTool' | 'installTool' | 'setToolPath' | 'setToolOutputMod' | 'installDotnetSdk' | 'getDotnetSdkPlan' | 'prepareSynthesis'>;

/** Browser fixtures only. Paths, dependencies and output names mirror the owner's AE build. */
export function createToolsMock(build: () => string, ensureMod: (name: string) => void,
  task: (task: TaskInfo) => void, gameBusy: () => boolean): ToolApi {
  const root = build();
  const data = `${root}\\Stock Game\\Data`;
  // Open /?synthesisReady to review Synthesis with all patchers already built.
  const synthesisReady = new URLSearchParams(location.search).has('synthesisReady');
  const patchersProblem = 'патчеры Synthesis не собраны (0 из 8 готовы): внутри VFS Synthesis их не собирает (настройка BlockBuildingWithinMo2). Нажмите «Подготовить патчеры»: DXMod откроет Synthesis вне VFS, он сам соберёт патчеры; когда сборка у всех закончится без ошибок, закройте окно';
  const sdkProblem = 'нужен .NET SDK 5 или новее';
  const make = (id: ToolId, name: string, purpose: string, version: string | null, path: string,
    outputMod: string | null, extra: Partial<ToolInfo> = {}): ToolInfo => ({
    id, name, purpose, state: 'ready', version, latest: version, path, source: 'tools',
    executableTitle: name, arguments: `-sse -D:"${data}\\"`, outputMod,
    suggestedOutputMod: outputMod ?? `${name}_Output`, problems: [], needsPrepare: false, requires: [], download: null, lastRun: null, ...extra,
  });
  const xedit = make('xedit', 'SSEEdit', 'Редактирование плагинов и создание патчей', '4.1.5f',
    `${root}\\tools\\SSEEdit 4.1.5f\\SSEEdit.exe`, 'xEdit Output');
  const body = make('bodyslide', 'BodySlide', 'Сборка тел, брони и морфов под ваш пресет', '5.6.3',
    `${root}\\mods\\BodySlide and Outfit Studio\\CalienteTools\\BodySlide\\BodySlide x64.exe`, 'Bodyslide Output OSTIM',
    { state: 'update', latest: '5.7.1', source: 'mod', executableTitle: 'BodySlide x64', arguments: `-sse -targetdir:"${data}"`,
      download: { site: 'nexus', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/201?tab=files',
        fileName: 'BodySlide-and-Outfit-Studio-5.7.1.7z', version: '5.7.1', sizeBytes: 12 * 1024 ** 2, installAs: 'mod', premiumOnly: true } });
  const dyn = make('dyndolod', 'DynDOLOD', 'Дальний мир: объекты, деревья и освещение', null,
    'D:\\For Modding\\DynDOLOD\\DynDOLODx64.exe', null, { state: 'missing', source: 'mo2', latest: '3.00',
      executableTitle: 'DynDOLODx64', suggestedOutputMod: 'DynDOLOD_Output',
      problems: ['Папка MO2 D:\\For Modding\\DynDOLOD не существует'],
      requires: ['DynDOLOD Resources SE ✓', 'DynDOLOD DLL NG ✓'],
      download: { site: 'nexus', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/68518?tab=files',
        fileName: 'DynDOLOD-3.00.7z', version: '3.00', sizeBytes: 125 * 1024 ** 2, installAs: 'tool', premiumOnly: true } });
  let tools: ToolInfo[] = [xedit,
    { ...clone(xedit), id: 'xedit-autoclean', name: 'Quick Auto Clean', executableTitle: 'SSEEdit Quick Auto Clean', arguments: `${xedit.arguments} -quickautoclean` },
    body, { ...clone(body), id: 'outfitstudio', name: 'Outfit Studio', executableTitle: 'Outfit Studio', path: body.path!.replace('BodySlide x64.exe', 'OutfitStudio x64.exe') },
    make('pandora', 'Pandora Behaviour Engine+', 'Генерация поведений и анимаций персонажей', '4.4.0-beta',
      `${root}\\mods\\Pandora Behaviour Engine Plus\\Pandora Behaviour Engine+.exe`, 'Pandora_Output',
      { state: 'update', latest: '5.0.0-beta', source: 'mod', executableTitle: 'Pandora', arguments: `-tesv:"${root}\\Stock Game"`,
        download: { site: 'nexus', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/133232?tab=files',
          fileName: 'Pandora-Behaviour-Engine-Plus-5.0.0-beta.7z', version: '5.0.0-beta', sizeBytes: 60 * 1024 ** 2, installAs: 'mod', premiumOnly: true } }),
    { ...clone(dyn), id: 'texgen', name: 'TexGen', purpose: 'Текстуры для дальних объектов', executableTitle: 'TexGenx64',
      path: 'D:\\For Modding\\DynDOLOD\\TexGenx64.exe', suggestedOutputMod: 'TexGen_Output' }, dyn,
    make('xlodgen', 'xLODGen', 'Генерация рельефа, ландшафта и карты окклюзии', '132',
      `${root}\\tools\\xLODGen\\xLODGenx64.exe`, 'xLODGen_Output', { executableTitle: 'xLODGenx64' }),
    make('synthesis', 'Synthesis', 'Автоматические патчи для вашей сборки', '0.35.4',
      `${root}\\tools\\Synthesis\\Synthesis.exe`, 'Synthesis_Output', { state: synthesisReady ? 'ready' : 'needs-setup', needsPrepare: !synthesisReady,
        problems: synthesisReady ? [] : [patchersProblem, sdkProblem],
        requires: [synthesisReady ? '.NET SDK 10.0.404 ✓' : '.NET SDK версии не ниже 5'], arguments: `--game-path "${root}\\Stock Game"` }),
  ];
  const sdkPlan: DotnetSdkPlan = { installed: synthesisReady, sdkVersion: '10.0.404', runtimes: ['9.0.23', '8.0.34'],
    totalBytes: 373 * 1024 ** 2, folder: `${root}\\tools\\dotnet`, minSdk: '5', touchesC: [] };
  const listeners = new Set<(rows: ToolInfo[]) => void>();
  tools.forEach(tool => { if (tool.outputMod) ensureMod(tool.outputMod); });
  const emit = () => listeners.forEach(cb => cb(clone(tools)));
  const get = (id: ToolId) => { const tool = tools.find(row => row.id === id); if (!tool) throw new Error('Инструмент не найден'); return tool; };
  const installing = new Set<ToolId>();
  const assertMutable = (id: ToolId) => {
    if (get(id).state === 'running' || installing.has(id)) throw new Error('Дождитесь завершения операции с инструментом.');
  };
  return {
    async listTools() { return clone(tools); },
    onTools(cb) { listeners.add(cb); cb(clone(tools)); return () => { listeners.delete(cb); }; },
    async runTool(id, unattended) {
      const tool = get(id);
      if (unattended && id !== 'pandora') throw new Error(`${tool.name} не умеет работать без участия (у него нет своих ключей автозапуска): запустите его обычной кнопкой.`);
      if (gameBusy() || tools.some(row => row.state === 'running')) throw new Error('Дождитесь завершения игры или инструмента.');
      assertMutable(id);
      if (!['ready', 'update'].includes(tool.state)) throw new Error('Сначала настройте инструмент.');
      const before = tool.state;
      const start = Date.now();
      tool.state = 'running'; emit();
      await wait(4000);
      if (tool.outputMod) ensureMod(tool.outputMod);
      // Quick Auto Clean saves cleaned plugins in place (in their own mods): the guard reports them.
      const changedInOtherMods = id === 'xedit-autoclean'
        ? [{ mod: 'Unofficial Skyrim Special Edition Patch', file: 'Update.esm' }] : [];
      const warning = changedInOtherMods.length
        ? ` Внимание: за время работы ${tool.name} изменился 1 файл в других модах: Unofficial Skyrim Special Edition Patch (1). Копии их прежнего вида у DXMod нет. Полный список — в dxmod.log.` : '';
      const result: ToolRunResult = { exitCode: 0, durationMs: Date.now() - start, outputMod: tool.outputMod,
        newFiles: id === 'pandora' ? 124 : 3, changedFiles: id === 'bodyslide' ? 218 : 12,
        message: `${tool.name}: работа завершена, файлы сохранены ${tool.outputMod ? `в «${tool.outputMod}»` : 'в overwrite'}.${warning}`,
        changedInOtherMods };
      tool.state = before; tool.lastRun = { at: new Date().toISOString(), ...result }; emit();
      return clone(result);
    },
    async installTool(id) {
      assertMutable(id);
      const tool = get(id), download = tool.download;
      if (!download) throw new Error('Нет файла для скачивания.');
      if (download.premiumOnly && !mockNexusPremium()) {
        window.open(download.url, '_blank', 'noopener,noreferrer');
        task({ id: `tool-${id}`, title: tool.name, progress: null, detail: 'Открыта страница Nexus · нажмите «Mod Manager Download»', outcome: 'done' });
        return;
      }
      installing.add(id);
      try {
        await simulateToolDownload(tool.name, download, progress => task({ id: `tool-${id}`, title: `Установка ${tool.name}`,
          progress, detail: `${download.fileName} · ${Math.round(progress * 100)}%`, outcome: null }));
        const ids: ToolId[] = id === 'dyndolod' || id === 'texgen' ? ['dyndolod', 'texgen'] : [id];
        const folderName = download.installAs === 'mod' ? tool.path?.split('\\mods\\')[1]?.split('\\')[0] ?? tool.name :
          ids.includes('dyndolod') ? 'DynDOLOD' : tool.name;
        tools = tools.map(row => ids.includes(row.id) ? { ...row, state: 'ready', version: download.version,
          latest: download.version, problems: [], download: null, source: download.installAs === 'mod' ? 'mod' : 'dxmod',
          path: `${build()}\\${download.installAs === 'mod' ? 'mods' : 'tools'}\\${folderName}\\${row.path?.split('\\').pop() ?? `${row.name}.exe`}` } : row);
        if (download.installAs === 'mod') ensureMod(folderName);
        task({ id: `tool-${id}`, title: tool.name, progress: 1, detail: 'Инструмент установлен и настроен', outcome: 'done' }); emit();
      } catch (error) {
        task({ id: `tool-${id}`, title: tool.name, progress: null, detail: String(error), outcome: 'failed' }); throw error;
      } finally { installing.delete(id); }
    },
    async setToolOutputMod(id, mod) {
      assertMutable(id);
      if (mod) ensureMod(mod);
      const tool = get(id); tool.outputMod = mod; emit(); return clone(tool);
    },
    async setToolPath(id, exePath) {
      assertMutable(id);
      if (!/^[a-z]:\\.+\.exe$/i.test(exePath.trim())) throw new Error('Укажите полный путь к файлу .exe.');
      const tool = get(id); tool.path = exePath.trim(); tool.source = 'user';
      tool.problems = tool.problems.filter(problem => !problem.includes('не существует'));
      tool.state = tool.problems.length ? 'needs-setup' : tool.latest && tool.version && tool.latest !== tool.version ? 'update' : 'ready';
      emit(); return clone(tool);
    },
    async installDotnetSdk() {
      if (sdkPlan.installed) return;
      for (let i = 0; i <= 8; i++) {
        task({ id: 'tools-dotnet', title: `.NET SDK ${sdkPlan.sdkVersion}`, progress: i / 8, detail: `Microsoft · ${Math.round(i / 8 * 373)} / 373 МБ · ${sdkPlan.folder}`, outcome: null });
        await wait(350);
      }
      sdkPlan.installed = true;
      const tool = get('synthesis');
      tool.problems = tool.problems.filter(problem => problem !== sdkProblem);
      tool.requires = [`.NET SDK ${sdkPlan.sdkVersion} ✓`];
      tool.state = tool.problems.length ? 'needs-setup' : 'ready'; emit();
      task({ id: 'tools-dotnet', title: `.NET SDK ${sdkPlan.sdkVersion}`, progress: 1, detail: 'Установлен на диск сборки', outcome: 'done' });
    },
    async getDotnetSdkPlan() { return clone(sdkPlan); },
    async prepareSynthesis() {
      const tool = get('synthesis');
      if (gameBusy() || tools.some(row => row.state === 'running')) throw new Error('Дождитесь завершения игры или инструмента.');
      assertMutable('synthesis');
      if (!tool.path) throw new Error('Synthesis не найден: укажите путь к exe.');
      if (!sdkPlan.installed) throw new Error('Чтобы собрать патчеры, Synthesis нужен .NET SDK 5 или новее: установите его кнопкой «Установить .NET SDK на диск сборки», затем повторите.');
      const start = Date.now();
      tool.state = 'running'; emit();
      await wait(3000);
      const result: ToolRunResult = { exitCode: 0, durationMs: Date.now() - start, outputMod: null,
        newFiles: 0, changedFiles: 0, message: 'Synthesis: все патчеры собраны вне VFS (8 из 8). Теперь «Запустить» соберёт патч в VFS.',
        changedInOtherMods: [] };
      tool.needsPrepare = false;
      tool.problems = tool.problems.filter(problem => problem !== patchersProblem);
      tool.state = tool.problems.length ? 'needs-setup' : 'ready';
      tool.lastRun = { at: new Date().toISOString(), ...result }; emit();
      return clone(result);
    },
  };
}
