import { lazy, Suspense, useEffect, useRef, useState } from 'react';
import { Copy, EyeOff, FolderOpen, Layers, Search } from 'lucide-react';
import { api } from '../api';
import { isMissingCommand } from '../api/preflightCompat';
import { vdataUnavailable } from '../api/vdataCompat';
import type { ConflictPreview, FileOrigins, TexturePreview, TextureView } from '../api/contract';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import { Dropdown } from './Dropdown';
import '../VData.css';
import { DedupFileHint } from './DedupHooks';
import { openArchiveEntry } from '../state/archiveNavigation';

const MeshViewer = lazy(() => import('./VDataMesh'));
export const dataNumber = (value: number) => value.toLocaleString('ru-RU');
const oneDecimal = (value: number) => value.toLocaleString('ru-RU', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
export const dataSize = (value: number) => value < 1024 ? `${value} Б` : value < 1048576 ? `${oneDecimal(value / 1024)} КБ` : `${oneDecimal(value / 1048576)} МБ`;
const message = (e: unknown) => isMissingCommand(e) ? vdataUnavailable : e instanceof Error ? e.message : String(e);
const roleLabels: Record<string, string> = { diffuse: 'Цвет', normal: 'Карта нормалей', 'normal-model': 'Карта нормалей модели', specular: 'Блеск', envmask: 'Маска отражений', env: 'Отражения', glow: 'Свечение', parallax: 'Высота', skin: 'Кожа', backlight: 'Контровой свет', other: 'Другая' };

function TextureMetadata({ preview }: { preview: TexturePreview }) {
  const i = preview.info;
  return <div className="vd-texture-info"><strong>{i.width}×{i.height} · {i.format}</strong><span>{i.formatLabel}</span><span>{i.mips} mip · sRGB: {i.srgb ? 'да' : 'нет'} · {roleLabels[i.role]} · {dataSize(i.sizeBytes)}</span>{i.cubemap && <span>Кубическая карта · {i.layers} граней</span>}{preview.note && <span>{preview.note}</span>}{!i.supported && <span>Формат {i.format} DXMod пока не показывает.</span>}</div>;
}

/** Pixel difference is deliberately computed from the decoded URLs, not from CSS blend modes. */
function Difference({ a, b }: { a: TexturePreview; b: TexturePreview }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let active = true; setError('');
    const load = (url: string) => new Promise<HTMLImageElement>((resolve, reject) => { const img = new Image(); img.crossOrigin = 'anonymous'; img.onload = () => resolve(img); img.onerror = () => reject(new Error('Не удалось загрузить изображение разницы. Обновите превью.')); img.src = url; });
    void Promise.all([load(a.url!), load(b.url!)]).then(([first, second]) => {
      if (!active || !canvas.current) return;
      const out = canvas.current, other = document.createElement('canvas'); out.width = other.width = a.width; out.height = other.height = a.height;
      const ctx = out.getContext('2d')!, ctx2 = other.getContext('2d')!;
      ctx.drawImage(first, 0, 0, out.width, out.height); ctx2.drawImage(second, 0, 0, out.width, out.height);
      const pixels = ctx.getImageData(0, 0, out.width, out.height), pixels2 = ctx2.getImageData(0, 0, out.width, out.height);
      for (let i = 0; i < pixels.data.length; i += 4) { for (let c = 0; c < 3; c++) pixels.data[i + c] = Math.min(255, Math.abs(pixels.data[i + c] - pixels2.data[i + c]) * 4); pixels.data[i + 3] = 255; }
      ctx.putImageData(pixels, 0, 0);
    }).catch(e => { if (active) setError(message(e)); });
    return () => { active = false; };
  }, [a, b]);
  return error ? <p role="alert">{error}</p> : <canvas ref={canvas} aria-label="Разница пикселей, усиление ×4" />;
}

