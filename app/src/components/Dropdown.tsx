import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown } from "lucide-react";

export interface DropdownOption {
  value: string;
  label: string;
  hint?: string;
  icon?: ReactNode;
  badge?: string;
  disabled?: boolean;
  group?: string;
}

export function Dropdown({
  label,
  value,
  options,
  onChange,
  disabled,
  placeholder,
  icon,
  className = "",
  search,
}: {
  label: string;
  value?: string;
  options: DropdownOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
  placeholder?: string;
  icon?: ReactNode;
  className?: string;
  search?: { value: string; onChange: (value: string) => void; hint?: string };
}) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [position, setPosition] = useState({
    left: 0,
    top: 0,
    width: 300,
    maxHeight: 420,
    zoom: 1,
  });
  const typed = useRef({ text: "", time: 0 });
  const selected = options.find((option) => option.value === value);
  const show = () => {
    search?.onChange('');
    const rect = trigger.current!.getBoundingClientRect();
    const zoom =
      Number(
        getComputedStyle(document.documentElement).getPropertyValue(
          "--ui-scale",
        ),
      ) || 1;
    const width = Math.min(
      Math.max(
        rect.width,
        (className.includes("executables") ? 430 : 300) * zoom,
      ),
      innerWidth - 24,
    );
    const below = innerHeight - rect.bottom - 16;
    const above = rect.top - 16;
    const height = Math.min(
      (className.includes("folder-menu") ? 680 : 440) * zoom,
      Math.max(below, above),
    );
    setPosition({
      left: Math.max(12, Math.min(rect.left, innerWidth - width - 12)) / zoom,
      top:
        (below >= Math.min(320 * zoom, height)
          ? rect.bottom + 6
          : rect.top - height - 6) / zoom,
      width: width / zoom,
      maxHeight: height / zoom,
      zoom,
    });
    setActive(
      Math.max(
        0,
        options.findIndex(
          (option) => option.value === value && !option.disabled,
        ),
      ),
    );
    setOpen(true);
  };
  useEffect(() => {
    if (!open) {
      typed.current = { text: "", time: 0 };
      return;
    }
    const outside = (event: PointerEvent) => {
      if (
        !panel.current?.contains(event.target as Node) &&
        !trigger.current?.contains(event.target as Node)
      )
        setOpen(false);
    };
    const close = () => setOpen(false);
    document.addEventListener("pointerdown", outside);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", outside);
      window.removeEventListener("resize", close);
    };
  }, [open]);
  useEffect(() => {
    if (open)
      panel.current
        ?.querySelector(`[data-option-index="${active}"]`)
        ?.scrollIntoView({ block: "nearest" });
  }, [open, active]);
  const choose = (index: number) => {
    const option = options[index];
    if (!option || option.disabled) return;
    onChange(option.value);
    setOpen(false);
    trigger.current?.focus();
  };
  return (
    <div className={`dx-dropdown ${className}`}>
      <button
        ref={trigger}
        type="button"
        className="dropdown-trigger"
        role="combobox"
        aria-label={label}
        aria-controls={id}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-activedescendant={open ? `${id}-${active}` : undefined}
        disabled={disabled}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            if (open) event.stopPropagation();
            setOpen(false);
            return;
          }
          if (event.key === "Tab") {
            setOpen(false);
            return;
          }
          if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
            event.preventDefault();
            if (!open) {
              show();
              return;
            }
            const step = event.key === "ArrowUp" ? -1 : 1;
            let next =
              event.key === "Home"
                ? -1
                : event.key === "End"
                  ? options.length
                  : active;
            const direction = event.key === "End" ? -1 : step;
            for (let count = 0; count < options.length; count++) {
              next = (next + direction + options.length) % options.length;
              if (!options[next].disabled) {
                setActive(next);
                break;
              }
            }
          } else if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            if (open) choose(active);
            else show();
          } else if (
            event.key.length === 1 &&
            !event.ctrlKey &&
            !event.metaKey &&
            !event.altKey
          ) {
            event.preventDefault();
            const now = performance.now();
            const text =
              (now - typed.current.time < 800 ? typed.current.text : "") +
              event.key.toLocaleLowerCase();
            typed.current = { text, time: now };
            if (!open) show();
            const index = options.findIndex(
              (option) =>
                !option.disabled &&
                option.label.toLocaleLowerCase().startsWith(text),
            );
            if (index >= 0) setActive(index);
          }
        }}
      >
        {selected?.icon || icon}
        <span>{selected?.label || placeholder || label}</span>
        <ChevronDown size={14} />
      </button>
      {open &&
        createPortal(
          <div
            ref={panel}
            id={id}
            role="listbox"
            data-compact={className.includes("folder-menu") || undefined}
            aria-label={label}
            className={`dropdown-panel ${className.includes("stage-dropdown") ? "dark-dropdown" : ""}`}
            style={position}
          >
            {search && <div className="dropdown-search">
              <input aria-label={`Поиск · ${label}`} value={search.value} placeholder="Найти мод…"
                onChange={event => { search.onChange(event.target.value); setActive(0); }}
                onKeyDown={event => { if (event.key === 'Escape') { event.stopPropagation(); setOpen(false); trigger.current?.focus(); } }} />
              {search.hint && <small>{search.hint}</small>}
            </div>}
            {options.map((option, index) => (
              <div key={option.value}>
                {index > 0 && option.group !== options[index - 1].group && (
                  <div className="dropdown-separator" role="separator" />
                )}
                <button
                  type="button"
                  role="option"
                  id={`${id}-${index}`}
                  aria-selected={value === option.value}
                  aria-disabled={option.disabled}
                  data-option-index={index}
                  tabIndex={-1}
                  disabled={option.disabled}
                  title={option.hint}
                  className={`dropdown-option ${active === index ? "focused" : ""}`}
                  onPointerMove={() => {
                    if (!option.disabled) setActive(index);
                  }}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => choose(index)}
                >
                  {option.icon}
                  <span className="option-copy">
                    <span>{option.label}</span>
                    {option.hint && <small>{option.hint}</small>}
                  </span>
                  {option.badge && (
                    <small className="option-badge">{option.badge}</small>
                  )}
                  {value === option.value && <Check size={15} />}
                </button>
              </div>
            ))}
          </div>,
          document.body,
        )}
    </div>
  );
}
