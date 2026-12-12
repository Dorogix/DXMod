import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { BookOpen, X } from 'lucide-react';
import type {
  ReadmeCategory,
  ReadmeDoc,
  ReadmeItem,
} from '../../api/contract';

const KIND_LABEL: Record<ReadmeDoc['kind'], string> = {
  readme: 'README',
  licence: 'Лицензия',
  changelog: 'Изменения',
  'fomod-info': 'Описание FOMOD',
};

const CATEGORY_LABEL: Record<ReadmeCategory, string> = {
  requirements: 'Требования',
  optional: 'По желанию',
  conflicts: 'Конфликты',
  install: 'Установка',
  start: 'Как начать',
  uninstall: 'Перед удалением',
  update: 'Обновление',
  'load-order': 'Порядок загрузки',
  rebuild: 'Пересборка',
  faq: 'Вопросы',
  other: 'Другое',
};

type MatchTone = 'good' | 'warning' | 'critical' | 'muted';

function matchLabel(
  category: ReadmeCategory,
  match: ReadmeItem['match'],
): { text: string; tone: MatchTone } {
  switch (match.status) {
    case 'ok':
      return { text: 'есть ✓', tone: 'good' };
    case 'disabled':
      return { text: 'выключен', tone: 'warning' };
    case 'unknown':
      return { text: 'не понял', tone: 'muted' };
    case 'missing':
      if (category === 'conflicts') {
        return { text: 'нет в сборке ✓', tone: 'good' };
      }
      if (category === 'requirements') {
        return { text: 'нет', tone: 'critical' };
      }
      return { text: 'нет', tone: 'muted' };
  }
}

