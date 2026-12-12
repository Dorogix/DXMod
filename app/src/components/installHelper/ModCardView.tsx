import { BookOpen, CheckCircle2, RefreshCw, Shirt } from 'lucide-react';
import type { ModCard, RegenToolKind } from '../../api/contract';

const REGEN_LABEL: Record<RegenToolKind, string> = {
  pandora: 'Pandora',
  bodyslide: 'BodySlide',
  lod: 'LOD',
  synthesis: 'Synthesis',
};

export function ModCardView({
  card,
  onRegen,
}: {
  card: ModCard;
  onRegen?(tool: RegenToolKind): void;
}) {
  const rebuildTools = Array.from(new Set(card.rebuild));

  return (
    <section className="ih-root ih-mod-card" aria-label={`Памятка для ${card.mod}`}>
      <header className="ih-mod-card__header">
        <BookOpen size={19} aria-hidden="true" />
        <h2>Памятка после установки</h2>
        <span className="ih-mod-card__mod">{card.mod}</span>
      </header>

      {card.version !== null && (
        <div className="ih-mod-card__version">
          <CheckCircle2 size={17} aria-hidden="true" />
          <span>Версия {card.version} записана</span>
        </div>
      )}

      {card.howToStart.length > 0 && (
        <section className="ih-mod-card__section">
          <h3>Как начать</h3>
          {card.howToStart.map((item, index) => (
            <p key={`${index}-${item}`}>{item}</p>
          ))}
        </section>
      )}

      {card.beforeUninstall.length > 0 && (
        <section className="ih-mod-card__section">
          <h3>Перед удалением</h3>
          {card.beforeUninstall.map((item, index) => (
            <p key={`${index}-${item}`}>{item}</p>
          ))}
        </section>
      )}

      {card.newGame.length > 0 && (
        <section className="ih-mod-card__section">
          <h3>Новая игра</h3>
          {card.newGame.map((item, index) => (
            <p key={`${index}-${item}`}>{item}</p>
          ))}
        </section>
      )}

      {rebuildTools.length > 0 && (
        <section className="ih-mod-card__section ih-mod-card__section--rebuild">
          <h3>Не забудьте пересобрать</h3>
          <div className="ih-mod-card__tools">
            {rebuildTools.map((tool) => {
              const Icon = tool === 'bodyslide' ? Shirt : RefreshCw;
              return (
                <button
                  type="button"
                  className="button small-button ih-mod-card__tool"
                  key={tool}
                  disabled={!onRegen}
                  onClick={() => onRegen?.(tool)}
                >
                  <Icon size={15} aria-hidden="true" />
                  {REGEN_LABEL[tool]}
                </button>
              );
            })}
          </div>
        </section>
      )}
    </section>
  );
}
