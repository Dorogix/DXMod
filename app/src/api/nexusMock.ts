import type { DownloadJob, DownloadRow, DxApi, ModUpdate, NexusAccount, NexusFile, NexusModInfo, NxmHandlerState } from './contract';

import type { TaskInfo, ToolDownload } from './contract';

const copy = <T,>(value: T): T => structuredClone(value);
const wait = (ms = 500) => new Promise<void>(resolve => setTimeout(resolve, ms));
const MB = 1024 ** 2;
const emptyAccount: NexusAccount = { connected: false, name: null, isPremium: false, isSupporter: false, avatar: null, dailyRemaining: null, hourlyRemaining: null, error: null };
// Self-contained fixture artwork: mock screenshots never depend on an image server.
const artwork = (avatar = false) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="640" height="320" viewBox="0 0 640 320"><defs><linearGradient id="b" x2="1" y2="1"><stop stop-color="#32314e"/><stop offset="1" stop-color="#11121e"/></linearGradient></defs><path fill="url(#b)" d="M0 0h640v320H0z"/><circle cx="480" cy="85" r="46" fill="#e8e2ec"/><path d="M0 290 155 85 280 260 370 135 550 320H0" fill="#5d5b7d"/><path d="m155 85-40 115 40-26 38 18z" fill="#ddd9ee"/><path d="M0 320 270 190 410 320" fill="#25283d"/><text x="32" y="${avatar ? 265 : 290}" fill="#efecfa" font-family="Arial" font-size="${avatar ? 100 : 22}" letter-spacing="5">${avatar ? 'D' : 'NORTHERN ROADS'}</text></svg>`)}`;
let account = copy(emptyAccount);
const mo2 = '"D:\\TrueAE\\TRUEAE_V54_EXT\\nxmhandler.exe" "%1"';
let handler: NxmHandlerState = { registered: false, currentCommand: mo2, previousCommand: null, dxmodCommand: '"D:\\DXMod\\DXMod.exe" "%1"' };
const jobListeners = new Set<(jobs: DownloadJob[]) => void>();
const linkListeners = new Set<(url: string) => void>();
let complete: (row: DownloadRow) => void = () => {};
let deleteArchive: (path: string) => void = () => {};
let updateMods: (updates: ModUpdate[]) => void = () => {};
let reportTask: (task: TaskInfo) => void = () => {};
let downloadFolder = () => 'D:\\TrueAE\\TRUEAE_V54_EXT\\downloads';
let archiveInstalled: (path: string) => boolean | undefined = () => undefined;
let timer: ReturnType<typeof setInterval> | undefined;
let frozen = false;
let failOnce = true;
const makeJob = (id: string, name: string, state: DownloadJob['state'], size: number, progress: number, modId = 77530, installed = false): DownloadJob => ({ id, modName: name, fileName: `${name.replace(/ /g, '-')}-2.3.7z`, modId, fileId: 380001 + Number(id.replace(/\D/g, '') || 1), version: '2.3', sizeBytes: size * MB, doneBytes: size * MB * progress, speedBps: state === 'downloading' ? 5.8 * MB : null, state, error: null, path: state === 'done' ? `D:\\TrueAE\\downloads\\${name.replace(/ /g, '-')}-2.3.7z` : null, source: 'nxm', startedAt: new Date().toISOString(), resumable: true, installed });
let jobs: DownloadJob[] = [makeJob('demo-1', 'Northern Roads', 'downloading', 820, .36), makeJob('demo-2', 'Skyland AIO', 'downloading', 1840, .18, 34179), makeJob('demo-3', 'Open Animation Replacer', 'paused', 12, .62, 92109), makeJob('demo-5', 'Northern Roads Patches', 'done', 24, 1), makeJob('demo-7', 'SkyUI', 'done', 2.6, 1, 12604, true)];
// Like the core's .meta reader, reflect installs performed after the download finished.
const snapshot = () => copy(jobs.map(job => ({ ...job, installed: job.path ? archiveInstalled(job.path) ?? job.installed : job.installed })));
const emit = () => jobListeners.forEach(cb => cb(snapshot()));
function publishArchive(job: DownloadJob) {
  if (!job.path) return;
  complete({ file: job.fileName, path: job.path, sizeBytes: job.sizeBytes ?? job.doneBytes, modified: new Date().toISOString(), name: job.modName, modName: job.modName, version: job.version, nexusModId: job.modId, nexusFileId: job.fileId, installed: job.installed, installedAs: job.installed ? job.modName : null });
}
function tick() {
  if (frozen) return;
  for (const job of jobs) {
    if (job.id.startsWith('tool-download-')) continue;
    if (job.state === 'queued') { job.state = 'downloading'; continue; }
    if (job.state !== 'downloading') continue;
    job.speedBps = (5.8 + Math.sin(Date.now() / 2400) * .8) * MB;
    job.doneBytes = Math.min(job.sizeBytes ?? Infinity, job.doneBytes + job.speedBps / 2);
    if (job.id === 'demo-2' && failOnce && job.doneBytes > 1840 * MB * .195) {
      failOnce = false; job.state = 'failed'; job.speedBps = null; job.error = 'Соединение с CDN прервано. Повторите загрузку — прогресс сохранится.';
    } else if (job.sizeBytes !== null && job.doneBytes >= job.sizeBytes) {
      job.state = 'done'; job.speedBps = null; job.path = `${downloadFolder()}\\${job.fileName}`; publishArchive(job);
    }
  }
  emit();
}
const catalog = [
  [77530, 'Northern Roads', 'JPSteel2', 'Новые дороги, каменные мосты и дорожные указатели. Путешествие по Скайриму становится отдельной историей.'],
  [92109, 'Open Animation Replacer', 'Ersh', 'Современная замена анимаций с условиями и удобным интерфейсом.'],
  [34179, 'Skyland AIO', 'Skyking2020', 'Единый набор текстур архитектуры и ландшафта в разрешении 2K и 4K.'],
  [99999, 'Moonlit Character Collection', 'Luna', 'Демонстрационный набор внешности персонажей с отметкой для взрослых.'],
] as const;
const categories: NexusFile['category'][] = ['main', 'update', 'optional', 'misc', 'old', 'archived', 'other'];
function modInfo(id: number): NexusModInfo {
  const entry = catalog.find(row => row[0] === id);
  if (!entry) throw new Error('Мод не найден. В демо доступны ID: 77530, 92109, 34179 и 99999.');
  const labels = ['Основной архив · 2K', 'Исправления 2.3.1', 'Патчи совместимости', 'Ресурсы для авторов', 'Предыдущая версия 2.2', 'Архивная версия 2.0', 'Дополнительные материалы'];
  return { modId: id, name: entry[1], author: entry[2], summary: entry[3], version: '2.3', pictureUrl: artwork(), endorsements: 28463, updatedAt: '2026-11-12T14:30:00Z', adult: id === 99999, url: `https://www.nexusmods.com/skyrimspecialedition/mods/${id}`, installedAs: id === 77530 ? ['Northern Roads'] : [], files: categories.map((category, i) => ({ fileId: id * 10 + i, name: labels[i], version: i < 4 ? '2.3' : '2.2', category, sizeBytes: [820, 5.2, 24, 36, 790, 740, 2.4][i] * MB, uploadedAt: `2026-11-${12 - i}T14:30:00Z`, description: ['Текстуры дорог и мостов. Выберите один основной архив.', 'Исправляет стыки дорог у Вайтрана. Установите поверх основного файла.', 'Совместимость с Lux Via и ландшафтными модами. Выбор в установщике.', 'Исходные материалы для создания собственных патчей.', 'Для сборок, использующих старые патчи.', 'Сохранено автором для совместимости.', 'Справочные файлы и примеры.'][i], fileName: `${entry[1].replace(/ /g, '-')}-${i}-${i < 4 ? '2.3' : '2.2'}.7z`, isPrimary: i === 0 })) };
}
function requireAccount() {
  if (!account.connected) throw new Error('Подключите аккаунт Nexus Mods в настройках.');
  if (account.error) throw new Error(account.error);
  account.dailyRemaining = Math.max(0, (account.dailyRemaining ?? 2500) - 1);
  account.hourlyRemaining = Math.max(0, (account.hourlyRemaining ?? 100) - 1);
}
function findJob(id: string) {
  const job = jobs.find(row => row.id === id);
  if (!job) throw new Error('Загрузка уже удалена из очереди.');
  return job;
}
const api: Pick<DxApi, 'getNexusAccount' | 'setNexusApiKey' | 'forgetNexusApiKey' | 'openNexusApiKeyPage' | 'getNxmHandler' | 'setNxmHandler' | 'listDownloadJobs' | 'startNxmDownload' | 'getNexusMod' | 'downloadNexusFile' | 'openNexusPage' | 'pauseDownload' | 'resumeDownload' | 'cancelDownload' | 'retryDownload' | 'removeDownloadJob' | 'checkModUpdates' | 'onDownloadJobs' | 'onNxmLink'> = {
  async getNexusAccount() { return copy(account); },
  async setNexusApiKey(key) {
    await wait(700);
    if (!['demo-free', 'demo-premium', 'demo-supporter', 'demo-rate-limit'].includes(key.trim())) throw new Error('Ключ не прошёл проверку. Скопируйте личный API-ключ целиком и попробуйте снова.');
    account = { connected: true, name: 'Doryx', isPremium: key.trim() === 'demo-premium', isSupporter: key.trim() === 'demo-supporter', avatar: artwork(true), dailyRemaining: 2478, hourlyRemaining: 96, error: key.trim() === 'demo-rate-limit' ? 'Лимит запросов Nexus исчерпан. Повторите после сброса часового лимита.' : null };
    if (account.error) { account.dailyRemaining = 0; account.hourlyRemaining = 0; }
    return copy(account);
  },
  async forgetNexusApiKey() { await wait(); account = copy(emptyAccount); },
  async openNexusApiKeyPage() { window.open('https://www.nexusmods.com/users/myaccount?tab=api', '_blank', 'noopener,noreferrer'); },
  async getNxmHandler() { return copy(handler); },
  async setNxmHandler(enabled) { await wait(); if (handler.registered !== enabled) handler = enabled ? { ...handler, registered: true, previousCommand: handler.currentCommand, currentCommand: handler.dxmodCommand } : { ...handler, registered: false, currentCommand: handler.previousCommand, previousCommand: null }; return copy(handler); },
  async listDownloadJobs() { return snapshot(); },
  async startNxmDownload(url) {
    const match = /^nxm:\/\/skyrimspecialedition\/mods\/(\d+)\/files\/(\d+)/i.exec(url);
    if (!match) throw new Error('Некорректная ссылка Nexus для Skyrim Special Edition.');
    const info = modInfo(Number(match[1]));
    const job = makeJob(crypto.randomUUID(), info.name, 'queued', 82, 0, info.modId);
    job.fileId = Number(match[2]); jobs.unshift(job); emit(); return copy(job);
  },
  async getNexusMod(value) {
    await wait(1100); requireAccount();
    const id = /^\d+$/.test(value.trim()) ? Number(value.trim()) : (() => { try { const url = new URL(value); return /^(www\.)?nexusmods\.com$/.test(url.hostname) ? Number(/^\/skyrimspecialedition\/mods\/(\d+)\/?$/.exec(url.pathname)?.[1]) : NaN; } catch { return NaN; } })();
    if (!id) throw new Error('Введите ID мода или ссылку nexusmods.com/skyrimspecialedition/mods/…');
    return copy(modInfo(id));
  },
  async downloadNexusFile(modId, fileId) {
    await wait(); requireAccount(); if (!account.isPremium) throw new Error('Прямая загрузка доступна только с Nexus Premium. Нажмите «Скачать через сайт», затем «Mod Manager Download».');
    const info = modInfo(modId), file = info.files.find(row => row.fileId === fileId);
    if (!file) throw new Error('Файл больше недоступен. Обновите страницу мода.');
    const job = makeJob(crypto.randomUUID(), info.name, 'queued', (file.sizeBytes ?? 82 * MB) / MB, 0, modId);
    job.fileName = file.fileName; job.fileId = fileId; job.version = file.version; job.source = 'premium'; jobs.unshift(job); emit(); return copy(job);
  },
  async openNexusPage(modId, filesTab) { window.open(`https://www.nexusmods.com/skyrimspecialedition/mods/${modId}${filesTab ? '?tab=files' : ''}`, '_blank', 'noopener,noreferrer'); },
  async pauseDownload(id) { const job = findJob(id); if (job.resumable && ['queued', 'downloading'].includes(job.state)) { job.state = 'paused'; job.speedBps = null; emit(); } },
  async resumeDownload(id) { const job = findJob(id); if (job.state === 'paused' && job.resumable) { job.state = 'downloading'; emit(); } },
  async cancelDownload(id) { const job = findJob(id); job.state = 'canceled'; job.doneBytes = 0; job.speedBps = null; job.path = null; emit(); },
  async retryDownload(id) { const job = findJob(id); job.state = 'queued'; job.error = null; emit(); },
  async removeDownloadJob(id, deleteFile) { const job = findJob(id); if (deleteFile && job.path) deleteArchive(job.path); jobs = jobs.filter(row => row.id !== id); emit(); },
  async checkModUpdates() {
    const task: TaskInfo = { id: 'nexus-updates', title: 'Проверка обновлений Nexus', progress: null, detail: 'Запрос версий установленных модов', outcome: null };
    reportTask(task);
    try {
      await wait(1000); requireAccount();
      const updates: ModUpdate[] = [{ modId: 77530, modName: 'Northern Roads', installed: '1.4.0', latest: '2.0.0', warning: '2.0.0, похоже, только для Skyrim 1.7 — у вас 1.6.1170', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/77530' }, { modId: 92109, modName: 'Open Animation Replacer', installed: '2.3.6', latest: '2.3.7', warning: null, url: 'https://www.nexusmods.com/skyrimspecialedition/mods/92109' }];
      updateMods(updates);
      reportTask({ ...task, progress: 1, detail: `Найдено обновлений: ${updates.length}`, outcome: 'done' });
      return copy(updates);
    } catch (error) {
      reportTask({ ...task, detail: error instanceof Error ? error.message : String(error), outcome: 'failed' });
      throw error;
    }
  },
  onDownloadJobs(cb) { jobListeners.add(cb); cb(snapshot()); if (!timer) timer = setInterval(tick, 500); return () => { jobListeners.delete(cb); if (!jobListeners.size) { clearInterval(timer); timer = undefined; } }; },
  onNxmLink(cb) { linkListeners.add(cb); return () => { linkListeners.delete(cb); }; },
};
export function createNexusMock(onComplete: typeof complete, onDelete: typeof deleteArchive, onUpdates: typeof updateMods, folder: () => string, onTask: typeof reportTask = () => {}, installed: typeof archiveInstalled = () => undefined) { complete = onComplete; deleteArchive = onDelete; updateMods = onUpdates; downloadFolder = folder; reportTask = onTask; archiveInstalled = installed; return api; }
export const mockNexusPremium = () => account.isPremium;

/** Tools share the existing queue, archive list, progress events and cancellation controls. */
export async function simulateToolDownload(name: string, file: ToolDownload, progress: (value: number) => void) {
  const job: DownloadJob = { id: `tool-download-${Date.now()}`, fileName: file.fileName ?? `${name}.7z`, modName: name,
    modId: null, fileId: null, version: file.version, sizeBytes: file.sizeBytes, doneBytes: 0, speedBps: null,
    state: 'queued', error: null, path: null, source: file.site === 'nexus' ? 'premium' : 'url',
    startedAt: new Date().toISOString(), resumable: true, installed: false };
  jobs.unshift(job); emit();
  for (let step = 0; step <= 12; step++) {
    await wait(250);
    while (job.state === 'paused') await wait(250);
    if (job.state === 'canceled' || !jobs.includes(job)) throw new Error('Загрузка инструмента отменена.');
    job.state = 'downloading'; job.doneBytes = Math.round((file.sizeBytes ?? 0) * step / 12);
    job.speedBps = (file.sizeBytes ?? 0) / 3; progress(step / 12); emit();
  }
  job.state = 'done'; job.speedBps = null; job.installed = true;
  job.path = `${downloadFolder()}\\${job.fileName}`; publishArchive(job); emit();
}
export const nexusMockControls = {
  async link() { const url = 'nxm://skyrimspecialedition/mods/77530/files/380001'; await api.startNxmDownload(url); linkListeners.forEach(cb => cb(url)); },
  /** «Add to Vortex» on a collection page: not queued, only handed to the window (collections E1). */
  collectionLink(url = 'nxm://skyrimspecialedition/collections/adlt18/revisions/4') { linkListeners.forEach(cb => cb(url)); },
  freeze(value: boolean) { frozen = value; },
  allStates() {
    frozen = true; failOnce = false;
    jobs = [makeJob('demo-1', 'Northern Roads', 'downloading', 820, .46), makeJob('demo-2', 'Skyland AIO', 'failed', 1840, .19, 34179), makeJob('demo-3', 'Open Animation Replacer', 'paused', 12, .62, 92109), makeJob('demo-4', 'Lux Via', 'queued', 68, 0), makeJob('demo-5', 'Northern Roads Patches', 'done', 24, 1), makeJob('demo-6', 'Skyland Optional', 'canceled', 36, 0), makeJob('demo-7', 'SkyUI', 'done', 2.6, 1, 12604, true)];
    jobs[1].error = 'Соединение с CDN прервано. Можно продолжить с сохранённого места.';
    jobs.filter(job => job.state === 'done').forEach(job => { job.path = `${downloadFolder()}\\${job.fileName}`; });
    jobs.filter(job => job.state === 'done').forEach(publishArchive); emit();
  },
};