export function ReadmeDrawer(props: {
  docs: ReadmeDoc[];
  open: boolean;
  target: { doc: string; line: number } | null;
  onClose(): void;
}) {
  const { docs, open, target, onClose } = props;
  const headingId = useId();
  const tabPanelId = useId();
  const tabIdPrefix = useId();
  const dialogRef = useRef<HTMLElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const textRef = useRef<HTMLDivElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const [activePath, setActivePath] = useState<string | null>(null);
  const [markedLine, setMarkedLine] = useState<{ doc: string; line: number } | null>(null);
  const firstPath = docs[0]?.path ?? null;

  const activeDoc = docs.find((doc) => doc.path === activePath) ?? docs[0] ?? null;
  const lines = useMemo(
    () => (activeDoc?.text == null ? [] : activeDoc.text.split(/\r\n|\n|\r/)),
    [activeDoc?.text],
  );

  useEffect(() => {
    if (!open) return;
    setActivePath(target?.doc ?? firstPath);
    setMarkedLine(target ? { doc: target.doc, line: target.line } : null);
  }, [open, target?.doc, target?.line, firstPath]);

  useEffect(() => {
    if (!open) return;
    previousFocus.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    headingRef.current?.focus();
    return () => {
      previousFocus.current?.focus();
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key !== 'Tab' || !dialogRef.current) return;

      const focusable = Array.from(
        dialogRef.current.querySelectorAll<HTMLElement>(
          'button:not(:disabled), a[href], input:not(:disabled), [tabindex]:not([tabindex="-1"])',
        ),
      ).filter((element) => element.getClientRects().length > 0 && element.tabIndex >= 0);

      if (focusable.length === 0) {
        event.preventDefault();
        headingRef.current?.focus();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      const focused = document.activeElement;
      if (event.shiftKey && (focused === first || focused === headingRef.current)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && focused === last) {
        event.preventDefault();
        first.focus();
      }
    };

    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    if (!open || !activeDoc || !textRef.current) return;
    const line = markedLine?.doc === activeDoc.path ? markedLine.line : null;
    const node =
      line != null && activeDoc.text !== null
        ? textRef.current.querySelector<HTMLElement>(`[data-ih-line="${line}"]`)
        : null;
    if (node) {
      node.scrollIntoView({ block: 'center', behavior: 'auto' });
    } else {
      textRef.current.scrollTop = 0;
    }
  }, [open, activeDoc?.path, activeDoc?.text, markedLine?.doc, markedLine?.line]);

  if (!open) return null;

  const jumpToLine = (doc: string, line: number) => {
    setMarkedLine({ doc, line });
    const row = textRef.current?.querySelector<HTMLElement>(`[data-ih-line="${line}"]`);
    row?.scrollIntoView({ block: 'center', behavior: 'auto' });
  };

  return (
    <div className="ih-root ih-drawer-layer">
      <div className="ih-drawer-backdrop" aria-hidden="true" onClick={onClose} />
      <section
        className="ih-drawer"
        role="dialog"
        aria-modal="true"
        aria-labelledby={headingId}
        ref={dialogRef}
      >
        <header className="ih-drawer__header">
          <div className="ih-drawer__heading">
            <BookOpen size={20} aria-hidden="true" />
            <h2 id={headingId} ref={headingRef} tabIndex={-1}>
              Документы мода
            </h2>
          </div>
          <button
            type="button"
            className="icon-button ih-drawer__close"
            onClick={onClose}
            aria-label="Закрыть документы"
          >
            <X size={20} aria-hidden="true" />
          </button>
        </header>

        {docs.length > 0 ? (
          <>
            <div className="ih-readme-tabs" role="tablist" aria-label="Документы">
              {docs.map((doc, index) => (
                <button
                  type="button"
                  role="tab"
                  id={`${tabIdPrefix}-${index}`}
                  aria-controls={tabPanelId}
                  tabIndex={activeDoc?.path === doc.path ? 0 : -1}
                  key={doc.path}
                  className={`ih-readme-tab${activeDoc?.path === doc.path ? ' ih-readme-tab--active' : ''}`}
                  aria-selected={activeDoc?.path === doc.path}
                  onClick={() => {
                    setActivePath(doc.path);
                    setMarkedLine(null);
                  }}
                  onKeyDown={(event) => {
                    let next = index;
                    if (event.key === 'ArrowRight') next = (index + 1) % docs.length;
                    else if (event.key === 'ArrowLeft') next = (index - 1 + docs.length) % docs.length;
                    else if (event.key === 'Home') next = 0;
                    else if (event.key === 'End') next = docs.length - 1;
                    else return;
                    event.preventDefault();
                    setActivePath(docs[next].path);
                    setMarkedLine(null);
                    event.currentTarget.parentElement
                      ?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next]
                      ?.focus();
                  }}
                >
                  <span className="ih-readme-tab__name">{doc.path.split(/[\\/]/).pop() || doc.path}</span>
                  <span className="ih-readme-tab__kind">{KIND_LABEL[doc.kind]}</span>
                </button>
              ))}
            </div>

            {activeDoc && (
              <div className="ih-drawer__content">
                <nav className="ih-toc" aria-label="Оглавление документа">
                  <div className="ih-toc__heading">Оглавление</div>
                  {activeDoc.sections.length === 0 ? (
                    <p className="ih-toc__empty">Разделы не найдены</p>
                  ) : (
                    activeDoc.sections.map((section, index) => (
                      <div className="ih-toc__section" key={`${section.category}-${section.line}-${index}`}>
                        <button
                          type="button"
                          className="ih-toc__jump"
                          onClick={() => jumpToLine(activeDoc.path, section.line)}
                        >
                          <span className="ih-toc__category">{CATEGORY_LABEL[section.category]}</span>
                          <span className="ih-toc__title">
                            {section.heading ?? CATEGORY_LABEL[section.category]}
                          </span>
                          <span className="ih-toc__line">строка {section.line}</span>
                        </button>
                        {section.items.length > 0 && (
                          <ul className="ih-toc__items">
                            {section.items.map((item, itemIndex) => {
                              const status = matchLabel(section.category, item.match);
                              return (
                                <li key={`${itemIndex}-${item.text}`}>
                                  <span className="ih-toc__item-text">{item.text}</span>
                                  <span className={`ih-status ih-status--${status.tone}`}>
                                    {status.text}
                                  </span>
                                  {item.match.status === 'ok' && item.match.mod && (
                                    <small className="ih-toc__matched-mod">{item.match.mod}</small>
                                  )}
                                </li>
                              );
                            })}
                          </ul>
                        )}
                      </div>
                    ))
                  )}
                </nav>

                <div
                  className="ih-document"
                  ref={textRef}
                  role="tabpanel"
                  id={tabPanelId}
                  aria-labelledby={`${tabIdPrefix}-${docs.findIndex((doc) => doc.path === activeDoc.path)}`}
                >
                  {activeDoc.text === null ? (
                    <p className="ih-document__pdf">
                      Это PDF — DXMod не читает его текст. Откройте файл целиком.
                    </p>
                  ) : (
                    <div className="ih-document__lines" aria-label={`Текст документа ${activeDoc.path}`}>
                      {lines.map((line, index) => {
                        const number = index + 1;
                        const highlighted =
                          markedLine?.doc === activeDoc.path && markedLine.line === number;
                        return (
                          <div
                            className={`ih-document-line${highlighted ? ' ih-document-line--target' : ''}`}
                            data-ih-line={number}
                            key={number}
                          >
                            <span className="ih-document-line__number" aria-hidden="true">
                              {number}
                            </span>
                            <code className="ih-document-line__text">{line}</code>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </div>
            )}
          </>
        ) : (
          <p className="ih-drawer__empty">Нет документов для просмотра.</p>
        )}
      </section>
    </div>
  );
}
