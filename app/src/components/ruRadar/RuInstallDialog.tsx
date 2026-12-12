import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  Download,
  ExternalLink,
  FileArchive,
  FolderOpen,
  Loader2,
  Trash2,
} from 'lucide-react';
import { Modal } from '../Dialogs';
import { RuFomodStep } from './RuFomodStep';
import '../../RuFomod.css';
import type {
  DownloadJob,
  FomodNext,
  FomodStep,
  InstallResult,
  RuCandidate,
  RuCandidateFile,
  RuInstallPlan,
  RuInstallRequest,
  RuInstalledTranslation,
  RuModRow,
  RuPluginCheck,
} from '../../api/contract';

type Phase = 'choose' | 'waiting' | 'checking' | 'fomod' | 'plan' | 'installing' | 'success';
type WaitingMode = 'premium' | 'nexus';
type RegenTool = RuInstallPlan['regenAfter'][number];

const FILE_LABELS: Record<RuCandidateFile['category'], string> = {
  main: 'Основной',
  update: 'Обновление',
  optional: 'Дополнительный',
  misc: 'Разное',
  old: 'Старый',
  archived: 'Архив',
};

const TOOLS: Record<RegenTool, string> = {
  pandora: 'Pandora',
  bodyslide: 'BodySlide',
  synthesis: 'Synthesis',
  texgen: 'TexGen',
  dyndolod: 'DynDOLOD',
  xlodgen: 'xLODGen',
};

function number(value: number): string {
  return value.toLocaleString('ru-RU');
}

function plural(value: number, one: string, few: string, many: string): string {
  const n = Math.abs(Math.trunc(value));
  if (n % 100 >= 11 && n % 100 <= 14) return many;
  const d = n % 10;
  return d === 1 ? one : d >= 2 && d <= 4 ? few : many;
}

function quantity(value: number, one: string, few: string, many: string): string {
  return `${number(value)} ${plural(value, one, few, many)}`;
}

function bytes(value: number | null): string {
  if (value === null || !Number.isFinite(value) || value < 0) return 'размер неизвестен';

  const units = ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'];
  let size = value;
  let index = 0;

  while (size >= 1024 && index < units.length - 1) {
    size /= 1024;
    index++;
  }

  return `${size.toLocaleString('ru-RU', { maximumFractionDigits: index === 0 ? 0 : 1 })} ${units[index]}`;
}

function date(value: string | null): string {
  if (!value) return 'дата неизвестна';

  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return 'дата неизвестна';

  return parsed.toLocaleDateString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
  });
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function newestFirst(a: RuCandidateFile, b: RuCandidateFile): number {
  const aTime = a.uploadedAt ? Date.parse(a.uploadedAt) : 0;
  const bTime = b.uploadedAt ? Date.parse(b.uploadedAt) : 0;

  return (Number.isFinite(bTime) ? bTime : 0) -
    (Number.isFinite(aTime) ? aTime : 0);
}

function defaultFile(candidate: RuCandidate): RuCandidateFile | null {
  const files = candidate.files ?? [];

  if (candidate.forVersion) {
    const match = [...files]
      .filter((file) => file.version === candidate.forVersion)
      .sort(newestFirst)[0];

    if (match) return match;
  }

  return [...files]
    .filter((file) => file.category === 'main')
    .sort(newestFirst)[0]
    ?? [...files]
      .filter((file) => file.category !== 'old' && file.category !== 'archived')
      .sort(newestFirst)[0]
    ?? [...files].sort(newestFirst)[0]
    ?? null;
}

function Verdict({ check }: { check: RuPluginCheck }) {
  let label: string;
  let tone: 'good' | 'warning' | 'danger';

  switch (check.verdict) {
    case 'same-version':
      label = 'Перевод той же версии';
      tone = 'good';
      break;

    case 'text-plus':
      label = `Есть отличия кроме текста: ${quantity(
        check.nonTextDiff,
        'запись',
        'записи',
        'записей',
      )}`;

      if (check.diffTypes.length) {
        label += ` (${check.diffTypes.join(', ')})`;
      }

      tone = 'warning';
      break;

    case 'other-version':
      label = 'Перевод от другой версии мода';
      tone = 'danger';
      break;

    case 'other-masters':
      label = 'Другие мастера';
      tone = 'danger';
      break;

    case 'new-plugin':
      label = 'Новый плагин — в сборке его нет';
      tone = 'warning';
      break;
  }

  return (
    <span className={`rr-ti-verdict rr-ti-verdict--${tone}`}>
      {label}
    </span>
  );
}

