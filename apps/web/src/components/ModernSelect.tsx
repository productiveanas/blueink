import { useEffect, useId, useRef, useState } from 'react';
import { Check, ChevronDown } from 'lucide-react';

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  description?: string;
  badge?: string;
}

interface ModernSelectProps<T extends string = string> {
  id?: string;
  label?: string;
  value: T;
  options: SelectOption<T>[];
  onChange: (value: T) => void;
  placeholder?: string;
  compact?: boolean;
  disabled?: boolean;
}

export function ModernSelect<T extends string = string>({
  id,
  label,
  value,
  options,
  onChange,
  placeholder = 'Select an option',
  compact = false,
  disabled = false,
}: ModernSelectProps<T>) {
  const autoId = useId();
  const triggerId = id || autoId;
  const listboxId = `${autoId}-listbox`;
  const [open, setOpen] = useState(false);
  const [openUpward, setOpenUpward] = useState(false);
  const [activeIdx, setActiveIdx] = useState(() => Math.max(0, options.findIndex((o) => o.value === value)));
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  const selected = options.find((o) => o.value === value);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (ev: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(ev.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === 'Escape') {
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener('mousedown', onDocClick);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDocClick);
      document.removeEventListener('keydown', onKey);
    };
  }, [open]);

  const toggleOpen = () => {
    if (disabled) return;
    if (!open && triggerRef.current) {
      const rect = triggerRef.current.getBoundingClientRect();
      const spaceBelow = window.innerHeight - rect.bottom;
      setOpenUpward(spaceBelow < 220 && rect.top > 220);
      setActiveIdx(Math.max(0, options.findIndex((o) => o.value === value)));
    }
    setOpen((v) => !v);
  };

  const handleKeyDown = (ev: React.KeyboardEvent) => {
    if (disabled) return;
    if (!open && (ev.key === 'ArrowDown' || ev.key === 'ArrowUp' || ev.key === 'Enter' || ev.key === ' ')) {
      ev.preventDefault();
      toggleOpen();
      return;
    }
    if (!open) return;
    if (ev.key === 'ArrowDown') {
      ev.preventDefault();
      setActiveIdx((i) => Math.min(options.length - 1, i + 1));
    } else if (ev.key === 'ArrowUp') {
      ev.preventDefault();
      setActiveIdx((i) => Math.max(0, i - 1));
    } else if (ev.key === 'Home') {
      ev.preventDefault();
      setActiveIdx(0);
    } else if (ev.key === 'End') {
      ev.preventDefault();
      setActiveIdx(options.length - 1);
    } else if (ev.key === 'Enter' || ev.key === ' ') {
      ev.preventDefault();
      const opt = options[activeIdx];
      if (opt) {
        onChange(opt.value);
        setOpen(false);
        triggerRef.current?.focus();
      }
    }
  };

  return (
    <div ref={rootRef} className={`modern-select ${open ? 'is-open' : ''} ${compact ? 'is-compact' : ''}`}>
      {label && (
        <label htmlFor={triggerId} className="modern-select-label">
          {label}
        </label>
      )}
      <button
        ref={triggerRef}
        id={triggerId}
        type="button"
        disabled={disabled}
        role="combobox"
        aria-expanded={open}
        aria-controls={listboxId}
        aria-haspopup="listbox"
        className="modern-select-trigger"
        onClick={toggleOpen}
        onKeyDown={handleKeyDown}
      >
        <span className="modern-select-value">{selected?.label || placeholder}</span>
        <ChevronDown size={15} className="modern-select-chevron" aria-hidden="true" />
      </button>

      {open && (
        <ul
          id={listboxId}
          role="listbox"
          className={`modern-select-menu ${openUpward ? 'upward' : ''}`}
          aria-labelledby={triggerId}
        >
          {options.map((opt, idx) => {
            const isSelected = opt.value === value;
            const isActive = idx === activeIdx;
            return (
              <li
                key={opt.value}
                role="option"
                aria-selected={isSelected}
                className={`modern-select-option ${isSelected ? 'selected' : ''} ${isActive ? 'active' : ''}`}
                onMouseEnter={() => setActiveIdx(idx)}
                onClick={() => {
                  onChange(opt.value);
                  setOpen(false);
                  triggerRef.current?.focus();
                }}
              >
                <div className="modern-select-opt-text">
                  <div className="modern-select-opt-row">
                    <span className="modern-select-opt-label">{opt.label}</span>
                    {opt.badge && <span className="modern-select-badge">{opt.badge}</span>}
                  </div>
                  {opt.description && <span className="modern-select-opt-desc">{opt.description}</span>}
                </div>
                {isSelected && <Check size={15} className="modern-select-check" aria-hidden="true" />}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
