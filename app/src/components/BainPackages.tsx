import { useState } from 'react';
import type { BainInfo } from '../api/contract';
import { formatBytes, plural } from '../format';
import '../MoreDialogs3.css';

type Props = {
  info: BainInfo;
  value: string[];
  onChange: (names: string[]) => void;
  disabled?: boolean;
};

/** MO2 parity part 3 stage 2: the BAIN packages block of the installer. Written by ChatGPT (brief 59), fixes by the lead. */
export function BainPackages({ info, value, onChange, disabled = false }: Props) {
  const [readmeOpen, setReadmeOpen] = useState(false);
  const selected = new Set(value);
  const selectedPackages = info.packages.filter((item) => selected.has(item.name));
  const totalBytes = selectedPackages.reduce((sum, item) => sum + item.sizeBytes, 0);

  const toggle = (name: string, checked: boolean) => {
    const next = new Set(value);
    if (checked) next.add(name);
    else next.delete(name);
    onChange(info.packages.filter((item) => next.has(item.name)).map((item) => item.name));
  };

  return (
    <section className="bn-root" data-testid="bn-root">
      <div className="bn-heading">
        <strong>Части пакета BAIN</strong>
        <p className="bn-description">
          Выбранные части сливаются в мод по порядку: следующая перекрывает предыдущую.
          Части с 00 обычно обязательны.
        </p>
      </div>

      <div className="bn-actions">
        <button className="small-button" type="button" disabled={disabled}
          data-testid="bn-all" onClick={() => onChange(info.packages.map((item) => item.name))}>
          Выбрать всё
        </button>
        <button className="small-button" type="button" disabled={disabled}
          data-testid="bn-core"
          onClick={() => onChange(info.packages.filter((item) => item.name.startsWith('00')).map((item) => item.name))}>
          Только основа
        </button>
      </div>

      <div className="bn-list">
        {info.packages.map((item) => {
          const core = item.name.startsWith('00');
          return (
            <label className="bn-item" key={item.name} data-testid="bn-item" data-name={item.name}>
              <input type="checkbox" checked={selected.has(item.name)} disabled={disabled}
                aria-label={`Выбрать часть ${item.name}`}
                onChange={(event) => toggle(item.name, event.currentTarget.checked)} />
              <span className="bn-item-content">
                <span className="bn-item-top">
                  <strong className="bn-name">{item.name}</strong>
                  {core && <span className="bn-tag">основа</span>}
                  {item.previous && <span className="bn-tag bn-tag--previous">было в прошлый раз</span>}
                </span>
                <span className="bn-meta">
                  {item.files} {plural(item.files, 'файл', 'файла', 'файлов')} · {formatBytes(item.sizeBytes)}
                </span>
                {item.plugins.length > 0 && (
                  <span className="bn-plugins">Плагины: {item.plugins.join(', ')}</span>
                )}
              </span>
            </label>
          );
        })}
      </div>

      {selectedPackages.length === 0 && (
        <p className="bn-warning" role="alert">Отметьте хотя бы одну часть</p>
      )}

      {info.unsure.length > 0 && (
        <p className="bn-warning">
          {info.unsure.length === 1
            ? <>Папка {info.unsure[0]} не похожа на Data — её не будет в моде.
              Если она нужна, после установки положите её файлы в папку мода сами (меню мода → «Открыть папку»).</>
            : <>Папки {info.unsure.join(', ')} не похожи на Data — их не будет в моде.
              Если они нужны, после установки положите их файлы в папку мода сами (меню мода → «Открыть папку»).</>}
        </p>
      )}

      {info.ignored.length > 0 && (
        <p className="bn-ignored">Не части пакета: {info.ignored.join(', ')}</p>
      )}

      {info.readme && (
        <div className="bn-readme">
          <button className="small-button" type="button" disabled={disabled}
            aria-expanded={readmeOpen} onClick={() => setReadmeOpen((open) => !open)}>
            {readmeOpen ? 'Скрыть описание' : 'Описание пакета'}
          </button>
          {readmeOpen && <pre className="bn-readme-text">{info.readme}</pre>}
        </div>
      )}

      <div className="bn-total" data-testid="bn-total">
        Выбрано {selectedPackages.length} из {info.packages.length} · {formatBytes(totalBytes)}
      </div>
    </section>
  );
}
