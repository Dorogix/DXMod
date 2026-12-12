import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Crosshair,
  Layers,
  Loader2,
  Minus,
  Plus,
  RefreshCw,
  Search,
  X,
} from 'lucide-react';
import { api } from '../../api';
import type {
  WorldCell,
  WorldCellClass,
  WorldCellDetail,
  WorldLayer,
  WorldList,
  WorldMap,
  WorldSummary,
  RegenTool,
} from '../../api/contract';
import { PairPatchFinder } from '../smartPatches/PairPatchFinder';
import { plural } from '../../format';
import '../../WorldMap.css';

type Props = {
  onShowMod: (modFolder: string) => void;
  onRegen: () => void;
  /** Stage C: opens the rebuild dialog of this «Автоперегенерация» tool (a generator winner with a known tool). */
  onRebuild?: (tool: RegenTool) => void;
};

type LayerOption = {
  id: WorldLayer;
  label: string;
  short: string;
};

const LAYERS: LayerOption[] = [
  { id: 'land', label: 'Ландшафт', short: 'ландшафт' },
  { id: 'navmesh', label: 'Навмеши', short: 'навмеши' },
  { id: 'objects', label: 'Объекты', short: 'объекты' },
  { id: 'cell', label: 'Ячейка', short: 'ячейка' },
];

const CLASS_ORDER: WorldCellClass[] = [
  'lost',
  'generator',
  'kept',
  'overlap',
  'single',
];

const CLASS_COLORS: Record<WorldCellClass, string> = {
  lost: '#e34e59',
  generator: '#a477e8',
  kept: '#d5a13d',
  overlap: '#9299a4',
  single: 'transparent',
};

function formatNumber(value: number): string {
  return value.toLocaleString('ru-RU');
}

