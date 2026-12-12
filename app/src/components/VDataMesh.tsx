import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { api } from '../api';
import type { MeshPreview } from '../api/contract';
import { dataNumber } from './VDataPreview';

const hasGeometry = (preview: MeshPreview) => !!preview.geometryUrl && preview.parts.length > 0;

export default function VDataMesh({ path, a, b, labels, provided }: { path: string; a: string; b: string | null; labels: string[]; provided?: MeshPreview[] }) {
  const mount = useRef<HTMLDivElement>(null);
  const [previews, setPreviews] = useState<MeshPreview[]>([]);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const [loading, setLoading] = useState(true);
  const [wireframe, setWireframe] = useState(false);
  const [textured, setTextured] = useState(true);
  const settings = useRef({ wireframe, textured }); settings.current = { wireframe, textured };
  const update = useRef<() => void>(() => {}), reset = useRef<() => void>(() => {});
  useEffect(() => { update.current(); }, [wireframe, textured]);
  useEffect(() => {
    let active = true;
    const abort = new AbortController(), dispose: (() => void)[] = [];
    setError(''); setLoading(true); setPreviews([]);
    void (async () => {
      const results = provided ?? await Promise.all([api.getMeshPreview(path, a), ...(b ? [api.getMeshPreview(path, b)] : [])]);
      if (!active || !mount.current) return;
      setPreviews(results);
      if (!results.some(hasGeometry)) { setLoading(false); return; }
      // Probe before constructing the renderer, so lack of WebGL has a quiet, readable fallback.
      const canvas = document.createElement('canvas');
      const context = canvas.getContext('webgl2', { antialias: true });
      if (!context) throw new Error('3D-просмотр недоступен в этом окне');
      const renderer = new THREE.WebGLRenderer({ canvas, context, antialias: true });
      dispose.push(() => { renderer.dispose(); renderer.forceContextLoss(); canvas.remove(); });
      renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
      mount.current.append(canvas); canvas.setAttribute('aria-label', '3D: общая камера для копий A и B'); canvas.dataset.testid = 'vdata-mesh-canvas';
      const camera = new THREE.PerspectiveCamera(40, 1, .01, 100000);
      const controls = new OrbitControls(camera, canvas); controls.enableDamping = false; controls.screenSpacePanning = true;
      dispose.push(() => controls.dispose());
      const scenes: THREE.Scene[] = [], materials: { material: THREE.MeshStandardMaterial; map: THREE.Texture | null }[] = [], wires: THREE.LineSegments[] = [];
      const union = new THREE.Box3();
      const buffers = await Promise.all(results.map(async r => {
        if (!r.geometryUrl) return null;
        const response = await fetch(r.geometryUrl, { signal: abort.signal });
        if (!response.ok) throw new Error(response.status === 410 ? 'Превью устарело. Выберите файл снова.' : 'Не удалось загрузить геометрию');
        return response.arrayBuffer();
      }));
      if (!active) return;
      const width = () => Math.max(1, mount.current?.clientWidth ?? 1), height = () => Math.max(1, mount.current?.clientHeight ?? 1);
      const render = () => {
        if (!active) return;
        const w = width(), h = height(); renderer.setSize(w, h, false); renderer.setScissorTest(true);
        for (let i = 0; i < scenes.length; i++) {
          const left = Math.floor(i * w / scenes.length), right = Math.floor((i + 1) * w / scenes.length);
          camera.aspect = (right - left) / h; camera.updateProjectionMatrix();
          renderer.setViewport(left, 0, right - left, h); renderer.setScissor(left, 0, right - left, h); renderer.render(scenes[i], camera);
        }
      };
      const loader = new THREE.TextureLoader(); loader.setCrossOrigin('anonymous');
      for (let index = 0; index < results.length; index++) {
        const result = results[index], buffer = buffers[index], scene = new THREE.Scene(); scene.background = new THREE.Color('#17181e');
        scene.add(new THREE.HemisphereLight(0xc9d5ff, 0x554637, 2.4));
        const light = new THREE.DirectionalLight(0xffead1, 3); light.position.set(3, 6, 4); scene.add(light);
        const root = new THREE.Group(); root.rotation.x = -Math.PI / 2; scene.add(root);
        if (buffer) for (const part of result.parts) {
          const geometry = new THREE.BufferGeometry(); dispose.push(() => geometry.dispose());
          const floats = (range: [number, number], components: number) => {
            if (range[0] % 4 || range[1] % (4 * components) || range[0] < 0 || range[1] < 0 || range[0] + range[1] > buffer.byteLength) throw new Error('Некорректный диапазон геометрии');
            return new THREE.BufferAttribute(new Float32Array(buffer, range[0], range[1] / 4), components);
          };
          geometry.setAttribute('position', floats(part.positions, 3));
          if (part.normals) geometry.setAttribute('normal', floats(part.normals, 3));
          if (part.uvs) geometry.setAttribute('uv', floats(part.uvs, 2));
          const [start, length] = part.indices;
          if (start % 4 || length % 12 || start < 0 || length < 0 || start + length > buffer.byteLength) throw new Error('Некорректные индексы геометрии');
          geometry.setIndex(new THREE.BufferAttribute(new Uint32Array(buffer, start, length / 4), 1));
          if (!part.normals) geometry.computeVertexNormals();
          const material = new THREE.MeshStandardMaterial({ color: part.diffuse?.url ? 0xffffff : 0xb8a2c9,
            roughness: .85, side: part.doubleSided ? THREE.DoubleSide : THREE.FrontSide, transparent: part.alpha === 'blend', alphaTest: part.alpha === 'test' ? (part.alphaThreshold ?? 128) / 255 : 0 });
          dispose.push(() => material.dispose());
          const entry = { material, map: null as THREE.Texture | null }; materials.push(entry);
          if (part.diffuse?.url) {
            const texture = loader.load(part.diffuse.url, t => { if (!active) { t.dispose(); return; } t.colorSpace = THREE.SRGBColorSpace; entry.map = t; material.map = settings.current.textured ? t : null; material.needsUpdate = true; render(); }, undefined, () => { if (active) setError('Не удалось загрузить текстуру меша. Геометрия показана без неё.'); });
            dispose.push(() => texture.dispose());
          }
          const mesh = new THREE.Mesh(geometry, material); root.add(mesh);
          const wire = new THREE.LineSegments(new THREE.WireframeGeometry(geometry), new THREE.LineBasicMaterial({ color: 0xe3c3ff, transparent: true, opacity: .7, depthTest: false }));
          wire.visible = settings.current.wireframe; wires.push(wire); root.add(wire); dispose.push(() => { wire.geometry.dispose(); (wire.material as THREE.Material).dispose(); });
        }
        root.updateMatrixWorld(true); union.union(new THREE.Box3().setFromObject(root));
        scenes.push(scene);
      }
      const center = union.isEmpty() ? new THREE.Vector3() : union.getCenter(new THREE.Vector3());
      const radius = union.isEmpty() ? 2 : Math.max(.1, union.getSize(new THREE.Vector3()).length() / 2);
      camera.near = Math.max(.001, radius / 1000); camera.far = radius * 1000;
      controls.minDistance = radius * .05; controls.maxDistance = radius * 50;
      reset.current = () => { controls.target.copy(center); camera.position.copy(center).add(new THREE.Vector3(1.5, 1, 1.8).normalize().multiplyScalar(radius / Math.sin(THREE.MathUtils.degToRad(20)) * 1.15)); controls.update(); render(); };
      update.current = () => { wires.forEach(w => { w.visible = settings.current.wireframe; }); materials.forEach(e => { e.material.map = settings.current.textured ? e.map : null; e.material.needsUpdate = true; }); render(); };
      controls.addEventListener('change', render);
      const observer = new ResizeObserver(render); observer.observe(mount.current); dispose.push(() => observer.disconnect());
      const lost = (e: Event) => { e.preventDefault(); if (active) setError('3D-просмотр недоступен: потеряно соединение с видеокартой. Откройте файл снова.'); };
      canvas.addEventListener('webglcontextlost', lost); dispose.push(() => canvas.removeEventListener('webglcontextlost', lost));
      reset.current(); setLoading(false);
    })().catch(e => { if (active && e.name !== 'AbortError') { setError(e instanceof Error ? e.message : String(e)); setLoading(false); } });
    return () => { active = false; abort.abort(); update.current = () => {}; reset.current = () => {}; dispose.reverse().forEach(fn => fn()); };
  }, [path, a, b, attempt, provided]);
  return <section className="vd-preview vd-mesh" aria-label="Просмотр меша">
    <div className="vd-preview-tools"><button aria-pressed={wireframe} onClick={() => setWireframe(v => !v)}>Каркас</button><button aria-pressed={!textured} onClick={() => setTextured(v => !v)}>Без текстур</button><button onClick={() => reset.current()}>Сбросить вид</button><span>Вращайте мышью · колесо — масштаб · Z вверх</span></div>
    {loading && <p className="vd-preview-note" role="status">Готовим 3D…</p>}{error && <p className="vd-preview-note" role="status">{error} <button onClick={() => setAttempt(v => v + 1)}>Повторить 3D</button></p>}
    <div className="vd-mesh-labels">{labels.slice(0, b ? 2 : 1).map((label, i) => <span key={i}>{i ? 'B' : 'A'} · {label}</span>)}</div>
    <div className="vd-mesh-stage" ref={mount} hidden={!previews.some(hasGeometry)} />
    <div className="vd-mesh-info">{previews.map((preview, i) => <div key={i}><strong>{i ? 'B' : 'A'} · {preview.info.format.toUpperCase()} (BS {preview.info.bsVersion})</strong><p>{dataNumber(preview.info.vertices)} вершин · {dataNumber(preview.info.triangles)} треугольников · {preview.info.parts} части</p>{preview.note && <p>{preview.note}</p>}{!hasGeometry(preview) && <p role="status">Эту модель не удалось показать: {[...new Set(preview.info.skipped.map(s => s.reason))].join('; ') || 'в файле нет видимой геометрии (маркер, коллизия или скелет)'}</p>}{preview.info.skipped.map(s => <p key={`${s.type}|${s.reason}`}>Пропущено: {s.type} ×{s.count} · {s.reason}</p>)}{preview.parts.some(p => p.skinned) && <p>Показан в исходной позе, без анимации.</p>}{preview.parts.filter(p => p.diffuse && !p.diffuse.resolvedPath).map(p => <p key={p.name}>Текстура «{p.diffuse!.path}» не найдена ни в модах, ни в архивах.</p>)}</div>)}</div>
  </section>;
}
