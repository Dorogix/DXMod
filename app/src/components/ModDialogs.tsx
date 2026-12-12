import { useEffect, useRef, useState, type ReactNode } from 'react';
import { LoaderCircle } from 'lucide-react';
import { api } from '../api';
import type { ModInfoEdit, ModListExportFormat, TaskInfo } from '../api/contract';
import { formatBytes, plural } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import type { DialogRequest, ModActionKind } from './ModActions';

/** The dialogs of the mod list menu (MO2 parity, part 1; ChatGPT, brief 54, fixes by the lead). */
const PALETTE = [
  { name: 'Фиолетовый', color: '#9878d5' },
  { name: 'Голубой', color: '#64a9dc' },
  { name: 'Бирюзовый', color: '#55b9ae' },
  { name: 'Зелёный', color: '#79ad70' },
  { name: 'Жёлтый', color: '#d6b75e' },
  { name: 'Оранжевый', color: '#d9955c' },
  { name: 'Красный', color: '#d47777' },
  { name: 'Розовый', color: '#ce8db3' },
  { name: 'Серый', color: '#89919b' },
  { name: 'Белый', color: '#d9dce2' },
];

const INVALID_NAME = /[<>:"/\\|?*]/;
const PREVIEW_LINES = 300;

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="ma-field">
      <span className="ma-field-label">{label}</span>
      {children}
      {hint && <small className="ma-hint">{hint}</small>}
    </label>
  );
}

const TITLES: Record<ModActionKind, string> = {
  rename: 'Переименовать мод',
  notes: 'Заметка',
  info: 'Сведения о моде',
  backup: 'Сделать копию',
  restore: 'Вернуть из копии',
  'section-new': 'Новый раздел',
  'section-rename': 'Переименовать раздел',
  'section-color': 'Цвет раздела',
  'mod-color': 'Цвет мода',
  'section-remove': 'Удалить раздел',
  'empty-mod': 'Создать пустой мод',
  export: 'Экспорт списка модов',
};