function PluginDetails({ check }: { check: RuPluginCheck }) {
  return (
    <article className="rr-ti-check-card">
      <div className="rr-ti-check-card__top">
        <strong className="rr-break">{check.plugin}</strong>
        <Verdict check={check} />
      </div>

      <p className="rr-ti-muted">
        Мастера {check.mastersSame ? 'совпадают' : 'не совпадают'} · набор записей{' '}
        {check.recordSetSame ? 'совпадает' : 'не совпадает'} · число записей{' '}
        {check.recordCountSame ? 'совпадает' : 'не совпадает'}
      </p>

      <p className="rr-ti-muted">
        Русских строк: {number(check.cyrillic)} · английских: {number(check.latin)}
      </p>

      {check.target && (
        <p className="rr-ti-muted">
          Сравниваем с: <span className="rr-break">{check.target}</span>
        </p>
      )}

      {check.alsoComparedWith && (
        <p className="rr-ti-muted">
          Сравнено с копией в «{check.alsoComparedWith}»
        </p>
      )}

      {check.identical && (
        <p className="rr-ti-warning">
          Совпадает побайтно с плагином, который игра уже загружает, — ничего не изменит.
        </p>
      )}

      {check.eslFix && (
        <p className="rr-ti-note">
          Флаг ESL как у оригинала — поставим на копию перевода.
        </p>
      )}

      {check.hiddenBy && (
        <p className={check.hiddenByTool === 'eslifier' || check.aboveCopy !== 'offer' ? 'rr-ti-warning' : 'rr-ti-muted'}>
          {check.hiddenByTool === 'eslifier'
            ? `Перевод будет скрыт копией в «${check.hiddenBy}» — после установки пересоберите ESLifier.`
            : check.aboveCopy === 'refused'
              ? `Перевод будет скрыт копией в «${check.hiddenBy}», а встать выше неё нельзя — причина в предупреждениях.`
              : check.aboveCopy === 'offer'
                ? `Перевод будет скрыт копией в «${check.hiddenBy}» — можно поставить его выше копии.`
                : `Перевод будет скрыт копией в «${check.hiddenBy}».`}
        </p>
      )}
    </article>
  );
}

