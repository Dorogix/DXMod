import type { PapyrusLogging, PulseSessionDetail, PulseSessionSummary, PulseState } from './contract';

export const pulseSessionSummary = ({ minutes: _m, holders: _h, errors: _e, snapshots: _s, signals: _g, loadNoise: _l, ...summary }: PulseSessionDetail): PulseSessionSummary => summary;

export const pulseUnavailable = 'Пульс Papyrus недоступен: окно и ядро DXMod разных версий. Переустановите DXMod.';
export const emptyPulse = (message = ''): PulseState => ({
  sessionId: null, phase: 'idle', level: 'unknown', levelSource: null, startedAt: null,
  logOpenedAt: null, launchedBy: null, logging: 'unknown', live: false,
  rates: { linesPerMin: 0, errorsPerMin: 0, dumpsPerMin: 0 }, minutes: [], holders: [],
  errors: [], snapshots: [], signals: [], message,
});
export const unknownLogging = (): PapyrusLogging => ({ logging: null, trace: null, debugInfo: null,
  chain: [], decidedBy: null, logDir: null, note: pulseUnavailable });