export function ModDialogs({ request, onClose, onFocus }: {
  request: DialogRequest;
  onClose: () => void;
  onFocus: (id: number) => void;
}) {
  const { kind, row, at = null } = request;
  const { setToast } = useApp();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [name, setName] = useState(kind === 'rename' || kind === 'section-rename' ? row?.displayName ?? '' : '');
  const [comments, setComments] = useState(row?.comments ?? '');
  const [notes, setNotes] = useState(row?.notes ?? '');
  // «Сведения»: meta.ini's own values (getModInfo), not the row's computed ones (uploader, Nexus page link, page id).
  const [version, setVersion] = useState('');
  const [author, setAuthor] = useState('');
  const [url, setUrl] = useState('');
  const [nexusId, setNexusId] = useState('');
  const [infoState, setInfoState] = useState<'loading' | 'ready' | 'failed'>(kind === 'info' ? 'loading' : 'ready');
  const [color, setColor] = useState<string | null>(kind === 'section-new' ? null : row?.color ?? null);
  const [format, setFormat] = useState<ModListExportFormat>('text');
  const [enabledOnly, setEnabledOnly] = useState(false);
  const [fullText, setFullText] = useState('');
  const [previewError, setPreviewError] = useState('');
  const [previewLoading, setPreviewLoading] = useState(false);
  const [task, setTask] = useState<TaskInfo | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const previewRequest = useRef(0);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  useEffect(() => {
    if (kind === 'export') return;
    // After Modal's own first-button focus (its frame is scheduled first, child effects run before this one).
    const frame = requestAnimationFrame(() => {
      inputRef.current?.focus();
      if (kind === 'rename' || kind === 'section-rename') inputRef.current?.select();
    });
    return () => cancelAnimationFrame(frame);
  }, [kind]);

  useEffect(() => {
    if (kind !== 'info' || !row) return;
    let current = true;
    setInfoState('loading');
    api.getModInfo(row.id)
      .then((info) => {
        if (!current) return;
        setVersion(info.version);
        setAuthor(info.author);
        setUrl(info.url);
        setNexusId(info.nexusId == null ? '' : String(info.nexusId));
        setInfoState('ready');
      })
      .catch((reason: unknown) => { if (current) { setError(messageOf(reason)); setInfoState('failed'); } });
    return () => { current = false; };
  }, [kind, row?.id]);

  // The version field takes the focus once the values are there (it is disabled while they load).
  useEffect(() => {
    if (kind === 'info' && infoState === 'ready') inputRef.current?.focus();
  }, [kind, infoState]);

  useEffect(() => {
    if (kind !== 'backup' && kind !== 'restore') return;
    if (!busy) { setTask(null); return; }
    return api.onTasks((tasks) => setTask(tasks.find((item) => item.id === 'mod-backup' && item.outcome === null) ?? null));
  }, [kind, busy]);

  useEffect(() => {
    if (kind !== 'export') return;
    const requestId = ++previewRequest.current;
    setPreviewLoading(true);
    setPreviewError('');
    api.getModListText(format, enabledOnly)
      .then((text) => { if (requestId === previewRequest.current) setFullText(text); })
      .catch((reason: unknown) => { if (requestId === previewRequest.current) { setFullText(''); setPreviewError(messageOf(reason)); } })
      .finally(() => { if (requestId === previewRequest.current) setPreviewLoading(false); });
  }, [kind, format, enabledOnly]);

  /** Runs one write; the dialog stays open with the reason when the core refuses. */
  async function act(action: () => Promise<{ message: string; id?: number | null } | void>, success: string) {
    setBusy(true);
    setError('');
    try {
      const result = (await action()) as { message: string; id?: number | null } | undefined;
      setToast(result?.message || success);
      onClose();
      if (result?.id != null) onFocus(result.id);
    } catch (reason) {
      if (alive.current) setError(messageOf(reason));
      else setToast(messageOf(reason));
    } finally {
      if (alive.current) setBusy(false);
    }
  }

  const close = () => { if (!busy) onClose(); };
  const trimmed = name.trim();
  const nameProblem = !trimmed ? 'Введите название' : INVALID_NAME.test(trimmed) ? 'В названии нельзя использовать символы < > : " / \\ | ? *' : '';
  const invalidUrl = !!url.trim() && !/^https?:\/\/\S+$/i.test(url.trim());
  const invalidNexus = !!nexusId.trim() && !/^[1-9]\d*$/.test(nexusId.trim());
  const where = at == null
    ? 'Встанет в конец списка'
    : row?.isSeparator && kind === 'empty-mod'
      ? `Встанет в начало раздела «${row.displayName}»`
      : row ? `Встанет над «${row.displayName}»` : 'Встанет в конец списка';
  const spinner = <LoaderCircle className="ma-spinner" size={15} aria-hidden="true" />;
  const errorBox = error ? <div className="ma-error" role="alert">{error}</div> : null;
  const actions = (main: ReactNode, onMain: (() => void) | null, disabled = false, danger = false) => (
    <>
    {errorBox}
    <div className="ma-dialog-actions">
      <button type="button" className="button small-button" disabled={busy} onClick={close}>Отмена</button>
      <button type={onMain ? 'button' : 'submit'} className={`button small-button ${danger ? 'ma-danger-button' : 'primary'}`} disabled={busy || disabled}
        onClick={onMain ?? undefined}>
        {busy && spinner}{main}
      </button>
    </div>
    </>
  );
  const nameField = (label: string) => (
    <>
      <Field label={label}>
        <input ref={inputRef} className="ma-input" value={name} maxLength={120} disabled={busy} aria-invalid={!!name && !!nameProblem}
          aria-describedby={!!name && nameProblem ? 'ma-name-problem' : undefined} onChange={(event) => setName(event.currentTarget.value)} />
      </Field>
      {!!name && nameProblem && <div className="ma-validation" id="ma-name-problem">{nameProblem}</div>}
    </>
  );
  const colorPicker = (
    <>
      <div className="ma-color-grid" role="group" aria-label="Цвет">
        {PALETTE.map((item) => (
          <button type="button" key={item.color} className={`ma-color-swatch${color === item.color ? ' ma-color-swatch--selected' : ''}`}
            style={{ background: item.color }} title={item.name} aria-label={item.name} aria-pressed={color === item.color} disabled={busy}
            onClick={() => setColor(item.color)} />
        ))}
      </div>
      <div className="ma-color-options">
        <label className="ma-custom-color">
          <span>Свой…</span>
          <input type="color" value={color ?? '#9878d5'} disabled={busy} aria-label="Свой цвет" onChange={(event) => setColor(event.currentTarget.value)} />
        </label>
        <button type="button" className={`ma-color-none${color === null ? ' ma-color-none--selected' : ''}`} disabled={busy} aria-pressed={color === null}
          onClick={() => setColor(null)}>
          Без цвета
        </button>
      </div>
      <div className="ma-color-preview">
        <span className="ma-color-preview__bar" style={{ background: color ?? 'var(--line)' }} />
        <span>{kind === 'section-new' ? trimmed || 'Новый раздел' : row?.displayName}</span>
      </div>
    </>
  );

  let body: ReactNode = null;
  switch (kind) {
    case 'rename':
    case 'section-rename':
      body = (
        <form className="ma-dialog-form" onSubmit={(event) => {
          event.preventDefault();
          if (!row || nameProblem || busy) return;
          void act(() => (row.isSeparator ? api.renameSeparator(row.id, trimmed) : api.renameMod(row.id, trimmed)), 'Название изменено');
        }}>
          {nameField('Название')}
          {kind === 'rename' && <p className="ma-description">Папка мода переименуется; во всех профилях мод останется на своём месте.</p>}
          <p className="ma-description">
            Откат в «Машине времени» вернёт {kind === 'rename' ? 'место и вкл/выкл' : 'место раздела'}, но не имя — старое имя возвращается обратным переименованием.
          </p>
          {actions('Переименовать', null, !!nameProblem || trimmed === row?.displayName)}
        </form>
      );
      break;
    case 'section-new':
      body = (
        <form className="ma-dialog-form" onSubmit={(event) => {
          event.preventDefault();
          if (nameProblem || busy) return;
          void act(() => api.createSeparator(trimmed, at, color), 'Раздел создан');
        }}>
          {nameField('Название раздела')}
          <div className="ma-location">{where}</div>
          <div className="ma-field">
            <span className="ma-field-label">Цвет (необязательно)</span>
            {colorPicker}
          </div>
          {actions('Создать раздел', null, !!nameProblem)}
        </form>
      );
      break;
    case 'section-color':
      body = (
        <div className="ma-dialog-form">
          {colorPicker}
          {actions('Применить', () => { if (row) void act(() => api.setSeparatorColor(row.id, color), color ? 'Цвет раздела изменён' : 'Цвет раздела сброшен'); },
            color === (row?.color ?? null))}
        </div>
      );
      break;
    case 'mod-color': {
      const ids = request.ids ?? (row ? [row.id] : []);
      const many = ids.length > 1;
      body = (
        <div className="ma-dialog-form">
          {many && <div className="ma-location">Для всех выбранных модов: {ids.length}</div>}
          {colorPicker}
          {actions('Применить', () => {
            void act(() => api.setModColor(ids, color), color
              ? (many ? `Цвет изменён у ${ids.length} модов` : 'Цвет мода изменён')
              : (many ? `Цвет сброшен у ${ids.length} модов` : 'Цвет мода сброшен'));
          }, !many && color === (row?.color ?? null))}
        </div>
      );
      break;
    }
    case 'notes':
      body = (
        <form className="ma-dialog-form" onSubmit={(event) => {
          event.preventDefault();
          if (row && !busy) void act(() => api.setModNotes(row.id, comments, notes), 'Заметка сохранена');
        }}>
          <Field label="Коротко — видно в списке">
            <input ref={inputRef} className="ma-input" maxLength={200} value={comments} disabled={busy} onChange={(event) => setComments(event.currentTarget.value)} />
            <span className="ma-counter">{comments.length} / 200</span>
          </Field>
          <Field label="Подробно">
            <textarea className="ma-textarea" rows={7} maxLength={20000} value={notes} disabled={busy} onChange={(event) => setNotes(event.currentTarget.value)} />
            <span className="ma-counter">{notes.length.toLocaleString('ru-RU')} / 20 000</span>
          </Field>
          <p className="ma-description">Заметки с оформлением из MO2 сохранятся обычным текстом.</p>
          {actions('Сохранить', null)}
        </form>
      );
      break;
    case 'info': {
      const locked = busy || infoState !== 'ready';
      body = (
        <form className="ma-dialog-form" onSubmit={(event) => {
          event.preventDefault();
          if (!row || invalidUrl || invalidNexus || locked) return;
          const info: ModInfoEdit = { version: version.trim(), author: author.trim(), url: url.trim(), nexusId: nexusId.trim() ? Number(nexusId.trim()) : null };
          void act(() => api.setModInfo(row.id, info), 'Сведения сохранены');
        }}>
          {infoState === 'loading' && <div className="ma-hint" role="status">{spinner}Читаю сведения мода…</div>}
          <Field label="Версия">
            <input ref={inputRef} className="ma-input" value={version} maxLength={64} disabled={locked} onChange={(event) => setVersion(event.currentTarget.value)} />
          </Field>
          <Field label="Автор">
            <input className="ma-input" value={author} maxLength={120} disabled={locked} onChange={(event) => setAuthor(event.currentTarget.value)} />
          </Field>
          <Field label="Ссылка" hint="Своя ссылка мода. Пусто — в списке будет страница мода на Nexus">
            <input className="ma-input" type="url" value={url} disabled={locked} placeholder="https://…" onChange={(event) => setUrl(event.currentTarget.value)} />
            {invalidUrl && <span className="ma-validation">Нужна ссылка, начинающаяся с http:// или https://</span>}
          </Field>
          <Field label="Номер на Nexus" hint="По номеру на Nexus DXMod проверяет обновления">
            <input className="ma-input" inputMode="numeric" value={nexusId} disabled={locked} onChange={(event) => setNexusId(event.currentTarget.value)} />
            {invalidNexus && <span className="ma-validation">Только цифры, больше нуля</span>}
          </Field>
          {actions('Сохранить', null, invalidUrl || invalidNexus || infoState !== 'ready')}
        </form>
      );
      break;
    }
    case 'empty-mod':
      body = (
        <form className="ma-dialog-form" onSubmit={(event) => {
          event.preventDefault();
          if (nameProblem || busy) return;
          void act(() => api.createEmptyMod(trimmed, at), 'Пустой мод создан');
        }}>
          {nameField('Имя мода')}
          <div className="ma-location">{where}</div>
          <p className="ma-description">Пустая папка-мод — для своих правок и того, что пишут программы (BodySlide, Nemesis…). Сразу включён.</p>
          {actions('Создать мод', null, !!nameProblem)}
        </form>
      );
      break;
    case 'backup':
      body = (
        <div className="ma-dialog-form">
          <p className="ma-description">
            Сделать копию «{row?.displayName}»? Займёт ещё{' '}
            {row?.sizeBytes != null ? <strong>{formatBytes(row.sizeBytes)}</strong> : 'столько же, сколько сам мод'}. Копия встанет в конец списка выключенной — так MO2 хранит копии модов.
          </p>
          {busy && (
            <>
              <div className={`ma-progress${task?.progress == null ? ' ma-progress--indeterminate' : ''}`} role="progressbar" aria-label="Копирование мода"
                aria-valuenow={task?.progress == null ? undefined : Math.round(task.progress * 100)} aria-valuemin={0} aria-valuemax={100}>
                <div className="ma-progress__value" style={{ width: task?.progress == null ? undefined : `${task.progress * 100}%` }} />
              </div>
              <div className="ma-hint">{task?.detail || task?.title || 'Копирую файлы…'}</div>
            </>
          )}
          {actions('Сделать копию', () => { if (row) void act(() => api.backupMod(row.id), 'Копия создана'); })}
        </div>
      );
      break;
    case 'restore':
      body = (
        <div className="ma-dialog-form">
          {request.originalExists === false ? (
            <p className="ma-description">
              Мода «{row?.backupOf}» в списке уже нет. Вернуть его из копии «{row?.displayName}»? Он встанет в конец списка (перед копиями)
              выключенным. Копия останется.
            </p>
          ) : (
            <p className="ma-description">
              Вернуть «{row?.backupOf}» из копии «{row?.displayName}»? Нынешняя папка мода переедет в <code>dxmod\replaced</code> (вернуть можно
              в «Машине времени»), на её место встанет копия. Копия останется.
            </p>
          )}
          {busy && <div className="ma-progress ma-progress--indeterminate" role="progressbar" aria-label="Возврат из копии"><div className="ma-progress__value" /></div>}
          {actions('Вернуть из копии', () => { if (row) void act(() => api.restoreModBackup(row.id), 'Мод возвращён из копии'); })}
        </div>
      );
      break;
    case 'section-remove':
      body = (
        <div className="ma-dialog-form">
          <p className="ma-description">
            Удалить раздел «{row?.displayName}»? Моды раздела останутся на месте и перейдут в раздел выше. Папка разделителя переедет
            в <code>dxmod\replaced</code>, вернуть можно в «Машине времени».
          </p>
          {actions('Удалить раздел', () => { if (row) void act(() => api.removeSeparator(row.id), 'Раздел удалён'); }, false, true)}
        </div>
      );
      break;
    case 'export': {
      const lines = fullText ? fullText.replace(/^﻿/, '').replace(/\r?\n$/, '').split(/\r?\n/) : [];
      const remaining = Math.max(0, lines.length - PREVIEW_LINES);
      const save = async () => {
        setBusy(true);
        setError('');
        try {
          const saved = await api.saveModList(format, enabledOnly);
          if (saved) { setToast(`Сохранено: ${saved}`); onClose(); }
        } catch (reason) {
          if (alive.current) setError(messageOf(reason));
        } finally {
          if (alive.current) setBusy(false);
        }
      };
      body = (
        <div className="ma-dialog-form">
          <div className="ma-export-options" role="radiogroup" aria-label="Формат">
            {(['text', 'csv'] as const).map((value) => (
              <label key={value} className={`ma-format-option${format === value ? ' ma-format-option--active' : ''}`}>
                <input type="radio" name="ma-export-format" value={value} checked={format === value} disabled={busy} onChange={() => setFormat(value)} />
                <span>{value === 'text' ? <><strong>Текст</strong><small>Для форума или друга</small></> : <><strong>Таблица CSV</strong><small>Для Excel</small></>}</span>
              </label>
            ))}
          </div>
          <label className="ma-check">
            <input type="checkbox" checked={enabledOnly} disabled={busy} onChange={(event) => setEnabledOnly(event.currentTarget.checked)} />
            Только включённые
          </label>
          <div className="ma-preview-heading">
            <strong>Предпросмотр</strong>
            {!previewLoading && !previewError && lines.length > 0 && (
              <span>{lines.length.toLocaleString('ru-RU')} {plural(lines.length, 'строка', 'строки', 'строк')}</span>
            )}
          </div>
          <textarea className="ma-textarea ma-export-preview" readOnly aria-label="Предпросмотр списка"
            value={previewLoading ? 'Готовлю список…' : lines.slice(0, PREVIEW_LINES).join('\n')} />
          {remaining > 0 && !previewLoading && <div className="ma-hint">и ещё {remaining.toLocaleString('ru-RU')} {plural(remaining, 'строка', 'строки', 'строк')} — целиком в копии и в файле</div>}
          {previewError && <div className="ma-error" role="alert">{previewError}</div>}
          {errorBox}
          <div className="ma-dialog-actions">
            <button type="button" className="button small-button" disabled={busy} onClick={close}>Закрыть</button>
            <button type="button" className="button small-button" disabled={busy || previewLoading || !fullText}
              onClick={() => {
                void navigator.clipboard.writeText(fullText.replace(/^﻿/, ''))
                  .then(() => setToast('Список скопирован'))
                  .catch((reason: unknown) => setError(`Не удалось скопировать: ${messageOf(reason)}`));
              }}>
              Скопировать
            </button>
            <button type="button" className="button small-button primary" disabled={busy || previewLoading || !!previewError} onClick={() => void save()}>
              {busy && spinner}Сохранить файл…
            </button>
          </div>
        </div>
      );
      break;
    }
  }

  return (
    <Modal title={TITLES[kind]} subtitle={row ? row.displayName : 'СПИСОК МОДОВ'} wide={kind === 'export'} onClose={close}>
      <div className="ma-dialog" aria-busy={busy}>
        {body}
      </div>
    </Modal>
  );
}