export function RuInstallDialog(props: {
  row: RuModRow;
  candidate: RuCandidate;
  account: { connected: boolean; premium: boolean };
  jobs: DownloadJob[];
  onDownload(nexusModId: number, fileId: number): Promise<DownloadJob>;
  onOpenPage(nexusModId: number): void;
  onPickArchive(): Promise<string | null>;
  onPlan(archive: string, name?: string | null, fomodSession?: string | null): Promise<RuInstallPlan>;
  onFomodStart(archive: string): Promise<FomodNext>;
  onFomodNext(session: string, selections: Record<string, string[]>): Promise<FomodNext>;
  onFomodBack(session: string): Promise<FomodStep>;
  onFomodCancel(session: string): Promise<void>;
  onInstall(req: RuInstallRequest): Promise<InstallResult>;
  onOpenInstaller(archive: string): void;
  onClose(): void;
}) {
  const {
    row,
    candidate,
    account,
    jobs,
    onDownload,
    onOpenPage,
    onPickArchive,
    onPlan,
    onFomodStart,
    onFomodNext,
    onFomodBack,
    onFomodCancel,
    onInstall,
    onOpenInstaller,
    onClose,
  } = props;

  const radioName = useId();
  const oldId = useId();
  const openedAt = useRef(Date.now());
  const taskToken = useRef(0);
  const observedJob = useRef<string | null>(null);

  const [phase, setPhase] = useState<Phase>('choose');
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const [oldOpen, setOldOpen] = useState(() => {
    const initial = defaultFile(candidate);
    return initial?.category === 'old' || initial?.category === 'archived';
  });

  const [waitingMode, setWaitingMode] = useState<WaitingMode>('nexus');
  const [waitingSince, setWaitingSince] = useState(openedAt.current);
  const [waitingId, setWaitingId] = useState<string | null>(null);
  const [jobSnapshot, setJobSnapshot] = useState<DownloadJob | null>(null);
  const [creatingDownload, setCreatingDownload] = useState(false);
  const [pickingArchive, setPickingArchive] = useState(false);

  const [plan, setPlan] = useState<RuInstallPlan | null>(null);
  const [name, setName] = useState('');
  const [consent, setConsent] = useState(false);
  const [placeAboveCopies, setPlaceAboveCopies] = useState(true);

  const [source, setSource] = useState<{
    fileId: number | null;
    version: string | null;
  }>({
    fileId: null,
    version: candidate.version,
  });

  const [installed, setInstalled] = useState<InstallResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [replanning, setReplanning] = useState(false);
  const [fomodStep, setFomodStep] = useState<FomodStep | null>(null);
  const [fomodArchive, setFomodArchive] = useState<string | null>(null);
  const [fomodBusy, setFomodBusy] = useState(false);
  const [fomodError, setFomodError] = useState<string | null>(null);
  // The core's FOMOD session of this dialog (wizard or a plan made with it): cancelled when abandoned,
  // forgotten after a successful install (installMod consumes it).
  const sessionRef = useRef<string | null>(null);
  const fomodCancelRef = useRef(onFomodCancel);
  fomodCancelRef.current = onFomodCancel;
  const dropSession = () => {
    const session = sessionRef.current;
    sessionRef.current = null;
    if (session) void fomodCancelRef.current(session).catch(() => {});
  };
  const replanToken = useRef(0);
  // The wrapper passes a new onPlan on every render (the download queue updates it): keep the latest in a ref.
  const planRef = useRef(onPlan);
  planRef.current = onPlan;

  useEffect(() => () => {
    dropSession();
    taskToken.current++;
  }, []);

  const selectedFile = useMemo(() => {
    const files = candidate.files ?? [];

    return selectedId === null
      ? defaultFile(candidate)
      : files.find((file) => file.fileId === selectedId) ?? null;
  }, [candidate, selectedId]);

  const currentFiles = candidate.files?.filter(
    (file) => file.category !== 'old' && file.category !== 'archived',
  ) ?? [];

  const oldFiles = candidate.files?.filter(
    (file) => file.category === 'old' || file.category === 'archived',
  ) ?? [];

  const downloaded = jobs
    .filter(
      (job) =>
        job.modId === candidate.nexusModId &&
        job.state === 'done' &&
        job.path,
    )
    .sort(
      (a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt),
    )[0];

  const activeJob = waitingMode === 'premium'
    ? (jobs.find((job) => job.id === waitingId) ?? jobSnapshot)
    : [...jobs]
        .filter(
          (job) =>
            job.modId === candidate.nexusModId &&
            Number.isFinite(Date.parse(job.startedAt)) &&
            Date.parse(job.startedAt) >= Math.max(openedAt.current, waitingSince),
        )
        .sort(
          (a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt),
        )[0] ?? null;

  const beginCheck = useCallback(async (
    archive: string,
    fileId: number | null,
    version: string | null,
  ) => {
    const token = ++taskToken.current;

    setSource({ fileId, version });
    setPlan(null);
    setError(null);
    setPhase('checking');

    try {
      const nextPlan = await onPlan(archive);

      if (token !== taskToken.current) return;

      if (nextPlan.fomod && !nextPlan.fomodSession) {
        // A FOMOD translation: choose the options first, then the plan is made for those files.
        setFomodArchive(archive);
        setFomodError(null);
        setFomodBusy(true);
        setPhase('fomod');
        try {
          const first = await onFomodStart(archive);
          if (token !== taskToken.current) return;
          setFomodBusy(false);
          sessionRef.current = first.kind === 'step' ? first.step.session : first.summary.session;
          if (first.kind === 'step') setFomodStep(first.step);
          else await planWithSession(archive, first.summary.session, token);
        } catch (cause) {
          if (token !== taskToken.current) return;
          setFomodBusy(false);
          setPlan(nextPlan);
          setPhase('plan');
          setError(`Не удалось открыть установщик FOMOD: ${errorText(cause)}`);
        }
        return;
      }

      setPlan(nextPlan);
      setName(nextPlan.name);
      setConsent(false);
      setPlaceAboveCopies(nextPlan.plugins.some((check) => check.aboveCopy === 'offer'));
      setPhase('plan');
    } catch (cause) {
      if (token !== taskToken.current) return;

      setError(`Не удалось проверить перевод: ${errorText(cause)}`);
      setPhase('choose');
    }
  }, [onPlan, onFomodStart]);

  useEffect(() => {
    if (
      phase !== 'waiting' ||
      activeJob?.state !== 'done' ||
      !activeJob.path
    ) {
      return;
    }

    if (observedJob.current === activeJob.id) return;

    observedJob.current = activeJob.id;

    const matchingFile = candidate.files?.find(
      (file) => file.fileId === activeJob.fileId,
    );

    void beginCheck(
      activeJob.path,
      matchingFile?.fileId ?? selectedFile?.fileId ?? activeJob.fileId,
      matchingFile?.version ??
        selectedFile?.version ??
        activeJob.version ??
        candidate.version,
    );
  }, [
    phase,
    activeJob,
    beginCheck,
    candidate.files,
    candidate.version,
    selectedFile,
  ]);

  async function planWithSession(archive: string, session: string, token: number): Promise<void> {
    setPhase('checking');
    try {
      const nextPlan = await planRef.current(archive, null, session);
      if (token !== taskToken.current) return;
      setFomodStep(null);
      setPlan(nextPlan);
      setName(nextPlan.name);
      setConsent(false);
      setPlaceAboveCopies(nextPlan.plugins.some((check) => check.aboveCopy === 'offer'));
      setPhase('plan');
    } catch (cause) {
      if (token !== taskToken.current) return;
      setError(`Не удалось проверить перевод: ${errorText(cause)}`);
      setPhase('choose');
    }
  }

  async function fomodNext(selections: Record<string, string[]>): Promise<void> {
    if (!fomodStep || !fomodArchive) return;
    const token = taskToken.current;
    setFomodBusy(true);
    setFomodError(null);
    try {
      const next = await onFomodNext(fomodStep.session, selections);
      if (token !== taskToken.current) return;
      setFomodBusy(false);
      if (next.kind === 'step') setFomodStep(next.step);
      else await planWithSession(fomodArchive, next.summary.session, token);
    } catch (cause) {
      if (token !== taskToken.current) return;
      setFomodBusy(false);
      setFomodError(errorText(cause));
    }
  }

  async function fomodBack(): Promise<void> {
    if (!fomodStep) return;
    setFomodBusy(true);
    setFomodError(null);
    try {
      setFomodStep(await onFomodBack(fomodStep.session));
    } catch (cause) {
      setFomodError(errorText(cause));
    } finally {
      setFomodBusy(false);
    }
  }

  function fomodCancel(): void {
    setFomodStep(null);
    setFomodArchive(null);
    backToFiles();
  }

  // A typed name goes back to the core: an existing mod may need consent or block the install.
  useEffect(() => {
    if (phase !== 'plan' || !plan || (plan.fomod && !plan.fomodSession)) return;
    const typed = name.trim();
    if (!typed || typed === plan.name) { setReplanning(false); return; }
    const token = ++replanToken.current;
    setReplanning(true);
    const timer = window.setTimeout(() => {
      planRef.current(plan.archive, typed, plan.fomodSession).then(
        (next) => {
          if (token !== replanToken.current) return;
          setPlan(next);
          setConsent(false);
          setReplanning(false);
        },
        (cause) => {
          if (token !== replanToken.current) return;
          setReplanning(false);
          setError(`Не удалось проверить имя: ${errorText(cause)}`);
        },
      );
    }, 500);
    return () => window.clearTimeout(timer);
  }, [name, phase, plan]);

  function backToFiles(): void {
    dropSession();
    taskToken.current++;
    observedJob.current = null;
    setCreatingDownload(false);
    setPickingArchive(false);
    setError(null);
    setPhase('choose');
  }

  async function downloadPremium(): Promise<void> {
    if (
      !account.connected ||
      !account.premium ||
      !selectedFile ||
      creatingDownload
    ) {
      return;
    }

    const token = ++taskToken.current;

    observedJob.current = null;
    setWaitingMode('premium');
    setWaitingId(null);
    setJobSnapshot(null);
    setCreatingDownload(true);
    setError(null);
    setPhase('waiting');

    try {
      const job = await onDownload(
        candidate.nexusModId,
        selectedFile.fileId,
      );

      if (token !== taskToken.current) return;

      setWaitingId(job.id);
      setJobSnapshot(job);
    } catch (cause) {
      if (token !== taskToken.current) return;

      setError(`Не удалось начать загрузку: ${errorText(cause)}`);
      setPhase('choose');
    } finally {
      if (token === taskToken.current) {
        setCreatingDownload(false);
      }
    }
  }

  function openNexusForDownload(): void {
    const token = ++taskToken.current;

    setWaitingMode('nexus');
    setWaitingSince(Date.now());
    setWaitingId(null);
    setJobSnapshot(null);
    observedJob.current = null;
    setError(null);
    setPhase('waiting');

    try {
      onOpenPage(candidate.nexusModId);
    } catch (cause) {
      if (token !== taskToken.current) return;

      setError(`Не удалось открыть Nexus: ${errorText(cause)}`);
      setPhase('choose');
    }
  }

  async function pickArchive(): Promise<void> {
    if (pickingArchive) return;

    const token = ++taskToken.current;

    setPickingArchive(true);
    setError(null);

    try {
      const archive = await onPickArchive();

      if (token !== taskToken.current) return;

      if (archive) {
        setPickingArchive(false);
        await beginCheck(archive, null, null);
      }
    } catch (cause) {
      if (token !== taskToken.current) return;

      setError(`Не удалось выбрать архив: ${errorText(cause)}`);
    } finally {
      if (token === taskToken.current) {
        setPickingArchive(false);
      }
    }
  }

  async function install(): Promise<void> {
    if (
      !plan ||
      plan.blocked ||
      (plan.fomod && !plan.fomodSession) ||
      !name.trim() ||
      (plan.needsConsent.length > 0 && !consent)
    ) {
      return;
    }

    const token = ++taskToken.current;

    setError(null);
    setPhase('installing');

    try {
      const request: RuInstallRequest = {
        archive: plan.archive,
        forModId: row.modId,
        name: name.trim(),
        acceptWarnings: consent,
        fomodSession: plan.fomodSession,
        placeAboveCopies,
        source: {
          nexusModId: candidate.nexusModId,
          fileId: source.fileId,
          version: source.version,
        },
      };

      const result = await onInstall(request);

      if (token !== taskToken.current) return;

      sessionRef.current = null;
      setInstalled(result);
      setPhase('success');
    } catch (cause) {
      if (token !== taskToken.current) return;

      setError(`Не удалось поставить перевод: ${errorText(cause)}`);
    }
  }

  const installingNow = phase === 'installing' && error === null;

  const close = () => {
    if (installingNow) return;
    dropSession();
    onClose();
  };

  const statusLabel: Record<DownloadJob['state'], string> = {
    queued: 'В очереди…',
    downloading: 'Скачиваем…',
    paused: 'Загрузка на паузе',
    done: 'Скачано',
    failed: 'Ошибка загрузки',
    canceled: 'Загрузка отменена',
  };

  const missingCopyNames = plan?.plugins
    .filter(
      (check) => check.hiddenBy && check.aboveCopy === 'offer',
    )
    .map((check) => check.hiddenBy!) ?? [];

  const copyNames = [...new Set(missingCopyNames)];

  const needsConsent = (plan?.needsConsent.length ?? 0) > 0;

  const canInstall = Boolean(
    plan &&
    !plan.blocked &&
    !(plan.fomod && !plan.fomodSession) &&
    !replanning &&
    name.trim() &&
    name.trim() === plan.name &&
    (!needsConsent || consent),
  );

  function fileRadio(file: RuCandidateFile) {
    return (
      <label className="rr-ti-file" key={file.fileId}>
        <input
          type="radio"
          name={radioName}
          value={file.fileId}
          checked={selectedFile?.fileId === file.fileId}
          onChange={() => setSelectedId(file.fileId)}
        />

        <span className="rr-ti-file__body">
          <span className="rr-ti-file__heading">
            <strong>{file.name}</strong>

            <span className="rr-ti-file__category">
              {FILE_LABELS[file.category]}
            </span>
          </span>

          <span className="rr-ti-muted rr-ti-file__meta">
            {file.version && <span>Версия {file.version}</span>}
            <span>{bytes(file.sizeBytes)}</span>
            {file.uploadedAt && <span>{date(file.uploadedAt)}</span>}
          </span>

          {file.description && (
            <span className="rr-ti-muted rr-ti-file__description">
              {file.description}
            </span>
          )}
        </span>
      </label>
    );
  }

  return (
    <Modal
      title="Поставить перевод"
      subtitle={`${candidate.title} → ${row.name}`}
      wide
      onClose={close}
    >
      <div className="rr-ti-dialog">
        {phase === 'choose' && (
          <section className="rr-ti-section">
            <h3>1. Файл перевода</h3>

            {candidate.files === null ? (
              <p className="rr-ti-muted">
                Файлы не загружены — выберите архив на диске
                или откройте страницу.
              </p>
            ) : candidate.files.length === 0 ? (
              <p className="rr-ti-muted">
                На странице нет доступных файлов.
              </p>
            ) : (
              <fieldset className="rr-ti-files">
                <legend>Выберите файл для установки</legend>

                {currentFiles.map(fileRadio)}

                {oldFiles.length > 0 && (
                  <div className="rr-ti-disclosure">
                    <button
                      type="button"
                      className="rr-ti-disclosure__toggle"
                      aria-expanded={oldOpen}
                      aria-controls={oldId}
                      onClick={() => setOldOpen((open) => !open)}
                    >
                      Старые файлы ({number(oldFiles.length)})

                      <ChevronDown
                        size={15}
                        className={oldOpen ? 'rr-ti-chevron--open' : ''}
                        aria-hidden="true"
                      />
                    </button>

                    <div
                      id={oldId}
                      hidden={!oldOpen}
                      className="rr-ti-disclosure__content"
                    >
                      {oldFiles.map(fileRadio)}
                    </div>
                  </div>
                )}
              </fieldset>
            )}

            {!account.connected ? (
              <p className="rr-alert rr-alert--notice">
                Nexus не подключён. Подключите аккаунт в настройках
                или выберите архив с диска.
              </p>
            ) : (
              <div className="rr-ti-actions">
                {account.premium && selectedFile && (
                  <button
                    type="button"
                    className="button primary small-button rr-ti-action"
                    disabled={creatingDownload || pickingArchive}
                    onClick={() => void downloadPremium()}
                  >
                    <Download size={15} aria-hidden="true" />
                    Скачать и проверить
                  </button>
                )}

                {(!account.premium || !selectedFile) && (
                  <button
                    type="button"
                    className="button small-button rr-ti-action"
                    disabled={pickingArchive}
                    onClick={openNexusForDownload}
                  >
                    <ExternalLink size={15} aria-hidden="true" />
                    Открыть страницу файлов на Nexus
                  </button>
                )}

                {!account.premium && (
                  <p className="rr-ti-muted rr-ti-hint">
                    Нажмите «Mod Manager Download» у нужного файла —
                    DXMod сам поймает загрузку.
                  </p>
                )}
              </div>
            )}

            {account.connected && downloaded?.path && (
              <div className="rr-ti-downloaded">
                <CheckCircle2 size={17} aria-hidden="true" />

                <span>
                  Уже скачано: <strong>{downloaded.fileName}</strong>
                </span>

                <button
                  type="button"
                  className="button small-button rr-ti-action"
                  disabled={pickingArchive}
                  onClick={() => {
                    const file = candidate.files?.find(
                      (entry) => entry.fileId === downloaded.fileId,
                    );

                    void beginCheck(
                      downloaded.path!,
                      file?.fileId ?? downloaded.fileId,
                      file?.version ??
                        downloaded.version ??
                        candidate.version,
                    );
                  }}
                >
                  Проверить его
                </button>
              </div>
            )}

            <div className="rr-ti-actions">
              <button
                type="button"
                className="button small-button rr-ti-action"
                disabled={pickingArchive || creatingDownload}
                onClick={() => void pickArchive()}
              >
                {pickingArchive ? (
                  <Loader2
                    size={15}
                    className="rr-spin"
                    aria-hidden="true"
                  />
                ) : (
                  <FolderOpen size={15} aria-hidden="true" />
                )}

                Выбрать архив на диске…
              </button>
            </div>

            {error && (
              <div className="rr-alert rr-alert--error" role="alert">
                {error}
              </div>
            )}
          </section>
        )}

        {phase === 'waiting' && (
          <section className="rr-ti-section" aria-live="polite">
            <h3>2. Ожидание загрузки</h3>

            <div className="rr-ti-waiting">
              <FileArchive size={20} aria-hidden="true" />

              <div>
                <strong className="rr-break">
                  {activeJob?.fileName ??
                    selectedFile?.name ??
                    candidate.title}
                </strong>

                <p className="rr-ti-muted">
                  {activeJob
                    ? statusLabel[activeJob.state]
                    : creatingDownload
                      ? 'Создаём загрузку…'
                      : 'Ждём файл из Nexus…'}
                </p>
              </div>
            </div>

            {activeJob?.sizeBytes != null && activeJob.sizeBytes > 0 && (
              <div className="rr-ti-progress">
                <div
                  className="rr-progress-track"
                  role="progressbar"
                  aria-label="Загрузка перевода"
                  aria-valuemin={0}
                  aria-valuemax={activeJob.sizeBytes}
                  aria-valuenow={Math.min(
                    activeJob.sizeBytes,
                    Math.max(0, activeJob.doneBytes),
                  )}
                >
                  <span
                    className="rr-progress-track__fill"
                    style={{
                      width: `${Math.min(
                        100,
                        Math.max(
                          0,
                          (activeJob.doneBytes / activeJob.sizeBytes) * 100,
                        ),
                      )}%`,
                    }}
                  />
                </div>

                <p className="rr-ti-muted">
                  {bytes(activeJob.doneBytes)} из{' '}
                  {bytes(activeJob.sizeBytes)}

                  {activeJob.speedBps !== null &&
                  activeJob.speedBps > 0
                    ? ` · ${bytes(activeJob.speedBps)}/с`
                    : ''}
                </p>
              </div>
            )}

            {activeJob &&
              (activeJob.state === 'failed' ||
                activeJob.state === 'canceled') && (
                <div
                  className="rr-alert rr-alert--error"
                  role="alert"
                >
                  {activeJob.error ??
                    (activeJob.state === 'failed'
                      ? 'Не удалось скачать файл.'
                      : 'Загрузка отменена.')}
                </div>
              )}

            {activeJob?.state === 'done' && !activeJob.path && (
              <p className="rr-ti-warning">
                Загрузка завершена, но путь к файлу ещё не получен.
              </p>
            )}

            <div className="rr-ti-actions">
              <button
                type="button"
                className="button small-button"
                onClick={backToFiles}
              >
                Назад
              </button>
            </div>
          </section>
        )}

        {phase === 'fomod' && (
          fomodStep ? (
            <RuFomodStep
              step={fomodStep}
              busy={fomodBusy}
              error={fomodError}
              onNext={(selections) => void fomodNext(selections)}
              onBack={() => void fomodBack()}
              onCancel={fomodCancel}
            />
          ) : (
            <section className="rr-ti-section rr-ti-busy" role="status" aria-live="polite">
              <Loader2 size={23} className="rr-spin" aria-hidden="true" />
              <div>
                <h3>Открываем установщик перевода…</h3>
                <p>Архив с FOMOD: сначала выберите варианты, затем DXMod проверит выбранные файлы.</p>
              </div>
            </section>
          )
        )}

        {phase === 'checking' && (
          <section
            className="rr-ti-section rr-ti-busy"
            role="status"
            aria-live="polite"
          >
            <Loader2
              size={23}
              className="rr-spin"
              aria-hidden="true"
            />

            <div>
              <h3>3. Проверяем перевод…</h3>

              <p>
                Сравниваем плагины с вашей версией мода:
                мастера, набор записей, данные кроме текста.
              </p>
            </div>
          </section>
        )}

        {phase === 'plan' && plan && (
          <section className="rr-ti-section">
            <h3>4. План установки</h3>

            {plan.fomod && !plan.fomodSession ? (
              <>
                <p className="rr-ti-muted">
                  В архиве есть установщик FOMOD.
                  Выберите варианты в обычном установщике DXMod.
                </p>

                {plan.blocked && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {plan.blocked}
                  </div>
                )}

                <div className="rr-ti-actions">
                  <button
                    type="button"
                    className="button small-button"
                    onClick={backToFiles}
                  >
                    Назад
                  </button>

                  <button
                    type="button"
                    className="button primary small-button rr-ti-action"
                    onClick={() => onOpenInstaller(plan.archive)}
                  >
                    Открыть обычную установку
                  </button>
                </div>
              </>
            ) : (
              <>
                {plan.blocked && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {plan.blocked}
                  </div>
                )}

                <label className="rr-ti-name">
                  <span>Имя мода</span>

                  <input
                    type="text"
                    value={name}
                    onChange={(event) => { setError(null); setName(event.target.value); }}
                  />
                </label>

                {replanning && (
                  <p className="rr-ti-muted" role="status">
                    Проверяем имя…
                  </p>
                )}

                {error && (
                  <div className="rr-alert rr-alert--error" role="alert">
                    {error}
                  </div>
                )}

                <p className="rr-ti-placement">
                  Место в списке модов:{' '}
                  <strong>{plan.placement}</strong>
                </p>

                {plan.plugins.length > 0 && (
                  <section className="rr-ti-subsection">
                    <h3>Плагины</h3>

                    <div className="rr-ti-check-list">
                      {plan.plugins.map((check, index) => (
                        <PluginDetails
                          key={`${check.plugin}-${index}`}
                          check={check}
                        />
                      ))}
                    </div>

                    {copyNames.length > 0 && (
                      <label className="rr-ti-checkbox">
                        <input
                          type="checkbox"
                          checked={placeAboveCopies}
                          onChange={(event) =>
                            setPlaceAboveCopies(event.target.checked)
                          }
                        />

                        <span>
                          Поставить перевод выше{' '}
                          {copyNames.length === 1
                            ? `копии «${copyNames[0]}»`
                            : `копий: ${copyNames
                                .map((item) => `«${item}»`)
                                .join(', ')}`}
                        </span>
                      </label>
                    )}
                  </section>
                )}

                {plan.strings.length > 0 && (
                  <section className="rr-ti-subsection">
                    <h3>Русские строки</h3>

                    <div className="rr-ti-check-list">
                      {plan.strings.map((entry, index) => (
                        <div
                          className="rr-ti-check-card"
                          key={`${entry.plugin}-${index}`}
                        >
                          <strong className="rr-break">
                            strings: {entry.plugin}
                          </strong>

                          <p className="rr-ti-muted">
                            Таблиц {number(entry.files)} · строк не хватает{' '}
                            {number(entry.idsMissing)}

                            {entry.pluginLocalized
                              ? ` · используется ID: ${number(entry.idsUsed)}`
                              : ''}
                          </p>

                          {!entry.pluginLocalized && (
                            <p className="rr-ti-muted">
                              Плагин не локализован — таблицы не нужны.
                            </p>
                          )}

                          {!entry.russian && (
                            <p className="rr-ti-warning">
                              Русский текст не обнаружен.
                            </p>
                          )}

                          {entry.identical && (
                            <p className="rr-ti-warning">
                              Таблицы совпадают с теми, что уже в игре.
                            </p>
                          )}
                        </div>
                      ))}
                    </div>
                  </section>
                )}

                {plan.menus.length > 0 && (
                  <section className="rr-ti-subsection">
                    <h3>Меню MCM</h3>

                    <div className="rr-ti-check-list">
                      {plan.menus.map((menu, index) => (
                        <div
                          className="rr-ti-check-card"
                          key={`${menu.file}-${index}`}
                        >
                          <strong className="rr-break">
                            {menu.base}
                          </strong>

                          <p className="rr-ti-muted">
                            Ключей {number(menu.keysTotal)} · нет перевода
                            для {number(menu.keysMissing)}
                          </p>

                          <p className="rr-ti-muted rr-break">
                            Файл: {menu.file}
                          </p>

                          {!menu.encodingOk && (
                            <p className="rr-ti-warning">
                              Не UTF-16 LE с BOM — SKSE пропустит файл.
                            </p>
                          )}

                          {!menu.pluginMatch && (
                            <p className="rr-ti-warning">
                              Нет плагина с таким именем —
                              SKSE может не загрузить.
                            </p>
                          )}

                          {!menu.russian && (
                            <p className="rr-ti-warning">
                              Русский текст не обнаружен.
                            </p>
                          )}

                          {menu.identical && (
                            <p className="rr-ti-warning">
                              Совпадает с русским файлом меню, который уже в игре.
                            </p>
                          )}
                        </div>
                      ))}
                    </div>
                  </section>
                )}

                {plan.otherFiles.count > 0 && (
                  <section className="rr-ti-subsection">
                    <h3>
                      Ещё файлов: {number(plan.otherFiles.count)}
                    </h3>

                    {plan.otherFiles.examples.length > 0 && (
                      <ul className="rr-ti-list rr-ti-muted">
                        {plan.otherFiles.examples.map((example, index) => (
                          <li key={`${index}-${example}`}>
                            {example}
                          </li>
                        ))}
                      </ul>
                    )}
                  </section>
                )}

                {plan.warnings.length > 0 && (
                  <section className="rr-ti-subsection">
                    <h3>Предупреждения</h3>

                    <ul className="rr-ti-list rr-ti-warning">
                      {plan.warnings.map((warning, index) => (
                        <li key={`${index}-${warning}`}>
                          {warning}
                        </li>
                      ))}
                    </ul>
                  </section>
                )}

                {needsConsent && (
                  <section className="rr-ti-subsection rr-ti-consent">
                    <h3>Перед установкой подтвердите</h3>

                    <ul className="rr-ti-list rr-ti-warning">
                      {plan.needsConsent.map((warning, index) => (
                        <li key={`${index}-${warning}`}>
                          {warning}
                        </li>
                      ))}
                    </ul>

                    <label className="rr-ti-checkbox">
                      <input
                        type="checkbox"
                        checked={consent}
                        onChange={(event) =>
                          setConsent(event.target.checked)
                        }
                      />

                      <span>Понимаю и всё равно ставлю</span>
                    </label>
                  </section>
                )}

                {plan.regenAfter.length > 0 && (
                  <p className="rr-ti-regen">
                    После установки пересоберите:{' '}
                    {plan.regenAfter
                      .map((tool) => TOOLS[tool])
                      .join(', ')}
                  </p>
                )}

                <div className="rr-ti-actions rr-ti-actions--footer">
                  <button
                    type="button"
                    className="button small-button"
                    onClick={backToFiles}
                  >
                    Назад
                  </button>

                  <button
                    type="button"
                    className="button primary small-button"
                    disabled={!canInstall}
                    onClick={() => void install()}
                  >
                    Поставить перевод
                  </button>
                </div>
              </>
            )}
          </section>
        )}

        {phase === 'installing' && (
          <section className="rr-ti-section" aria-live="polite">
            <div className="rr-ti-busy" role="status">
              <Loader2
                size={23}
                className={error ? '' : 'rr-spin'}
                aria-hidden="true"
              />

              <div>
                <h3>5. Ставим перевод…</h3>

                <p>
                  {error
                    ? 'Установка не завершилась.'
                    : 'Сохраняем перевод в сборку. Не закрывайте окно.'}
                </p>
              </div>
            </div>

            {error && (
              <>
                <div
                  className="rr-alert rr-alert--error"
                  role="alert"
                >
                  {error}
                </div>

                <button
                  type="button"
                  className="button small-button"
                  onClick={() => {
                    setError(null);
                    setPhase('plan');
                  }}
                >
                  Назад к плану
                </button>
              </>
            )}
          </section>
        )}

        {phase === 'success' && installed && (
          <section
            className="rr-ti-section rr-ti-success"
            role="status"
          >
            <div className="rr-ti-success__heading">
              <CheckCircle2 size={22} aria-hidden="true" />

              <h3>
                Перевод установлен: {installed.modName}
              </h3>
            </div>

            <p>
              {quantity(installed.files, 'файл', 'файла', 'файлов')}{' '}
              установлено.
            </p>

            {installed.placement && (
              <p>
                Расположение: <strong>{installed.placement}</strong>
              </p>
            )}

            {installed.backup && (
              <p>
                Резервная копия списков:{' '}
                <span className="rr-break">{installed.backup}</span>
              </p>
            )}

            <button
              type="button"
              className="button primary small-button"
              onClick={onClose}
            >
              Готово
            </button>
          </section>
        )}
      </div>
    </Modal>
  );
}

