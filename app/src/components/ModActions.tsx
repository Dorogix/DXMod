import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { Bell, Copy, EyeOff, MessageSquare, ThumbsUp } from 'lucide-react';
import { api } from '../api';
import type { ModRow, NexusMarkAction, NexusMarkResult } from '../api/contract';
import { useApp } from '../state/store';
import { ModDialogs } from './ModDialogs';
import { CategoryDialog } from './CategoryDialog';
import { HiddenFilesDialog } from './HiddenFilesDialog';
import { OverwriteDialog } from './OverwriteDialog';
import { ModPluginsDialog } from './ModPluginsDialog';
import { Modal } from './Dialogs';
import '../ModActions.css';

/**
 * MO2 parity, part 1 (the owner's «Да, часть 1», 30.11.2026): the right-click menu of the mod list, its dialogs
 * (ModDialogs.tsx) and the «Ещё ▾» menu over the list. Written by ChatGPT (brief 54), fixes by the lead.
 */
export type ModActionKind =
  | 'rename' | 'notes' | 'info' | 'backup' | 'restore'
  | 'section-new' | 'section-rename' | 'section-color'
  | 'section-remove' | 'empty-mod' | 'export' | 'mod-color';

export type DialogRequest = {
  kind: ModActionKind;
  row?: ModRow;
  at?: number | null;
  originalExists?: boolean;   // «restore»: the copy's original is still in the list
  ids?: number[];             // «mod-color» (part 3): every selected mod
};

type MenuItem = {
  label?: string;
  run?: () => void;
  disabled?: boolean;
  title?: string;
  divider?: boolean;
};

type Point = { x: number; y: number };

/** The app zooms `.dx-app` by --ui-scale; a portal into <body> is outside it and zooms itself (as Dropdown does). */
function zoomValue(): number {
  return parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--ui-scale')) || 1;
}

function pointAt(x: number, y: number): Point {
  const zoom = zoomValue();
  return { x: x / zoom, y: y / zoom };
}

/** Foreign rows come from the core as «DLC: X», «Creation Club: X», «Unmanaged: X»: no folder of their own. */
export function isForeign(mod: ModRow): boolean {
  return !mod.isSeparator && /^(DLC|Creation Club|Unmanaged): /.test(mod.name);
}

