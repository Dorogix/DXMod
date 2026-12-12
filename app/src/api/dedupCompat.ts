import type { DedupKind, DedupSkipReason, DedupStatus } from './contract';

export const dedupUnavailable = 'Старое ядро: команды склада ещё недоступны. Нужна новая версия ядра DXMod. Файлы не изменялись.';
export const unavailableDedup = (): DedupStatus => ({ state: 'blocked', blockedReason: dedupUnavailable,
  linkedGroups: 0, linkedFiles: 0, savedBytes: 0, availableBytes: null, changes: 0, protect: true,
  lastScanAt: null, lastCheckAt: null, journalPending: false, scan: null });
export const oldDedupCore = (s: DedupStatus | null) => s?.blockedReason === dedupUnavailable;
export const dedupGB = (bytes: number) => {
  if (Math.round(bytes / 1024) < 1024) return `${(bytes / 1024).toLocaleString('ru-RU', { maximumFractionDigits: 0 })} КБ`;
  const megabytes = Math.round(bytes / 1048576 * 10) / 10 < 1024;
  return `${(bytes / (megabytes ? 1048576 : 1073741824)).toLocaleString('ru-RU', { minimumFractionDigits: 1, maximumFractionDigits: 1 })} ${megabytes ? 'МБ' : 'ГБ'}`;
};
export const dedupNumber = (n: number) => n.toLocaleString('ru-RU');
export const dedupKinds: Record<DedupKind, string> = { textures: 'Текстуры', meshes: 'Модели', animations: 'Анимации', sounds: 'Звуки', scripts: 'Скрипты', archives: 'Архивы', interface: 'Интерфейс', code: 'SKSE DLL', bodyslide: 'Заготовки BodySlide' };
export const dedupReasons: Record<DedupSkipReason, string> = {
  'generator-output': 'Выводы генераторов', 'generator-target': 'Пути, которые пишут генераторы', overwrite: 'Overwrite', root: 'Root', config: 'Настройки и логи', plugin: 'Плагины', 'tool-data': 'Рабочие данные инструментов', 'bodyslide-off': 'Заготовки BodySlide (не включены)', small: 'Меньше выбранного порога', attributes: 'Разные атрибуты', security: 'Разные права доступа', 'other-volume': 'На другом диске', 'in-use': 'Занят другой программой — повторите позже', changed: 'Изменился после поиска — нужен новый поиск', 'link-limit': 'Достигнут предел жёстких ссылок',
};
export const dedupWarning = 'Если программа перепишет такой файл «на месте» (BodySlide/Outfit Studio, Cathedral Assets Optimizer, texconv, экспорт лиц в Creation Kit), изменятся все его копии сразу, а прежнее содержимое останется только в архиве загрузки. Поэтому DXMod не связывает выводы генераторов, настройки, плагины, Root и Overwrite, ставит на связанные файлы «только чтение» и проверяет их после каждого запуска. Программы, запущенные не из DXMod (например, из MO2), он проверит при следующем открытии. BodySlide должен писать в отдельный вывод.';
