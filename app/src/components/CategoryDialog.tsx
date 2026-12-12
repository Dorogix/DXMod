import { useEffect, useRef, useState, type ReactNode } from 'react';
import { plural } from '../format';
import { LoaderCircle } from 'lucide-react';
import type { CategoryInfo } from '../api/contract';
import { api } from '../api';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../MoreDialogs2.css';

type CategoryNode = CategoryInfo & { children: CategoryNode[] };

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function buildTree(categories: CategoryInfo[]): CategoryNode[] {
  const nodes = new Map<number, CategoryNode>();
  categories.forEach((category) => nodes.set(category.id, { ...category, children: [] }));

  const roots: CategoryNode[] = [];
  nodes.forEach((node) => {
    const parent = nodes.get(node.parentId);
    if (node.parentId === 0 || !parent || parent.id === node.id) roots.push(node);
    else parent.children.push(node);
  });

  function sort(items: CategoryNode[]): void {
    items.sort((a, b) => a.name.localeCompare(b.name, 'ru'));
    items.forEach((item) => sort(item.children));
  }

  sort(roots);
  return roots;
}

function filterTree(nodes: CategoryNode[], query: string): CategoryNode[] {
  return nodes.reduce<CategoryNode[]>((result, node) => {
    const children = filterTree(node.children, query);
    if (!query || node.name.toLocaleLowerCase('ru').includes(query) || children.length > 0) {
      result.push({ ...node, children });
    }
    return result;
  }, []);
}