function PopupMenu({ items, position, onClose, label = 'Действия', anchor }: {
  items: MenuItem[];
  position: Point;
  onClose: () => void;
  label?: string;
  /** The button that opened the menu: a press on it toggles instead of closing and reopening. */
  anchor?: RefObject<HTMLElement | null>;
}) {
  const menuRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [active, setActive] = useState(0);
  const [pos, setPos] = useState(position);
  const [zoom] = useState(zoomValue);
  const enabled = items.map((item, index) => (!item.divider && !item.disabled ? index : -1)).filter((index) => index >= 0);
  const firstEnabled = enabled[0];

  useLayoutEffect(() => {
    if (firstEnabled !== undefined) {
      setActive(firstEnabled);
      itemRefs.current[firstEnabled]?.focus();
    }
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const maxX = Math.max(6, (window.innerWidth - rect.width - 6) / zoom);
    const maxY = Math.max(6, (window.innerHeight - rect.height - 6) / zoom);
    setPos({ x: Math.max(6, Math.min(position.x, maxX)), y: Math.max(6, Math.min(position.y, maxY)) });
  }, [position.x, position.y, firstEnabled, zoom]);

  // Focus goes back where it was (the row or the «Ещё» button) when the menu closes.
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    return () => {
      const now = document.activeElement;
      if (previous && (!now || now === document.body || menuRef.current?.contains(now))) previous.focus?.();
    };
  }, []);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target) || anchor?.current?.contains(target)) return;
      onClose();
    };
    const close = () => onClose();
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('scroll', close, true);
    window.addEventListener('resize', close);
    window.addEventListener('blur', close);
    return () => {
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
      window.removeEventListener('blur', close);
    };
  }, [onClose, anchor]);

  const focusAt = (index: number | undefined) => {
    if (index === undefined) return;
    setActive(index);
    itemRefs.current[index]?.focus();
  };
  const step = (direction: number) => {
    if (!enabled.length) return;
    const at = enabled.indexOf(active);
    focusAt(enabled[(at + direction + enabled.length) % enabled.length]);
  };
  const choose = (index: number) => {
    const item = items[index];
    if (!item || item.disabled || item.divider) return;
    onClose();
    item.run?.();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onClose(); }
    else if (event.key === 'ArrowDown') { event.preventDefault(); step(1); }
    else if (event.key === 'ArrowUp') { event.preventDefault(); step(-1); }
    else if (event.key === 'Home') { event.preventDefault(); focusAt(enabled[0]); }
    else if (event.key === 'End') { event.preventDefault(); focusAt(enabled[enabled.length - 1]); }
    else if (event.key === 'Tab') { event.preventDefault(); onClose(); }
    else if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); choose(active); }
  };

  return createPortal(
    <div ref={menuRef} className="ma-menu" role="menu" aria-label={label} style={{ left: pos.x, top: pos.y, zoom }} onKeyDown={onKeyDown}
      onContextMenu={(event) => event.preventDefault()}>
      {items.map((item, index) => item.divider
        ? <div className="ma-menu-divider" role="separator" key={`d-${index}`} />
        : (
          <button ref={(node) => { itemRefs.current[index] = node; }} type="button" role="menuitem" className="ma-menu-item"
            key={`${item.label}-${index}`} disabled={item.disabled} title={item.title} tabIndex={active === index ? 0 : -1}
            onFocus={() => setActive(index)} onClick={() => choose(index)}>
            {item.label}
          </button>
        ))}
    </div>,
    document.body,
  );
}