function formatDuration(ms: number): string {
  return (ms / 1000).toLocaleString('ru-RU', {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
}

function getCellClass(
  cell: WorldCell,
  layers: Record<WorldLayer, boolean>,
  detailed: boolean,
): WorldCellClass | null {
  for (const cls of CLASS_ORDER) {
    if (cls === 'single') continue;
    if (!detailed && (cls === 'kept' || cls === 'overlap')) continue;

    if (LAYERS.some(({ id }) => layers[id] && cell.cls[id] === cls)) {
      return cls;
    }
  }

  return null;
}

function getCellLoss(cell: WorldCell): number {
  return LAYERS.reduce((total, { id }) => total + cell.lost[id], 0);
}

function getHighlightedCount(
  cells: WorldCell[],
  layers: Record<WorldLayer, boolean>,
  detailed: boolean,
): number {
  return cells.filter((cell) => getCellClass(cell, layers, detailed) !== null).length;
}

function getWorldName(world: WorldSummary): string {
  return world.name ?? world.editorId;
}

function layerLossText(cell: WorldCell): string {
  return LAYERS
    .map(({ id, short }) => `${short} ${formatNumber(cell.lost[id])}`)
    .join(', ');
}

function EmptyMessage({ children }: { children: React.ReactNode }) {
  return <div className="wmc-empty">{children}</div>;
}

/* -------------------------------------------------------------------------- */
/*                                  Canvas                                    */
/* -------------------------------------------------------------------------- */

type CanvasProps = {
  map: WorldMap;
  detailed: boolean;
  layers: Record<WorldLayer, boolean>;
  selected: { x: number; y: number } | null;
  onSelect: (x: number, y: number) => void;
};

function WorldMapCanvas({
  map,
  detailed,
  layers,
  selected,
  onSelect,
}: CanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const wrapperRef = useRef<HTMLDivElement>(null);
  const imageRef = useRef<HTMLImageElement | null>(null);
  const frameRef = useRef<number | null>(null);
  const viewRef = useRef({ zoom: 1, panX: 0, panY: 0 });
  const dragRef = useRef<{
    active: boolean;
    moved: boolean;
    startX: number;
    startY: number;
    panX: number;
    panY: number;
  }>({
    active: false,
    moved: false,
    startX: 0,
    startY: 0,
    panX: 0,
    panY: 0,
  });

  const [size, setSize] = useState({ width: 0, height: 0 });
  const [hovered, setHovered] = useState<WorldCell | null>(null);
  const [zoomLabel, setZoomLabel] = useState(100);
  // The latest draw; pan / zoom change a ref, not state, so they ask for a frame themselves.
  const drawRef = useRef<() => void>(() => {});
  const scheduleDraw = useCallback(() => {
    if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
    frameRef.current = requestAnimationFrame(() => {
      frameRef.current = null;
      drawRef.current();
    });
  }, []);

  const cellsByKey = useMemo(() => {
    const result = new Map<string, WorldCell>();
    for (const cell of map.cells) {
      result.set(`${cell.x},${cell.y}`, cell);
    }
    return result;
  }, [map.cells]);

  const image = map.image;

  const fit = useCallback(() => {
    viewRef.current = { zoom: 1, panX: 0, panY: 0 };
    setZoomLabel(100);
    scheduleDraw();
  }, [scheduleDraw]);

  useEffect(() => {
    fit();
  }, [map.world.key, fit]);

  useEffect(() => {
    const wrapper = wrapperRef.current;
    if (!wrapper) return;

    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (!rect) return;

      setSize({
        width: Math.max(1, rect.width),
        height: Math.max(1, rect.height),
      });
    });

    observer.observe(wrapper);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!image) {
      imageRef.current = null;
      return;
    }

    const bitmap = new Image();
    bitmap.onload = () => {
      imageRef.current = bitmap;
      scheduleDraw();
    };
    bitmap.onerror = () => {
      imageRef.current = null;
    };
    bitmap.src = image.url;

    return () => {
      bitmap.onload = null;
      bitmap.onerror = null;
      imageRef.current = null;
    };
  }, [image?.url, scheduleDraw]);

  const getGeometry = useCallback(() => {
    const { width, height } = size;
    const padding = 24;

    if (image) {
      const scale = Math.min(
        (width - padding * 2) / image.width,
        (height - padding * 2) / image.height,
      );

      return {
        scale,
        offsetX: (width - image.width * scale) / 2,
        offsetY: (height - image.height * scale) / 2,
      };
    }

    const worldWidth = Math.max(1, map.bounds.maxX - map.bounds.minX + 1);
    const worldHeight = Math.max(1, map.bounds.maxY - map.bounds.minY + 1);
    const scale = Math.min(
      (width - padding * 2) / worldWidth,
      (height - padding * 2) / worldHeight,
    );

    return {
      scale,
      offsetX: (width - worldWidth * scale) / 2,
      offsetY: (height - worldHeight * scale) / 2,
    };
  }, [image, map.bounds, size]);

  const worldToBase = useCallback((x: number, y: number) => {
    if (image) {
      return {
        x: image.transform.ax * x + image.transform.bx,
        y: image.transform.ay * y + image.transform.by,
      };
    }

    return {
      x: x - map.bounds.minX,
      y: map.bounds.maxY + 1 - y,
    };
  }, [image, map.bounds]);

  const baseToWorld = useCallback((px: number, py: number) => {
    if (image) {
      const { ax, bx, ay, by } = image.transform;
      return {
        x: (px - bx) / ax,
        y: (py - by) / ay,
      };
    }

    return {
      x: px + map.bounds.minX,
      y: map.bounds.maxY + 1 - py,
    };
  }, [image, map.bounds]);

  const draw = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas || size.width <= 0 || size.height <= 0) return;

    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(size.width * dpr);
    canvas.height = Math.round(size.height * dpr);

    const context = canvas.getContext('2d');
    if (!context) return;

    context.setTransform(dpr, 0, 0, dpr, 0, 0);
    context.clearRect(0, 0, size.width, size.height);

    const root = canvas.closest('.wmc-root') as HTMLElement | null;
    const css = root ? getComputedStyle(root) : getComputedStyle(canvas);
    const gridColor = css.getPropertyValue('--wmc-grid').trim() || 'rgba(130,140,155,.22)';
    const textColor = css.getPropertyValue('--muted').trim() || '#888';
    const seamColor = css.getPropertyValue('--wmc-seam').trim() || '#36c8e0';

    const geometry = getGeometry();
    const { zoom, panX, panY } = viewRef.current;
    const transform = (x: number, y: number) => ({
      x: (geometry.offsetX + x * geometry.scale) * zoom + panX,
      y: (geometry.offsetY + y * geometry.scale) * zoom + panY,
    });

    if (image && imageRef.current) {
      const topLeft = transform(0, 0);
      context.globalAlpha = 0.92;
      context.drawImage(
        imageRef.current,
        topLeft.x,
        topLeft.y,
        image.width * geometry.scale * zoom,
        image.height * geometry.scale * zoom,
      );
      context.globalAlpha = 1;
    } else {
      const columns = Math.max(1, map.bounds.maxX - map.bounds.minX + 1);
      const rows = Math.max(1, map.bounds.maxY - map.bounds.minY + 1);
      const cellSize = geometry.scale * zoom;

      context.fillStyle = css.getPropertyValue('--panel').trim() || '#20242b';
      context.fillRect(0, 0, size.width, size.height);
      context.lineWidth = 1;
      context.strokeStyle = gridColor;

      for (let x = 0; x <= columns; x += 1) {
        const point = transform(x, 0);
        const bottom = transform(x, rows);
        context.beginPath();
        context.moveTo(point.x, point.y);
        context.lineTo(bottom.x, bottom.y);
        context.stroke();
      }

      for (let y = 0; y <= rows; y += 1) {
        const point = transform(0, y);
        const right = transform(columns, y);
        context.beginPath();
        context.moveTo(point.x, point.y);
        context.lineTo(right.x, right.y);
        context.stroke();
      }

      context.save();
      context.fillStyle = textColor;
      context.font = '10px sans-serif';
      context.globalAlpha = 0.75;

      for (let x = 0; x <= columns; x += 10) {
        const point = transform(x, 0);
        context.fillText(String(map.bounds.minX + x), point.x + 3, point.y + 12);
      }

      for (let y = 0; y <= rows; y += 10) {
        const point = transform(0, y);
        context.fillText(String(map.bounds.maxY + 1 - y), point.x + 3, point.y - 3);
      }
      context.restore();

      // Keep cellSize referenced for very small zoom levels.
      void cellSize;
    }

    const classColors: Record<WorldCellClass, string> = {
      lost: css.getPropertyValue('--wmc-lost').trim() || CLASS_COLORS.lost,
      generator: css.getPropertyValue('--wmc-generator').trim() || CLASS_COLORS.generator,
      kept: css.getPropertyValue('--wmc-kept').trim() || CLASS_COLORS.kept,
      overlap: css.getPropertyValue('--wmc-overlap').trim() || CLASS_COLORS.overlap,
      single: 'transparent',
    };

    // Fill strength per theme (CSS: --wmc-alpha-lost / --wmc-alpha; the dark theme needs more).
    const alphaLost = Number.parseFloat(css.getPropertyValue('--wmc-alpha-lost')) || 0.62;
    const alphaOther = Number.parseFloat(css.getPropertyValue('--wmc-alpha')) || 0.48;

    const cellWidth = image
      ? Math.abs(image.transform.ax) * geometry.scale * zoom
      : geometry.scale * zoom;
    const cellHeight = image
      ? Math.abs(image.transform.ay) * geometry.scale * zoom
      : geometry.scale * zoom;

    for (const cell of map.cells) {
      const cls = getCellClass(cell, layers, detailed);
      if (!cls) continue;

      const base = worldToBase(cell.x, cell.y);
      const next = worldToBase(cell.x + 1, cell.y + 1);
      const pointA = transform(Math.min(base.x, next.x), Math.min(base.y, next.y));
      const pointB = transform(Math.max(base.x, next.x), Math.max(base.y, next.y));

      context.fillStyle = classColors[cls];
      context.globalAlpha = cls === 'lost' ? alphaLost : alphaOther;
      context.fillRect(
        pointA.x,
        pointA.y,
        Math.max(1, pointB.x - pointA.x),
        Math.max(1, pointB.y - pointA.y),
      );
      context.globalAlpha = 1;

      if (layers.land && cell.seams.length > 0) {
        context.strokeStyle = seamColor;
        context.lineWidth = Math.max(1.5, Math.min(3, zoom * 1.6));
        context.beginPath();

        if (cell.seams.includes('e')) {
          context.moveTo(pointB.x, pointA.y);
          context.lineTo(pointB.x, pointB.y);
        }
        if (cell.seams.includes('n')) {
          context.moveTo(pointA.x, pointA.y);
          context.lineTo(pointB.x, pointA.y);
        }

        context.stroke();
      }

      if (cell.deletedNavmesh > 0 && layers.navmesh) {
        const cx = pointA.x + (pointB.x - pointA.x) / 2;
        const cy = pointA.y + (pointB.y - pointA.y) / 2;
        const r = Math.max(3, Math.min(7, cellWidth * 0.23, cellHeight * 0.23));

        context.fillStyle = '#ffd15b';
        context.beginPath();
        context.moveTo(cx, cy - r);
        context.lineTo(cx + r, cy + r);
        context.lineTo(cx - r, cy + r);
        context.closePath();
        context.fill();
        context.strokeStyle = '#493719';
        context.lineWidth = 1;
        context.stroke();
      }

      if (cell.twoLand && layers.land) {
        const cx = pointA.x + (pointB.x - pointA.x) / 2;
        const cy = pointA.y + (pointB.y - pointA.y) / 2;
        context.fillStyle = '#fff2a8';
        context.beginPath();
        context.arc(cx, cy, Math.max(2, Math.min(4, cellWidth * 0.15)), 0, Math.PI * 2);
        context.fill();
      }
    }

    if (selected) {
      const base = worldToBase(selected.x, selected.y);
      const next = worldToBase(selected.x + 1, selected.y + 1);
      const pointA = transform(Math.min(base.x, next.x), Math.min(base.y, next.y));
      const pointB = transform(Math.max(base.x, next.x), Math.max(base.y, next.y));

      context.strokeStyle = css.getPropertyValue('--accent').trim() || '#78aaff';
      context.lineWidth = 2.5;
      context.strokeRect(
        pointA.x + 1,
        pointA.y + 1,
        Math.max(1, pointB.x - pointA.x - 2),
        Math.max(1, pointB.y - pointA.y - 2),
      );
    }
  }, [
    detailed,
    getGeometry,
    image,
    layers,
    map,
    selected,
    size,
    worldToBase,
  ]);

  drawRef.current = draw;

  useEffect(() => {
    if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
    frameRef.current = requestAnimationFrame(() => {
      frameRef.current = null;
      draw();
    });

    return () => {
      if (frameRef.current !== null) {
        cancelAnimationFrame(frameRef.current);
        frameRef.current = null;
      }
    };
  }, [draw]);

  const getCellAt = useCallback((clientX: number, clientY: number) => {
    const canvas = canvasRef.current;
    if (!canvas) return null;

    const rect = canvas.getBoundingClientRect();
    const sx = clientX - rect.left;
    const sy = clientY - rect.top;
    const { zoom, panX, panY } = viewRef.current;
    const geometry = getGeometry();

    const px = (sx - panX) / zoom;
    const py = (sy - panY) / zoom;
    const baseX = (px - geometry.offsetX) / geometry.scale;
    const baseY = (py - geometry.offsetY) / geometry.scale;
    const world = baseToWorld(baseX, baseY);

    const x = Math.floor(world.x);
    const y = Math.floor(world.y);
    return cellsByKey.get(`${x},${y}`) ?? null;
  }, [baseToWorld, cellsByKey, getGeometry]);

  const zoomAt = useCallback((factor: number, clientX?: number, clientY?: number) => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const rect = canvas.getBoundingClientRect();
    const x = clientX === undefined ? rect.width / 2 : clientX - rect.left;
    const y = clientY === undefined ? rect.height / 2 : clientY - rect.top;

    const view = viewRef.current;
    const nextZoom = Math.min(8, Math.max(0.35, view.zoom * factor));
    const ratio = nextZoom / view.zoom;

    view.panX = x - (x - view.panX) * ratio;
    view.panY = y - (y - view.panY) * ratio;
    view.zoom = nextZoom;
    setZoomLabel(Math.round(nextZoom * 100));
    scheduleDraw();
  }, [scheduleDraw]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      zoomAt(event.deltaY < 0 ? 1.15 : 1 / 1.15, event.clientX, event.clientY);
    };
    canvas.addEventListener('wheel', onWheel, { passive: false });
    return () => canvas.removeEventListener('wheel', onWheel);
  }, [zoomAt]);

  const handlePointerDown = (event: React.PointerEvent<HTMLCanvasElement>) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);

    dragRef.current = {
      active: true,
      moved: false,
      startX: event.clientX,
      startY: event.clientY,
      panX: viewRef.current.panX,
      panY: viewRef.current.panY,
    };
  };

  const handlePointerMove = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;

    if (drag.active) {
      const dx = event.clientX - drag.startX;
      const dy = event.clientY - drag.startY;

      if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;

      if (drag.moved) {
        viewRef.current.panX = drag.panX + dx;
        viewRef.current.panY = drag.panY + dy;
        scheduleDraw();
      }
      return;
    }

    const cell = getCellAt(event.clientX, event.clientY);
    setHovered((previous) => (
      previous?.x === cell?.x && previous?.y === cell?.y ? previous : cell
    ));
  };

  const handlePointerUp = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    drag.active = false;

    if (!drag.moved) {
      const cell = getCellAt(event.clientX, event.clientY);
      if (cell && (
        getCellLoss(cell) > 0 ||
        cell.kept.land + cell.kept.navmesh + cell.kept.objects + cell.kept.cell > 0 ||
        cell.plugins > 0
      )) {
        onSelect(cell.x, cell.y);
      }
    }
  };

  const handlePointerLeave = () => {
    if (!dragRef.current.active) setHovered(null);
  };

  const highlighted = getHighlightedCount(map.cells, layers, detailed);

  return (
    <div className="wmc-map-area">
      <div className="wmc-map-toolbar">
        <div className="wmc-map-tools">
          <button
            className="button small-button"
            type="button"
            onClick={() => zoomAt(1.25)}
            title="Увеличить"
            aria-label="Увеличить карту"
          >
            <Plus size={15} />
          </button>
          <button
            className="button small-button"
            type="button"
            onClick={() => zoomAt(1 / 1.25)}
            title="Уменьшить"
            aria-label="Уменьшить карту"
          >
            <Minus size={15} />
          </button>
          <button
            className="button small-button"
            type="button"
            onClick={fit}
          >
            <Crosshair size={14} />
            Весь мир
          </button>
          <span className="wmc-zoom">{zoomLabel}%</span>
        </div>
        <span className="wmc-highlight-count">
          Подсвечено: {formatNumber(highlighted)}
        </span>
      </div>

      <div className="wmc-canvas-wrap" ref={wrapperRef}>
        <canvas
          ref={canvasRef}
          className="wmc-canvas"
          role="img"
          aria-label={`${getWorldName(map.world)}. Подсвечено ячеек: ${highlighted}. Колесо мыши — масштаб, перетаскивание — перемещение, щелчок — подробности ячейки.`}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={() => {
            dragRef.current.active = false;
          }}
          onPointerLeave={handlePointerLeave}
        />

        {hovered && (
          <div className="wmc-tooltip" role="status">
            <strong>({hovered.x}, {hovered.y})</strong>
            <span>Записей с потерей: {layerLossText(hovered)}</span>
            <span>Модов: {formatNumber(hovered.plugins)}</span>
            {hovered.deletedNavmesh > 0 && (
              <span>Удалено навмешей: {formatNumber(hovered.deletedNavmesh)}</span>
            )}
          </div>
        )}
      </div>

      <div className="wmc-map-source">
        {image?.source ?? 'Сетка ячеек (картинки нет)'}
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/*                              World details                                 */
/* -------------------------------------------------------------------------- */

function PluginStats({ plugin }: { plugin: WorldCellDetail['plugins'][number] }) {
  const totals = LAYERS.reduce(
    (acc, { id }) => ({
      added: acc.added + plugin.counts[id].added,
      changed: acc.changed + plugin.counts[id].changed,
      wins: acc.wins + plugin.counts[id].wins,
    }),
    { added: 0, changed: 0, wins: 0 },
  );

  return (
    <div className="wmc-plugin-stats">
      <span>+{formatNumber(totals.added)} добавлено</span>
      <span>✎{formatNumber(totals.changed)} изменено</span>
      <span>🏆{formatNumber(totals.wins)} побеждает</span>
    </div>
  );
}

function CellDetails({
  detail,
  error,
  onShowMod,
  onRegen,
  onRebuild,
}: {
  detail: WorldCellDetail | null;
  error: string | null;
  onShowMod: Props['onShowMod'];
  onRegen: Props['onRegen'];
  onRebuild?: Props['onRebuild'];
}) {
  const [baseExpanded, setBaseExpanded] = useState(false);
  const [recordsExpanded, setRecordsExpanded] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  // The pair whose «Патчи на Nexus» is open (stage C), by «loser→winner».
  const [openPatches, setOpenPatches] = useState<string | null>(null);

  useEffect(() => {
    setBaseExpanded(false);
    setRecordsExpanded(false);
    setCopied(null);
    setOpenPatches(null);
  }, [detail?.world, detail?.x, detail?.y]);

  const copyFormId = async (formId: string) => {
    try {
      await navigator.clipboard.writeText(formId);
      setCopied(formId);
      window.setTimeout(() => {
        setCopied((current) => current === formId ? null : current);
      }, 1400);
    } catch {
      setCopied(null);
    }
  };

  if (!detail) {
    return error
      ? <div className="wmc-error wmc-cell-error" role="alert"><AlertCircle size={16} /><span>{error}</span></div>
      : <EmptyMessage>Выберите ячейку на карте</EmptyMessage>;
  }

  const basePlugins = detail.plugins.filter((plugin) => plugin.isBase);
  const regularPlugins = detail.plugins.filter((plugin) => !plugin.isBase);
  const visiblePlugins = baseExpanded
    ? detail.plugins
    : regularPlugins;

  return (
    <div className="wmc-cell-details">
      <div className="wmc-detail-heading">
        <h3>{detail.title}</h3>
        <div className="wmc-detail-summary">
          Модов: {formatNumber(regularPlugins.length)}
          {' · '}
          Записей с потерей: {formatNumber(detail.lostRecords)}
        </div>
      </div>

      <section className="wmc-detail-section">
        <h4>Что потеряно</h4>
        {detail.pairs.length === 0 ? (
          <p className="wmc-muted">Потерянных правок в этой ячейке нет.</p>
        ) : (
          <ul className="wmc-pair-list">
            {detail.pairs.map((pair, index) => (
              <li key={`${pair.loser}-${pair.winner}-${index}`}>
                <div className="wmc-pair-line">
                  <strong>{pair.loser}</strong>
                  <span>→</span>
                  <strong>{pair.winner}</strong>
                  <span className="wmc-loss-count">{formatNumber(pair.lost)}</span>
                </div>
                {pair.what.length > 0 && (
                  <div className="wmc-pair-what">{pair.what.join(', ')}</div>
                )}
                {pair.generator && (
                  <div className="wmc-generator-note">
                    Устарел генератор
                    <button
                      className="button primary small-button"
                      type="button"
                      onClick={() => (pair.regenTool && onRebuild ? onRebuild(pair.regenTool) : onRegen())}
                    >
                      Перегенерировать
                    </button>
                  </div>
                )}
                {!pair.generator && pair.loserNexusModId ? (
                  <div className="wmc-pair-actions">
                    <button
                      className="button small-button"
                      type="button"
                      aria-expanded={openPatches === `${pair.loser}→${pair.winner}`}
                      onClick={() => setOpenPatches((v) => (v === `${pair.loser}→${pair.winner}` ? null : `${pair.loser}→${pair.winner}`))}
                    >
                      Патчи на Nexus
                    </button>
                  </div>
                ) : null}
                {openPatches === `${pair.loser}→${pair.winner}` && pair.loserNexusModId ? (
                  <PairPatchFinder
                    key={pair.loserNexusModId}
                    compact
                    nexusModId={pair.loserNexusModId}
                    modName={pair.loserMod ?? pair.loser}
                    preferPartner={pair.winnerNexusModId}
                  />
                ) : null}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="wmc-detail-section">
        <h4>Плагины</h4>

        {basePlugins.length > 0 && (
          <button
            type="button"
            className="wmc-fold-row"
            onClick={() => setBaseExpanded((value) => !value)}
            aria-expanded={baseExpanded}
          >
            {baseExpanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
            Игра и Creation Club: {formatNumber(basePlugins.length)}
          </button>
        )}

        <div className="wmc-plugin-list">
          {visiblePlugins.map((plugin) => (
            <article
              className={`wmc-plugin${plugin.isBase ? ' wmc-plugin--base' : ''}`}
              key={`${plugin.index}-${plugin.plugin}`}
            >
              <div className="wmc-plugin-heading">
                <span className="wmc-plugin-index">{plugin.index}</span>
                <strong>{plugin.plugin}</strong>
              </div>

              {plugin.mod && (
                <div className="wmc-plugin-mod">{plugin.mod}</div>
              )}

              <PluginStats plugin={plugin} />

              {plugin.lostEdits > 0 && (
                <div className="wmc-plugin-loss">
                  Теряет {formatNumber(plugin.lostEdits)} {plural(plugin.lostEdits, 'правку', 'правки', 'правок')}
                </div>
              )}

              {plugin.movedRefs > 0 && (
                <div className="wmc-plugin-extra">
                  Перемещено объектов: {formatNumber(plugin.movedRefs)}
                </div>
              )}

              {plugin.deletedRefs > 0 && (
                <div className="wmc-plugin-extra">
                  Удалено объектов: {formatNumber(plugin.deletedRefs)}
                </div>
              )}

              {plugin.mod && (
                <button
                  className="button small-button wmc-plugin-action"
                  type="button"
                  onClick={() => onShowMod(plugin.mod!)}
                >
                  Показать мод в списке
                </button>
              )}
            </article>
          ))}
        </div>
      </section>

      <section className="wmc-detail-section">
        <button
          className="wmc-section-toggle"
          type="button"
          onClick={() => setRecordsExpanded((value) => !value)}
          aria-expanded={recordsExpanded}
        >
          {recordsExpanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
          <span>Записи ({formatNumber(detail.recordsTotal)})</span>
        </button>

        {recordsExpanded && (
          <>
            {detail.records.length === 0 ? (
              <p className="wmc-muted">Записей для показа нет.</p>
            ) : (
              <div className="wmc-record-list">
                {detail.records.map((record, index) => (
                  <article
                    className="wmc-record"
                    key={`${record.formId}-${index}`}
                  >
                    <div className="wmc-record-heading">
                      <strong>{record.kind} {record.formId}</strong>
                      <button
                        className="wmc-copy-button"
                        type="button"
                        onClick={() => void copyFormId(record.formId)}
                        aria-label={`Скопировать FormID ${record.formId}`}
                        title="Скопировать FormID"
                      >
                        {copied === record.formId
                          ? <Check size={14} />
                          : <Copy size={14} />}
                      </button>
                    </div>

                    {copied === record.formId && (
                      <span className="wmc-copied">Скопировано</span>
                    )}

                    <div className="wmc-record-description">
                      {record.baseName ?? record.editorId ?? ''}
                      {record.baseName || record.editorId ? '; ' : ''}
                      побеждает <strong>{record.winner}</strong>
                    </div>

                    {record.losers.map((loser) => (
                      <div className="wmc-record-loser" key={loser.plugin}>
                        Теряет <strong>{loser.plugin}</strong>
                        {loser.lost.length > 0 && ` — ${loser.lost.join(', ')}`}
                        {loser.generator && (
                          <span className="wmc-generator-inline"> · устарел генератор</span>
                        )}
                      </div>
                    ))}
                  </article>
                ))}
              </div>
            )}

            {detail.recordsTotal > detail.records.length && (
              <div className="wmc-muted wmc-record-more">
                и ещё {formatNumber(detail.recordsTotal - detail.records.length)}
              </div>
            )}
          </>
        )}
      </section>

      {detail.seams.length > 0 && (
        <section className="wmc-detail-section">
          <h4>Швы ландшафта</h4>
          <ul className="wmc-seam-list">
            {detail.seams.map((seam, index) => {
              const sides = {
                e: 'восток',
                n: 'север',
                w: 'запад',
                s: 'юг',
              } as const;

              return (
                <li key={`${seam.side}-${index}`}>
                  <strong>{sides[seam.side]}:</strong> {formatNumber(seam.units)} ед.,
                  {' '}победители {seam.winner} и {seam.neighbourWinner}
                </li>
              );
            })}
          </ul>
        </section>
      )}
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/*                               Main screen                                  */
/* -------------------------------------------------------------------------- */

export function WorldMapScreen({ onShowMod, onRegen, onRebuild }: Props) {
  const [list, setList] = useState<WorldList | null>(null);
  const [worldMap, setWorldMap] = useState<WorldMap | null>(null);
  const [detail, setDetail] = useState<WorldCellDetail | null>(null);
  const [selectedWorld, setSelectedWorld] = useState<string | null>(null);
  const [selectedCell, setSelectedCell] = useState<{ x: number; y: number } | null>(null);

  const [loading, setLoading] = useState(true);
  const [mapLoading, setMapLoading] = useState(false);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [search, setSearch] = useState('');
  const [detailed, setDetailed] = useState(false);
  const [layers, setLayers] = useState<Record<WorldLayer, boolean>>({
    land: true,
    navmesh: true,
    objects: true,
    cell: true,
  });

  const [taskProgress, setTaskProgress] = useState<number | null>(null);
  const [taskDetail, setTaskDetail] = useState<string | null>(null);

  const alive = useRef(false);
  const listRequest = useRef(0);
  const mapRequest = useRef(0);
  const detailRequest = useRef(0);
  const worldMapGeneration = useRef<number | null>(null);
  const [mapReload, setMapReload] = useState(0);

  const loadWorlds = useCallback(async (refresh: boolean) => {
    const request = ++listRequest.current;
    setLoading(true);
    setError(null);
    setTaskProgress(null);
    setTaskDetail(null);

    try {
      const response = await api.listWorlds(refresh);
      if (!alive.current || request !== listRequest.current) return;

      setList(response);
      setSelectedWorld((current) => {
        if (current && response.worlds.some((world) => world.key === current)) {
          return current;
        }
        return response.worlds[0]?.key ?? null;
      });
    } catch (cause) {
      if (!alive.current || request !== listRequest.current) return;
      setError(cause instanceof Error ? cause.message : 'Не удалось прочитать плагины сборки.');
      setList(null);
    } finally {
      if (alive.current && request === listRequest.current) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    alive.current = true;

    const unsubscribe = api.onTasks((tasks) => {
      if (!alive.current) return;

      const task = tasks.find((item) => item.id === 'world-map');
      if (!task) return;

      setTaskProgress(task.progress);
      setTaskDetail(task.detail);
    });

    void loadWorlds(false);

    return () => {
      alive.current = false;
      listRequest.current += 1;
      mapRequest.current += 1;
      detailRequest.current += 1;
      unsubscribe();
    };
  }, [loadWorlds]);

  useEffect(() => {
    if (!selectedWorld || !alive.current) {
      setWorldMap(null);
      setDetail(null);
      setSelectedCell(null);
      return;
    }

    const request = ++mapRequest.current;
    detailRequest.current += 1;
    setWorldMap(null);
    setDetail(null);
    setSelectedCell(null);
    setMapLoading(true);

    void api.getWorldMap(selectedWorld).then((response) => {
      if (!alive.current || request !== mapRequest.current) return;
      worldMapGeneration.current = response.generation;
      setWorldMap(response);
    }).catch((cause: unknown) => {
      if (!alive.current || request !== mapRequest.current) return;
      setError(cause instanceof Error ? cause.message : 'Не удалось загрузить карту мира.');
    }).finally(() => {
      if (alive.current && request === mapRequest.current) {
        setMapLoading(false);
      }
    });
  }, [selectedWorld, list?.scannedAt, mapReload]);

  useEffect(() => {
    if (!selectedWorld || !selectedCell) {
      setDetail(null);
      setDetailLoading(false);
      return;
    }

    const request = ++detailRequest.current;
    setDetail(null);
    setDetailError(null);
    setDetailLoading(true);

    void api.getWorldCell(selectedWorld, selectedCell.x, selectedCell.y)
      .then((response) => {
        if (!alive.current || request !== detailRequest.current) return;
        setDetail(response);
        // The core rescanned since this map was drawn (a plugin changed on disk): reload the list and the map
        // (review 6); the new map clears the selection, so the cell is picked again on it.
        if (worldMapGeneration.current !== null && response.generation !== worldMapGeneration.current) {
          worldMapGeneration.current = response.generation;
          setMapReload((n) => n + 1);
          void loadWorlds(false);
        }
      })
      .catch((cause: unknown) => {
        if (!alive.current || request !== detailRequest.current) return;
        setDetail(null);
        setDetailError(cause instanceof Error ? cause.message : 'Не удалось прочитать ячейку.');
      })
      .finally(() => {
        if (alive.current && request === detailRequest.current) {
          setDetailLoading(false);
        }
      });
  }, [selectedWorld, selectedCell, loadWorlds]);

  const worlds = list?.worlds ?? [];
  const filteredWorlds = useMemo(() => {
    const query = search.trim().toLocaleLowerCase('ru-RU');
    if (!query) return worlds;

    return worlds.filter((world) => (
      getWorldName(world).toLocaleLowerCase('ru-RU').includes(query) ||
      world.editorId.toLocaleLowerCase('ru-RU').includes(query) ||
      world.owner.toLocaleLowerCase('ru-RU').includes(query)
    ));
  }, [search, worlds]);

  const currentWorld = worlds.find((world) => world.key === selectedWorld) ?? null;

  const toggleLayer = (layer: WorldLayer) => {
    setLayers((current) => ({ ...current, [layer]: !current[layer] }));
  };

  const legend = detailed
    ? [
        ['lost', 'Правка потеряна'],
        ['generator', 'Устарел генератор'],
        ['kept', 'Решено патчем'],
        ['overlap', 'Пересечение'],
      ] as const
    : [
        ['lost', 'Правка потеряна'],
        ['generator', 'Устарел генератор'],
      ] as const;

  return (
    <section className="wmc-root">
      <header className="wmc-header">
        <div className="wmc-header-main">
          <div>
            <h1>Карта мира конфликтов</h1>
            {list && (
              <p className="wmc-header-meta">
                Плагинов с данными мира: {formatNumber(list.pluginsWithWorld)} из {formatNumber(list.plugins)}
                {' · '}
                проверено за {formatDuration(list.ms)} с
              </p>
            )}
          </div>

          <div className="wmc-header-actions">
            <button
              className="button small-button"
              type="button"
              onClick={() => void loadWorlds(true)}
              disabled={loading}
            >
              {loading
                ? <Loader2 size={15} className="wmc-spin" />
                : <RefreshCw size={15} />}
              Обновить
            </button>

            <div className="wmc-mode-switch" role="group" aria-label="Режим отображения">
              <button
                type="button"
                className={!detailed ? 'wmc-mode-active' : ''}
                onClick={() => setDetailed(false)}
                aria-pressed={!detailed}
              >
                Потери
              </button>
              <button
                type="button"
                className={detailed ? 'wmc-mode-active' : ''}
                onClick={() => setDetailed(true)}
                aria-pressed={detailed}
              >
                Подробно
              </button>
            </div>
          </div>
        </div>

        <div className="wmc-options">
          <div className="wmc-layer-options">
            <span className="wmc-options-label"><Layers size={14} /> Слои:</span>
            {LAYERS.map(({ id, label }) => (
              <label className="wmc-check" key={id}>
                <input
                  type="checkbox"
                  checked={layers[id]}
                  onChange={() => toggleLayer(id)}
                />
                <span>{label}</span>
              </label>
            ))}
          </div>

          <div className="wmc-legend">
            {legend.map(([id, label]) => (
              <span className="wmc-legend-item" key={id} title={id === 'kept' ? 'Правка мода есть у победителя, или победитель — патч, у которого этот мод в мастерах. Что патч сохранил каждую правку, DXMod не проверяет.' : undefined}>
                <i className={`wmc-legend-color wmc-color-${id}`} />
                {label}
              </span>
            ))}
            <span className="wmc-legend-item">
              <i className="wmc-legend-seam" />
              Шов ландшафта
            </span>
            <span className="wmc-legend-item">
              <i className="wmc-legend-warning">!</i>
              Удалён навмеш
            </span>
            <span className="wmc-legend-item">
              <i className="wmc-legend-dot" />
              Два LAND
            </span>
          </div>
        </div>
      </header>

      {loading && (
        <div className="wmc-loading" role="status" aria-live="polite">
          <Loader2 size={21} className="wmc-spin" />
          <div className="wmc-loading-content">
            <strong>Читаю плагины сборки…</strong>
            {taskProgress !== null && (
              <div className="wmc-progress-track">
                <div
                  className="wmc-progress-value"
                  style={{ width: `${Math.max(0, Math.min(1, taskProgress)) * 100}%` }}
                />
              </div>
            )}
            {taskDetail && <span>{taskDetail}</span>}
          </div>
        </div>
      )}

      {error && !loading && (
        <div className="wmc-error" role="alert">
          <AlertCircle size={17} />
          <span>{error}</span>
          <button
            className="button small-button"
            type="button"
            onClick={() => void loadWorlds(true)}
          >
            Повторить
          </button>
          <button
            className="wmc-icon-button"
            type="button"
            onClick={() => setError(null)}
            aria-label="Закрыть сообщение"
          >
            <X size={15} />
          </button>
        </div>
      )}

      {!loading && list && (
        <>
          {list.notes.length > 0 && (
            <div className="wmc-notices">
              {list.notes.map((note, index) => (
                <div className="wmc-notice" key={`${index}-${note}`}>
                  <AlertCircle size={15} />
                  {note}
                </div>
              ))}
            </div>
          )}

          {list.unreadable.length > 0 && (
            <div className="wmc-warning" role="status">
              <AlertCircle size={16} />
              <div>
                <strong>Прочитаны не полностью:</strong>
                {' '}
                {list.unreadable.join(', ')}
              </div>
            </div>
          )}

          {worlds.length === 0 ? (
            <EmptyMessage>В сборке нет данных мира от модов</EmptyMessage>
          ) : (
            <div className="wmc-layout">
              <aside className="wmc-worlds">
                <div className="wmc-worlds-heading">
                  <h2>Миры</h2>
                  <span>{formatNumber(worlds.length)}</span>
                </div>

                <div className="wmc-world-search">
                  <Search size={15} />
                  <input
                    type="search"
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                    placeholder="Поиск мира…"
                    aria-label="Поиск мира"
                  />
                </div>

                <select
                  className="wmc-world-select"
                  value={selectedWorld ?? ''}
                  onChange={(event) => setSelectedWorld(event.target.value)}
                  aria-label="Выбрать мир"
                >
                  {worlds.map((world) => (
                    <option value={world.key} key={world.key}>
                      {getWorldName(world)}
                    </option>
                  ))}
                </select>

                <div className="wmc-world-list">
                  {filteredWorlds.map((world) => (
                    <button
                      className={`wmc-world-item${selectedWorld === world.key ? ' wmc-world-item--active' : ''}`}
                      type="button"
                      key={world.key}
                      onClick={() => setSelectedWorld(world.key)}
                      aria-pressed={selectedWorld === world.key}
                    >
                      <span className="wmc-world-name">{getWorldName(world)}</span>
                      <span className="wmc-world-editor">
                        {world.editorId} · {world.owner}
                      </span>
                      <span className="wmc-world-badges">
                        {world.lostCells > 0 && (
                          <span className="wmc-badge wmc-badge--lost">
                            потерь: {formatNumber(world.lostCells)}
                          </span>
                        )}
                        {world.generatorCells > 0 && (
                          <span className="wmc-badge wmc-badge--generator">
                            генератор: {formatNumber(world.generatorCells)}
                          </span>
                        )}
                      </span>
                    </button>
                  ))}

                  {filteredWorlds.length === 0 && (
                    <div className="wmc-muted wmc-no-worlds">Ничего не найдено</div>
                  )}
                </div>
              </aside>

              <section className="wmc-center">
                {currentWorld && (
                  <div className="wmc-center-heading">
                    <div>
                      <h2>{getWorldName(currentWorld)}</h2>
                      <span>{currentWorld.editorId} · {currentWorld.owner}</span>
                    </div>
                    <span className="wmc-cell-count">
                      Ячеек: {formatNumber(currentWorld.cells)}
                    </span>
                  </div>
                )}

                {mapLoading && (
                  <div className="wmc-map-loading" role="status">
                    <Loader2 size={18} className="wmc-spin" />
                    Загружаю карту…
                  </div>
                )}

                {worldMap && !mapLoading && (
                  <WorldMapCanvas
                    map={worldMap}
                    detailed={detailed}
                    layers={layers}
                    selected={selectedCell}
                    onSelect={(x, y) => setSelectedCell({ x, y })}
                  />
                )}

                {detailLoading && (
                  <div className="wmc-detail-loading" role="status">
                    <Loader2 size={14} className="wmc-spin" />
                    Читаю ячейку…
                  </div>
                )}

                {worldMap && worldMap.pairs.length > 0 && (
                  <details className="wmc-world-pairs">
                    <summary>
                      <ChevronDown size={15} />
                      Где больше всего потерь
                      <span>{worldMap.pairs.length}</span>
                    </summary>
                    <div className="wmc-world-pair-list">
                      {worldMap.pairs.map((pair, index) => (
                        <div
                          className="wmc-world-pair"
                          key={`${pair.loser}-${pair.winner}-${index}`}
                        >
                          <div className="wmc-world-pair-title">
                            <strong>{pair.loser}</strong>
                            <span>→</span>
                            <strong>{pair.winner}</strong>
                            {pair.generator && (
                              <span className="wmc-generator-tag">генератор</span>
                            )}
                            {pair.generator && (
                              <button className="wmc-inline-action" type="button" onClick={() => (pair.regenTool && onRebuild ? onRebuild(pair.regenTool) : onRegen())}>Перегенерировать</button>
                            )}
                          </div>
                          <div className="wmc-world-pair-meta">
                            ландшафт {formatNumber(pair.lost.land)}
                            {' · '}навмеши {formatNumber(pair.lost.navmesh)}
                            {' · '}объекты {formatNumber(pair.lost.objects)}
                            {' · '}ячейка {formatNumber(pair.lost.cell)}
                            {' · '}ячеек: {formatNumber(pair.cells)}
                          </div>
                        </div>
                      ))}
                    </div>
                  </details>
                )}
              </section>

              <aside className="wmc-inspector">
                <div className="wmc-inspector-heading">
                  <h2>Ячейка мира</h2>
                </div>
                {detailLoading ? (
                  <EmptyMessage>Загружаю сведения о ячейке…</EmptyMessage>
                ) : (
                  <CellDetails
                    detail={detail}
                    error={detailError}
                    onShowMod={onShowMod}
                    onRegen={onRegen}
                    onRebuild={onRebuild}
                  />
                )}
              </aside>
            </div>
          )}
        </>
      )}
    </section>
  );
}
