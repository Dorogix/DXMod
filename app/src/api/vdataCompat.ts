import type { VDataStatus } from './contract';

export const vdataUnavailable = 'Старое ядро: просмотр «Данных» пока недоступен. Обновите ядро DXMod и откройте сборку снова.';
export function unavailableVData(): VDataStatus {
  return { generation: 0, profile: '', state: 'error', archiveLayer: 'error', files: 0, looseFiles: 0,
    archiveFiles: 0, folders: 0, conflicts: 0, archives: { loaded: 0, notLoaded: [], missingInIni: [] },
    builtMs: 0, message: vdataUnavailable };
}