export function useModActions(o: {
  mods: ModRow[];
  onFocus: (id: number) => void;
  onRemove: (ids: number[]) => void;
  onOpenFolder: (id: number) => void;
  /** The list's selection: «Категории…» on a selected row acts on every selected mod (MO2 does the same). */
  selected?: Set<number>;
}): {
  openMenu: (row: ModRow, e: MouseEvent | KeyboardEvent) => void;
  start: (kind: ModActionKind, row?: ModRow) => void;
  openOverwrite: () => void;
  syncNexus: () => void;
  element: ReactNode;
} {
  const { setToast } = useApp();
  const [menu, setMenu] = useState<{ items: MenuItem[]; position: Point; label: string } | null>(null);
  const [dialog, setDialog] = useState<DialogRequest | null>(null);
  // MO2 parity part 2: the windows of their own (categories, hidden files, Overwrite).
  const [more, setMore] = useState<{ kind: 'categories'; ids: number[] } | { kind: 'hidden'; row: ModRow } | { kind: 'plugins'; row: ModRow } | { kind: 'overwrite' } | null>(null);
  // MO2 parity part 3: the answer of Nexus when something did not go (reasons per mod); a clean answer is a toast.
  const [nexusResult, setNexusResult] = useState<NexusMarkResult | null>(null);
  const [nexusBusy, setNexusBusy] = useState(false);
  const lastPriority = o.mods.length ? Math.max(...o.mods.map((mod) => mod.priority)) : -1;

  /** The rows an action on `row` takes: the whole selection when `row` is in a selection of several (MO2 does the same). */
  const groupOf = (row: ModRow) => {
    const group = o.selected && o.selected.size > 1 && o.selected.has(row.id)
      ? o.mods.filter((mod) => o.selected!.has(mod.id) && !mod.isSeparator && !mod.backupOf && !isForeign(mod)).map((mod) => mod.id)
      : [row.id];
    return group.length ? group : [row.id];
  };

  const runNexus = (call: () => Promise<NexusMarkResult>) => {
    setMenu(null);
    if (nexusBusy) return;
    setNexusBusy(true);
    void call()
      .then((result) => { if (result.failed.length) setNexusResult(result); else setToast(result.message); })
      .catch((error: unknown) => setToast(error instanceof Error ? error.message : String(error)))
      .finally(() => setNexusBusy(false));
  };
  const mark = (row: ModRow, action: NexusMarkAction) => runNexus(() => api.setNexusMark(groupOf(row), action));
  const syncNexus = () => runNexus(() => api.syncNexusMarks());

  const start = (kind: ModActionKind, row?: ModRow, ids?: number[]) => {
    let at: number | null = null;
    // «выше» = in front of the row; «в разделе» = right under the separator (null past the end of the list).
    if (row && kind === 'section-new') at = row.priority;
    else if (row && kind === 'empty-mod') {
      at = row.priority + (row.isSeparator ? 1 : 0);
      if (at > lastPriority) at = null;
    }
    // «Вернуть из копии» says something else when the original is no longer in the list.
    const originalExists = kind === 'restore' && row?.backupOf
      ? o.mods.some((mod) => !mod.isSeparator && !mod.backupOf && mod.name.toLowerCase() === row.backupOf!.toLowerCase())
      : undefined;
    setMenu(null);
    setDialog({ kind, row, at, originalExists, ids });
  };

  const openMenu = (row: ModRow, event: MouseEvent | KeyboardEvent) => {
    event.preventDefault();
    event.stopPropagation();
    const fromMouse = event.type === 'contextmenu' && 'clientX' in event && (event.clientX !== 0 || event.clientY !== 0);
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const point = fromMouse ? pointAt((event as MouseEvent).clientX, (event as MouseEvent).clientY) : pointAt(rect.left + 24, rect.bottom);
    const foreign = isForeign(row);
    const noFolder = 'У этой строки нет своей папки';
    const items: MenuItem[] = [];
    const add = (label: string, run: () => void, disabled = false, title?: string) => { items.push({ label, run, disabled, title }); };
    const divider = () => { items.push({ divider: true }); };

    if (row.isSeparator) {
      add('Переименовать раздел…', () => start('section-rename', row));
      add('Цвет раздела…', () => start('section-color', row));
      add('Заметка…', () => start('notes', row));
      divider();
      add('Создать раздел выше…', () => start('section-new', row));
      add('Создать пустой мод в разделе…', () => start('empty-mod', row));
      divider();
      add('Удалить раздел…', () => start('section-remove', row));
    } else if (row.backupOf) {
      // A copy (MO2 backup): MO2 offers only «Restore» / «Remove» for it; it can't be renamed into a regular mod.
      add('Вернуть из копии…', () => start('restore', row));
      add('Переименовать…', () => undefined, true, 'Это копия мода — её можно вернуть или удалить, но не переименовать');
      divider();
      add('Открыть папку', () => o.onOpenFolder(row.id));
      add('Удалить…', () => o.onRemove([row.id]));
    } else {
      add('Переименовать…', () => start('rename', row), foreign, foreign ? noFolder : undefined);
      add('Заметка…', () => start('notes', row), foreign, foreign ? noFolder : undefined);
      add('Сведения…', () => start('info', row), foreign, foreign ? noFolder : undefined);
      add('Категории…', () => { setMenu(null); setMore({ kind: 'categories', ids: groupOf(row) }); }, foreign, foreign ? noFolder : undefined);
      add('Скрытые файлы…', () => { setMenu(null); setMore({ kind: 'hidden', row }); }, foreign, foreign ? noFolder : undefined);
      add('Плагины мода…', () => { setMenu(null); setMore({ kind: 'plugins', row }); }, foreign, foreign ? noFolder : undefined);
      add('Цвет…', () => start('mod-color', row, groupOf(row)), foreign, foreign ? noFolder : undefined);
      // MO2 parity part 3: Nexus marks, only for a mod with a Nexus number; the request goes on this click only.
      if (row.nexusId && !foreign) {
        divider();
        const busyTitle = nexusBusy ? 'Nexus ещё отвечает на прошлый запрос' : undefined;
        if (row.endorsed === 'yes') add('Убрать одобрение на Nexus', () => mark(row, 'unendorse'), nexusBusy, busyTitle);
        else add('Одобрить на Nexus', () => mark(row, 'endorse'), nexusBusy, busyTitle);
        if (row.endorsed !== 'yes' && row.endorsed !== 'never') add('Не буду одобрять', () => mark(row, 'never'), nexusBusy, busyTitle);
        if (row.tracked) add('Перестать отслеживать на Nexus', () => mark(row, 'untrack'), nexusBusy, busyTitle);
        else add('Отслеживать на Nexus', () => mark(row, 'track'), nexusBusy, busyTitle);
      }
      if (row.newestVersion) {
        const ignored = row.updateIgnored;
        add(ignored ? 'Снова показывать обновление' : 'Игнорировать обновление', () => {
          void api.setUpdateIgnored([row.id], !ignored)
            .then(() => setToast(ignored ? `Обновление «${row.displayName}» снова показывается` : `Обновление «${row.displayName}» скрыто`))
            .catch((error: unknown) => setToast(error instanceof Error ? error.message : String(error)));
        });
      }
      divider();
      add('Сделать копию…', () => start('backup', row), foreign, foreign ? noFolder : undefined);
      divider();
      add('Создать раздел выше…', () => start('section-new', row));
      add('Создать пустой мод выше…', () => start('empty-mod', row));
      divider();
      add('Открыть папку', () => o.onOpenFolder(row.id), foreign, foreign ? noFolder : undefined);
      add('Удалить…', () => o.onRemove([row.id]), foreign, foreign ? noFolder : undefined);
    }
    setMenu({ items, position: point, label: row.isSeparator ? `Раздел «${row.displayName}»` : `Мод «${row.displayName}»` });
  };

  const closeMenu = useCallback(() => setMenu(null), []);
  const closeDialog = useCallback(() => setDialog(null), []);
  const closeMore = useCallback(() => setMore(null), []);
  const openOverwrite = useCallback(() => { setMenu(null); setMore({ kind: 'overwrite' }); }, []);
  const closeNexus = useCallback(() => setNexusResult(null), []);

  const element = (
    <>
      {menu && <PopupMenu items={menu.items} position={menu.position} onClose={closeMenu} label={menu.label} />}
      {dialog && <ModDialogs key={`${dialog.kind}-${dialog.row?.id ?? 'new'}`} request={dialog} onClose={closeDialog} onFocus={o.onFocus} />}
      {more?.kind === 'categories' && <CategoryDialog modIds={more.ids} onClose={closeMore} />}
      {more?.kind === 'hidden' && <HiddenFilesDialog mod={more.row} onClose={closeMore} />}
      {more?.kind === 'plugins' && <ModPluginsDialog modId={more.row.id} modName={more.row.displayName} onClose={closeMore} />}
      {more?.kind === 'overwrite' && <OverwriteDialog onClose={closeMore} onFocus={(id) => { setMore(null); o.onFocus(id); }} />}
      {nexusResult && <NexusMarkResultDialog result={nexusResult} onClose={closeNexus} />}
    </>
  );

  return { openMenu, start, openOverwrite, syncNexus, element };
}

