import { AlertCircle, CheckCircle2, Info, Loader2, X } from 'lucide-react';

export type ToastTone = 'info' | 'success' | 'error' | 'loading';

export interface ToastItem {
  id: string;
  message: string;
  tone: ToastTone;
  actionLabel?: string;
  onAction?: () => void;
}

interface ToastHostProps {
  toasts: ToastItem[];
  variant: 'desktop' | 'mobile';
  onDismiss: (id: string) => void;
}

export function ToastHost({ toasts, variant, onDismiss }: ToastHostProps) {
  if (!toasts.length) return null;

  return (
    <div
      className={`toast-stack ${variant === 'mobile' ? 'is-mobile' : 'is-desktop'}`}
      role="region"
      aria-label="Notifications"
      aria-live="polite"
    >
      {toasts.map((t) => (
        <div key={t.id} className={`toast-card tone-${t.tone}`} role="status">
          <span className="toast-icon" aria-hidden="true">
            {t.tone === 'success' && <CheckCircle2 size={16} />}
            {t.tone === 'error' && <AlertCircle size={16} />}
            {t.tone === 'loading' && <Loader2 size={16} className="bi-spin" />}
            {t.tone === 'info' && <Info size={16} />}
          </span>
          <span className="toast-message">{t.message}</span>
          {t.actionLabel && t.onAction && (
            <button
              type="button"
              className="toast-action"
              onClick={() => {
                t.onAction?.();
                onDismiss(t.id);
              }}
            >
              {t.actionLabel}
            </button>
          )}
          <button
            type="button"
            className="toast-dismiss"
            aria-label="Dismiss notification"
            onClick={() => onDismiss(t.id)}
          >
            <X size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}
