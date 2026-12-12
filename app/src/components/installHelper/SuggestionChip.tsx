export function SuggestionChip({
  value,
  onAccept,
  disabled = false,
}: {
  value: string;
  onAccept(): void;
  disabled?: boolean;
}) {
  return (
    <div className="ih-root ih-suggestion">
      <span className="ih-suggestion__text">
        Предложено: <strong>{value}</strong>
      </span>
      <button
        type="button"
        className="button small-button ih-suggestion__accept"
        onClick={onAccept}
        disabled={disabled}
      >
        Принять
      </button>
    </div>
  );
}