/** Nexus said no for some mods: the reasons, one per mod (the rest went through). */
function NexusMarkResultDialog({ result, onClose }: { result: NexusMarkResult; onClose: () => void }) {
  return (
    <Modal title="Nexus" subtitle="ОДОБРЕНИЯ И ОТСЛЕЖИВАНИЕ" onClose={onClose}>
      <div className="ma-dialog-form" data-testid="nexus-result">
        <p>{result.message}</p>
        <ul className="ma-nexus-failed" role="alert">
          {result.failed.map((item, index) => <li key={`${item.modId}:${index}`}><strong>{item.name}</strong> — {item.reason}</li>)}
        </ul>
        {result.skipped.length > 0 && <p className="ma-location">Без номера Nexus, пропущены: {result.skipped.join(', ')}</p>}
        <div className="ma-dialog-actions"><button className="button primary" type="button" onClick={onClose}>Понятно</button></div>
      </div>
    </Modal>
  );
}

export function ModListMore({ onAction }: { onAction: (kind: 'section-new' | 'empty-mod' | 'export' | 'overwrite' | 'nexus-sync') => void }) {
  const [position, setPosition] = useState<Point | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setPosition(null), []);
  const toggle = () => {
    if (position) { close(); return; }
    const rect = button.current?.getBoundingClientRect();
    if (rect) setPosition(pointAt(rect.left, rect.bottom + 4));
  };
  const items: MenuItem[] = [
    { label: 'Создать раздел…', run: () => onAction('section-new') },
    { label: 'Создать пустой мод…', run: () => onAction('empty-mod') },
    { divider: true },
    { label: 'Экспорт списка…', run: () => onAction('export') },
    { divider: true },
    { label: 'Overwrite…', run: () => onAction('overwrite') },
    { label: 'Сверить с Nexus', run: () => onAction('nexus-sync') },
  ];
  return (
    <>
      <button ref={button} type="button" className="button small-button ma-more-button" aria-haspopup="menu" aria-expanded={!!position} onClick={toggle}
        title="Разделы, пустой мод, экспорт списка, Overwrite, сверка одобрений с Nexus">
        Ещё ▾
      </button>
      {position && <PopupMenu items={items} position={position} onClose={close} label="Ещё: список модов" anchor={button} />}
    </>
  );
}