export function RuInstalledTranslations(props: {
  translations: RuInstalledTranslation[];
  busy: string | null;
  onRemove(modName: string): Promise<void>;
  onShowMod(name: string): void;
}) {
  const {
    translations,
    busy,
    onRemove,
    onShowMod,
  } = props;

  const [confirming, setConfirming] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  if (translations.length === 0) return null;

  async function remove(modName: string): Promise<void> {
    if (removing !== null || busy === modName) return;

    setRemoving(modName);

    setErrors((previous) => {
      const next = { ...previous };
      delete next[modName];
      return next;
    });

    try {
      await onRemove(modName);

      setConfirming((current) =>
        current === modName ? null : current,
      );
    } catch (cause) {
      setErrors((previous) => ({
        ...previous,
        [modName]: `Не удалось убрать перевод: ${errorText(cause)}`,
      }));
    } finally {
      setRemoving(null);
    }
  }

  return (
    <section
      className="rr-ti-installed"
      aria-label="Переводы, поставленные DXMod"
    >
      <h2>Переводы, поставленные DXMod</h2>

      <div className="rr-ti-installed__list">
        {translations.map((translation) => {
          const isBusy =
            busy === translation.modName ||
            removing === translation.modName;

          const isConfirming = confirming === translation.modName;

          return (
            <article
              className="rr-ti-installed__row"
              key={translation.modName}
            >
              <div className="rr-ti-installed__heading">
                <strong className="rr-break">
                  {translation.modName}
                </strong>

                <span aria-hidden="true">→</span>

                <span className="rr-break">
                  {translation.forMod}
                </span>

                {isBusy && (
                  <Loader2
                    size={16}
                    className="rr-spin"
                    aria-label="Удаляем перевод"
                  />
                )}
              </div>

              <div className="rr-ti-installed__meta">
                {translation.version && (
                  <span>Версия {translation.version}</span>
                )}

                <span>
                  Установлено: {date(translation.installedAt)}
                </span>
              </div>

              <div className="rr-ti-installed__tags">
                {!translation.enabled && (
                  <span className="rr-tag">
                    выключен
                  </span>
                )}

                {translation.stale && (
                  <span className="rr-tag rr-tag--warning">
                    может устареть: оригинал обновился
                  </span>
                )}

                {translation.originalMissing && (
                  <span className="rr-tag rr-tag--warning">
                    оригинал выключен или удалён
                  </span>
                )}
              </div>

              {!isConfirming ? (
                <div className="rr-ti-actions">
                  <button
                    type="button"
                    className="button small-button rr-ti-action"
                    disabled={isBusy}
                    onClick={() => onShowMod(translation.modName)}
                  >
                    Показать в списке модов
                  </button>

                  <button
                    type="button"
                    className="button small-button rr-ti-action"
                    disabled={isBusy}
                    onClick={() =>
                      setConfirming(translation.modName)
                    }
                  >
                    <Trash2 size={14} aria-hidden="true" />
                    Убрать перевод
                  </button>
                </div>
              ) : (
                <div className="rr-ti-installed__confirm">
                  <p>
                    Убрать? Мод уйдёт в dxmod\replaced.
                  </p>

                  <div className="rr-ti-actions">
                    <button
                      type="button"
                      className="button small-button"
                      disabled={isBusy}
                      onClick={() =>
                        void remove(translation.modName)
                      }
                    >
                      Да, убрать
                    </button>

                    <button
                      type="button"
                      className="button small-button"
                      disabled={isBusy}
                      onClick={() => setConfirming(null)}
                    >
                      Отмена
                    </button>
                  </div>
                </div>
              )}

              {errors[translation.modName] && (
                <div
                  className="rr-alert rr-alert--error"
                  role="alert"
                >
                  {errors[translation.modName]}
                </div>
              )}
            </article>
          );
        })}
      </div>
    </section>
  );
}
