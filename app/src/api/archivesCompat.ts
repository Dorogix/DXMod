import type { ArchiveList } from './contract';

export const archivesUnavailable = 'Старое ядро: команды BSA/BA2 ещё недоступны. Нужна новая версия ядра DXMod. Файлы не изменялись.';
export const unavailableArchives = (): ArchiveList => ({ generation: -1, profile: '', archives: [], missingInIni: [], building: false });
export const archiveNumber = (n: number) => n.toLocaleString('ru-RU').replace(/[\u00a0\u202f]/g, '\u2009');