export function ModRowBadges({ mod }: { mod: ModRow }) {
  const badges: ReactNode[] = [];
  const note = mod.comments?.trim();
  if (note) {
    badges.push(
      <span className="ma-badge" title={note} key="note" aria-label={`Заметка: ${note}`}>
        <MessageSquare size={12} aria-hidden="true" /><span>{note}</span>
      </span>,
    );
  }
  if (mod.color && !mod.isSeparator) {
    badges.push(<span className="ma-color-dot" style={{ background: mod.color }} title={`Цвет мода ${mod.color}`} key="color" aria-label="Свой цвет мода" />);
  }
  if (mod.endorsed === 'yes') {
    badges.push(
      <span className="ma-badge ma-badge--muted" title="Одобрен вами на Nexus" key="endorsed" aria-label="Одобрен на Nexus">
        <ThumbsUp size={12} aria-hidden="true" />
      </span>,
    );
  }
  if (mod.tracked) {
    badges.push(
      <span className="ma-badge ma-badge--muted" title="Отслеживается на Nexus" key="tracked" aria-label="Отслеживается на Nexus">
        <Bell size={12} aria-hidden="true" />
      </span>,
    );
  }
  if (mod.backupOf) {
    badges.push(
      <span className="ma-badge ma-badge--copy" title={`Копия мода «${mod.backupOf}» — MO2 не даёт включать копии`} key="copy">
        <Copy size={12} aria-hidden="true" /><span>копия</span>
      </span>,
    );
  }
  if (mod.updateIgnored && mod.newestVersion) {
    badges.push(
      <span className="ma-badge ma-badge--muted" title={`Обновление до ${mod.newestVersion} скрыто`} key="ignored" aria-label={`Обновление до ${mod.newestVersion} скрыто`}>
        <EyeOff size={12} aria-hidden="true" />
      </span>,
    );
  }
  return badges.length ? <span className="ma-badges">{badges}</span> : null;
}