export function TextureViewer({ file, a, b, revision, load }: { file: Pick<FileOrigins, 'path' | 'origins'>; a: string; b: string | null; revision: number; load?: (size: number, opts: { view: TextureView }) => Promise<TexturePreview> }) {
  const [view, setView] = useState<TextureView>('rgb');
  const [mode, setMode] = useState('Шторка');
  const [split, setSplit] = useState(50);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [pair, setPair] = useState<ConflictPreview | null>(null);
  const [previews, setPreviews] = useState<TexturePreview[]>([]);
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [loading, setLoading] = useState(true);
  const stage = useRef<HTMLDivElement>(null);
  const revealed = useRef(false);
  const drag = useRef<{ x: number; y: number; px: number; py: number } | null>(null);
  const size = zoom > 1 ? 2048 : 1024;
  useEffect(() => {
    let active = true; setLoading(true); setError(''); setPreviews([]); setPair(null);
    void (async () => {
      if (b) {
        const result = await api.getConflictPreview(file.path, a, b, size);
        const textures = view === 'rgb' ? result.textures : await Promise.all([api.getTexturePreview(file.path, a, size, { view }), api.getTexturePreview(file.path, b, size, { view })]);
        if (active) { setPair(result); setPreviews(textures ?? []); }
      } else {
        const result = await (load ? load(size, { view }) : api.getTexturePreview(file.path, a, size, { view })); if (active) setPreviews([result]);
      }
    })().catch(e => { if (active) setError(message(e)); }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [file.path, a, b, view, size, retry, revision, load]);
  useEffect(() => {
    if (b && !loading && stage.current && !revealed.current) {
      stage.current.scrollIntoView({ block: 'nearest' });
      revealed.current = true;
    }
  }, [b, loading]);
  const normal = previews.some(p => p.info.role === 'normal' || p.info.role === 'normal-model') || /_(n|msn)\.dds$/i.test(file.path);
  const differenceAllowed = previews.length === 2 && !pair?.sizesDiffer && !pair?.aspectDiffers && previews[0].width === previews[1].width && previews[0].height === previews[1].height;
  useEffect(() => { if (mode === 'Разница' && !differenceAllowed && !loading) setMode('Шторка'); }, [mode, differenceAllowed, loading]);
  const same = pair?.identical === true || !!b && [a, b].every(ref => { const o = file.origins.find(o => o.ref === ref); return o?.wins || o?.sameAsWinner === true; });
  const pixelScale = (p: TexturePreview) => mode === '1:1' ? p.info.width / Math.max(...previews.map(p => p.info.width), 1) : 1;
  const image = (p: TexturePreview, index: number) => p.url ? <img crossOrigin="anonymous" draggable={false} src={p.url} alt={index ? 'Копия B' : 'Копия A'} onError={() => setError('Превью устарело или недоступно. Обновите превью.')} style={{ width: `${100 * pixelScale(p)}%`, height: mode === '1:1' ? `${100 * p.info.height / Math.max(...previews.map(p => p.info.height), 1)}%` : '100%', objectFit: 'contain' }} /> : <p>Нет изображения · {p.info.formatLabel}</p>;
  return <section className="vd-preview vd-texture" aria-label="Просмотр текстуры">
    <div className="vd-preview-tools" role="group" aria-label="Каналы текстуры">{(['rgb', 'rgba', 'alpha', 'r', 'g', 'b', ...(normal ? ['relief'] : [])] as TextureView[]).map(v => <button key={v} aria-pressed={view === v} onClick={() => setView(v)}>{v === 'alpha' ? normal ? 'Блеск' : 'Альфа' : v === 'relief' ? 'Рельеф' : v.toUpperCase()}</button>)}</div>
    {normal && <p className="vd-preview-note">Карта нормалей: цвета задают направления рельефа. Альфа-канал задаёт силу блеска.</p>}
    {b && <div className="vd-preview-tools" role="group" aria-label="Способ сравнения">{['Шторка', 'Рядом', 'Разница', '1:1'].map(v => <button key={v} aria-pressed={mode === v} disabled={v === 'Разница' && !differenceAllowed} title={v === 'Разница' && !differenceAllowed ? 'Разница доступна при одинаковых размерах и пропорциях' : v === '1:1' ? '1:1 по пикселям — настоящая разница размеров' : undefined} onClick={() => setMode(v)}>{v}</button>)}</div>}
    {pair && <p className="vd-preview-summary">{pair.summary}</p>}
    {pair?.sizesDiffer && <p className="vd-preview-note">Размеры разные. Для шторки обе показаны в одном размере; «1:1» покажет настоящую разницу.</p>}
    {pair?.aspectDiffers && <p className="vd-preview-note">Пропорции разные — картинки могут не совпасть по раскладке.</p>}
    {same ? <p className="vd-identical">Копии одинаковые — неважно, какая победит</p> : <>
      {error ? <p role="alert" className="vd-preview-note">{error} <button onClick={() => setRetry(v => v + 1)}>Обновить превью</button></p> : loading ? <p className="vd-preview-note" role="status">Готовим текстуру…</p> : previews.length > 0 && <>
        <div ref={stage} className={`vd-image-stage vd-checker ${b && mode === 'Рядом' ? 'vd-side' : ''}`} data-mode={mode} onPointerDown={e => { if (zoom <= 1 || (e.target as HTMLElement).tagName === 'INPUT') return; drag.current = { x: e.clientX, y: e.clientY, px: pan.x, py: pan.y }; e.currentTarget.setPointerCapture(e.pointerId); }} onPointerMove={e => { if (drag.current) setPan({ x: drag.current.px + (e.clientX - drag.current.x) / zoom, y: drag.current.py + (e.clientY - drag.current.y) / zoom }); }} onPointerUp={() => { drag.current = null; }} onPointerCancel={() => { drag.current = null; }}>
          {mode === 'Разница' && differenceAllowed ? <Difference a={previews[0]} b={previews[1]} /> : <div className="vd-zoom-space" style={{ transform: `scale(${zoom}) translate(${pan.x}px, ${pan.y}px)` }}>
            <div className="vd-image-copy">{image(previews[0], 0)}</div>
            {b && previews[1] && <div className="vd-image-copy vd-image-b" style={mode === 'Шторка' ? { clipPath: `inset(0 0 0 ${split}%)` } : undefined}>{image(previews[1], 1)}</div>}
          </div>}
          {b && mode === 'Шторка' && <><i className="vd-curtain-line" style={{ left: `${split}%` }} /><input className="vd-curtain" type="range" min="0" max="100" value={split} aria-label="Шторка сравнения" onChange={e => setSplit(Number(e.target.value))} /></>}
          {b && mode !== 'Разница' && <div className="vd-ab-labels"><span>A</span><span>B</span></div>}
        </div>
        <div className="vd-preview-tools"><label>Масштаб <select aria-label="Масштаб текстуры" value={zoom} onChange={e => { setZoom(Number(e.target.value)); setPan({ x: 0, y: 0 }); }}><option value="1">Вписать</option><option value="2">200%</option><option value="4">400%</option></select></label><button onClick={() => { setZoom(1); setPan({ x: 0, y: 0 }); }}>Сбросить вид</button>{zoom > 1 && <span>Перетаскивайте для сдвига · A и B синхронно</span>}</div>
      </>}
    </>}
    <div className="vd-texture-metadata">{previews.map((p, i) => <TextureMetadata key={i} preview={p} />)}</div>
  </section>;
}

export function VDataFileDetails({ path, generation, onShowMod }: { path: string; generation?: number; onShowMod: (name: string) => void }) {
  const { run, setToast, mods } = useApp();
  const [file, setFile] = useState<FileOrigins | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [a, setA] = useState(''), [b, setB] = useState<string | null>(null);
  const [actionRef, setActionRef] = useState('');
  const [revision, setRevision] = useState(0);
  const request = useRef(0);
  const sources = useRef<HTMLElement>(null);
  useEffect(() => {
    const id = ++request.current; setFile(null); setError(''); setBusy(false);
    void api.getFileOrigins(path).then(result => { if (request.current !== id) return; setFile(result); setA(result.origins[0]?.ref ?? ''); setB(result.origins[1]?.ref ?? null); setActionRef(result.origins[0]?.ref ?? ''); }).catch(e => { if (request.current === id) setError(message(e)); });
    return () => { request.current++; };
  }, [path, generation, revision]);
  const compare = async () => {
    const id = request.current; setBusy(true); setError('');
    try { const result = await api.compareOrigins(path); if (request.current === id) setFile(result); }
    catch (e) { if (request.current === id) setError(message(e)); }
    finally { if (request.current === id) setBusy(false); }
  };
  const selected = file?.origins.find(o => o.ref === actionRef);
  return <div className="vd-file-details" data-testid="vdata-details">
    <header className="vd-detail-heading"><span className="eyebrow">ИТОГОВЫЙ ФАЙЛ</span><h2>{path.split(/[\\/]/).slice(-1)[0]}</h2><code>{path}</code></header>
    {error && <p className="vd-error" role="alert">{error} <button className="button small-button" onClick={() => setRevision(v => v + 1)}>Повторить</button></p>}
    {!file && !error && <p role="status">Читаем источники…</p>}
    {file && <>
      {file.note && <p className="vd-note">{file.note}</p>}
      <DedupFileHint path={path} modId={file.origins.find(o => o.wins)?.modId ?? null} />
      {file.preview && <button className="vd-source-jump" onClick={() => sources.current?.scrollIntoView({ block: 'start' })}>{file.origins.length} источника · побеждает «{file.origins[0]?.archive || file.origins[0]?.name}» · Источники и действия ↓</button>}
      {file.preview && file.origins.length > 1 && <div className="vd-pickers"><Dropdown label="Копия A" value={a} options={file.origins.map(o => ({ value: o.ref, label: `A: ${o.archive || o.name}${o.wins ? ' · побеждает' : ''}`, disabled: o.ref === b }))} onChange={setA} /><Dropdown label="Копия B" value={b ?? ''} options={file.origins.map(o => ({ value: o.ref, label: `B: ${o.archive || o.name}${o.wins ? ' · побеждает' : ''}`, disabled: o.ref === a }))} onChange={setB} /></div>}
      {file.preview === 'texture' && a && <TextureViewer key={file.path} file={file} a={a} b={b} revision={revision} />}
      {file.preview === 'mesh' && a && <Suspense fallback={<p role="status">Загружаем 3D-просмотр…</p>}><MeshViewer key={`${file.path}:${a}:${b}`} path={file.path} a={a} b={b} labels={[file.origins.find(o => o.ref === a)?.name ?? 'A', file.origins.find(o => o.ref === b)?.name ?? 'B']} /></Suspense>}
      <section className="vd-sources" ref={sources}><h3>Источники и действия</h3>
      <div className="vd-origins" aria-label="Источники файла">{file.origins.map(o => <button key={o.ref} className={`vd-origin ${actionRef === o.ref ? 'selected' : ''}`} aria-pressed={actionRef === o.ref} onClick={() => setActionRef(o.ref)}>
        <Layers size={16} /><span><strong>{o.kind === 'archive' ? `архив ${o.archive}` : o.name}</strong><span>{o.wins ? <b className="vd-wins">побеждает</b> : 'перекрыт'} · {dataSize(o.sizeBytes)}{o.packed ? ' · сжат' : ''}{o.sameAsWinner !== null && <> · <b>{o.sameAsWinner ? 'такой же' : 'отличается'}</b></>}</span>{o.kind === 'archive' && <span>{o.name} · {o.loadedBy ? `загружает ${o.loadedBy}` : 'загружает список INI'}</span>}</span>
      </button>)}</div>
      <div className="vd-actions"><button className="button small-button" disabled={selected?.modId == null} onClick={() => { if (selected) { const name = mods.find(m => m.id === selected.modId)?.name ?? selected.name; onShowMod(name); } }}><Search size={14} />Показать в моде</button><button className="button small-button" disabled={!selected} onClick={() => void run(async () => { await api.revealVDataFile(path, actionRef); if (!('__TAURI_INTERNALS__' in window)) setToast('Демо: в настольной версии откроется папка выбранной копии'); })}><FolderOpen size={14} />Открыть папку</button>{selected?.kind === 'mod' && selected.modId != null && <button className="button small-button" data-testid="vd-hide" title="MO2: файл получит приписку .mohidden — игра его не увидит; вернуть можно в меню мода «Скрытые файлы…»" onClick={() => void run(async () => { const result = await api.setFilesHidden([{ modId: selected.modId!, path }], true); setToast(result.message); setRevision(v => v + 1); })}><EyeOff size={14} />Скрыть в этом моде</button>}<button className="button small-button" onClick={() => void run(async () => { await navigator.clipboard.writeText(path); setToast('Путь в Data скопирован'); })}><Copy size={14} />Скопировать путь</button><button className="button small-button" disabled={busy || file.origins.length < 2} onClick={() => void compare()}>{busy ? 'Сравниваем…' : 'Сравнить содержимое'}</button></div>
      {selected?.kind === 'archive' && selected.archive && <button className="button small-button" onClick={() => openArchiveEntry(selected.archive!, selected.modId, path)}>Показать в архиве</button>}
      </section>
      {!file.preview && <p className="vd-note">Для этого типа файла доступен список источников и сравнение содержимого.</p>}
    </>}
  </div>;
}

export function VDataCompareModal({ path, onClose, onShowMod }: { path: string; onClose: () => void; onShowMod: (name: string) => void }) {
  const [generation, setGeneration] = useState<number>();
  useEffect(() => api.onVData(s => setGeneration(s.generation)), []);
  return <Modal title="Сравнение файла" subtitle="КОНФЛИКТЫ НАГЛЯДНО" wide className="vd-modal" onClose={onClose}><VDataFileDetails path={path} generation={generation} onShowMod={onShowMod} /></Modal>;
}