/** «Категории…» of the mod list (MO2 parity part 2). Written by ChatGPT (brief 58), fixes by the lead. */
export function CategoryDialog({
  modIds,
  onClose,
}: {
  modIds: number[];
  onClose: () => void;
}) {
  const { setToast, mods, refreshMods } = useApp();
  const [categories, setCategories] = useState<CategoryInfo[]>([]);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [primaryId, setPrimaryId] = useState<number | null>(null);
  const [search, setSearch] = useState('');
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [confirmClear, setConfirmClear] = useState(false);
  const many = modIds.length > 1;
  // The rows as they were when the window opened: the start state is read once, not on every list refresh.
  const opened = useRef({ modIds, mods });

  const mod = modIds.length === 1 ? mods.find((item) => item.id === modIds[0]) : undefined;
  const subtitle = modIds.length === 1 ? mod?.displayName ?? 'Мод' : `${modIds.length} ${plural(modIds.length, 'мод', 'мода', 'модов')}`;
  const tree = filterTree(buildTree(categories), search.trim().toLocaleLowerCase('ru'));

  useEffect(() => {
    let active = true;
    const { modIds: ids, mods: rows } = opened.current;

    api.listCategories()
      .then((items) => {
        if (!active) return;
        setCategories(items);
        if (ids.length !== 1) return;
        const currentMod = rows.find((item) => item.id === ids[0]);
        const known = new Set(items.map((item) => item.id));
        const own = (currentMod?.categoryIds ?? []).filter((id) => known.has(id));
        if (own.length > 0) {
          setSelected(new Set(own));
          setPrimaryId(own[0]);
          return;
        }
        const currentName = String(currentMod?.category ?? '').trim().toLocaleLowerCase('ru');
        const currentCategory = currentName
          ? items.find((item) => item.name.trim().toLocaleLowerCase('ru') === currentName)
          : undefined;
        if (currentCategory) {
          setSelected(new Set([currentCategory.id]));
          setPrimaryId(currentCategory.id);
        }
      })
      .catch((reason: unknown) => {
        if (active) setError(errorText(reason));
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => { active = false; };
  }, []);

  function toggleCategory(id: number, checked: boolean): void {
    const next = new Set(selected);
    if (checked) next.add(id);
    else next.delete(id);

    setSelected(next);
    if (checked) {
      if (primaryId === null) setPrimaryId(id);
    } else if (primaryId === id) {
      setPrimaryId(Array.from(next)[0] ?? null);
    }
  }

  function choosePrimary(id: number): void {
    setSelected((current) => new Set(current).add(id));
    setPrimaryId(id);
  }

  async function save(categoryIds: number[]): Promise<void> {
    setBusy(true);
    setError('');
    try {
      await api.setModCategories(modIds, categoryIds);
      await refreshMods();
      setToast(categoryIds.length ? 'Категории сохранены' : 'Категории сняты — вернётся автоматический раздел');
      onClose();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  function renderNodes(nodes: CategoryNode[]): ReactNode[] {
    return nodes.map((node) => (
      <div className="cat-node" key={node.id}>
        <div className="cat-item" data-testid="cat-item" data-id={node.id}>
          <label className="cat-check">
            <input
              type="checkbox"
              checked={selected.has(node.id)}
              disabled={busy}
              onChange={(event) => toggleCategory(node.id, event.target.checked)}
              aria-label={`Категория ${node.name}`}
            />
            <span>{node.name}</span>
          </label>
          <label className="cat-primary">
            <input
              type="radio"
              name="cat-primary"
              checked={primaryId === node.id}
              disabled={busy || !selected.has(node.id)}
              onChange={() => choosePrimary(node.id)}
              aria-label={`Сделать категорию «${node.name}» основной`}
            />
            <span>Основная</span>
          </label>
        </div>
        {node.children.length > 0 && (
          <div className="cat-children">{renderNodes(node.children)}</div>
        )}
      </div>
    ));
  }

  return (
    <Modal title="Категории" subtitle={subtitle} onClose={onClose} wide>
      <div className="cat-root" data-testid="cat-root">
        <label className="cat-search">
          <span className="cat-visually-hidden">Поиск категорий</span>
          <input
            type="search"
            placeholder="Поиск категорий…"
            value={search}
            disabled={busy}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>

        {error && <p className="cat-error" role="alert">{error}</p>}
        {loading || busy ? (
          <p className="cat-wait" role="status">
            <LoaderCircle className="cat-spin" size={15} />
            {loading ? 'Загружаю категории…' : 'Сохраняю…'}
          </p>
        ) : categories.length === 0 ? (
          <p className="cat-muted">Категории не найдены.</p>
        ) : tree.length === 0 ? (
          <p className="cat-muted">По этому запросу категорий нет.</p>
        ) : (
          <div className="cat-tree">{renderNodes(tree)}</div>
        )}

        <div className="cat-actions">
          <button
            className="button primary"
            type="button"
            data-testid="cat-save"
            disabled={busy || loading || selected.size === 0}
            title={selected.size === 0 ? 'Отметьте хотя бы одну категорию или нажмите «Снять все»' : undefined}
            onClick={() => {
              const ids = Array.from(selected);
              const primary = primaryId !== null && selected.has(primaryId) ? primaryId : ids[0];
              void save(primary === undefined ? [] : [primary, ...ids.filter((id) => id !== primary)]);
            }}
          >
            Сохранить
          </button>
          <button
            className="button"
            type="button"
            data-testid="cat-clear"
            disabled={busy || loading}
            onClick={() => (many ? setConfirmClear(true) : void save([]))}
          >
            Снять все
          </button>
          <span className="cat-hint">
            {many ? `Сохранение заменит категории у всех ${modIds.length} выбранных модов. ` : ''}Снять все — вернётся автоматический раздел
          </span>
        </div>
        {confirmClear && (
          <div className="cat-actions" role="group" aria-label="Подтверждение">
            <span className="cat-hint">Снять категории у всех {modIds.length} выбранных модов? У каждого вернётся автоматический раздел.</span>
            <button className="button" type="button" data-testid="cat-clear-confirm" disabled={busy} onClick={() => { setConfirmClear(false); void save([]); }}>
              Снять у всех {modIds.length}
            </button>
            <button className="button" type="button" disabled={busy} onClick={() => setConfirmClear(false)}>Отмена</button>
          </div>
        )}
      </div>
    </Modal>
  );
}
