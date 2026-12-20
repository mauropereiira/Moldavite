import React, { useEffect, useState } from 'react';
import { Toast as ToastType } from '../../stores/toastStore';

const TOAST_EXIT_MS = 120;

interface ToastProps {
  toast: ToastType;
  onDismiss: (id: string) => void;
}

export const Toast: React.FC<ToastProps> = ({ toast, onDismiss }) => {
  const [isExiting, setIsExiting] = useState(false);
  const [isHovered, setIsHovered] = useState(false);
  const [hasFocus, setHasFocus] = useState(false);
  const isHeld = isHovered || hasFocus;
  const isSticky = !!toast.actions;

  useEffect(() => {
    if (isSticky || isHeld) return;
    const timer = setTimeout(() => {
      setIsExiting(true);
    }, toast.duration);

    return () => clearTimeout(timer);
  }, [isSticky, isHeld, toast.duration]);

  useEffect(() => {
    if (isExiting) {
      const timer = setTimeout(() => {
        onDismiss(toast.id);
      }, TOAST_EXIT_MS);

      return () => clearTimeout(timer);
    }
  }, [isExiting, onDismiss, toast.id]);

  const handleDismiss = () => {
    setIsExiting(true);
  };

  const isSuccess = toast.type === 'success';
  // Per-type accent colors; muted variant fills the background.
  const accent =
    toast.type === 'success'
      ? 'var(--success)'
      : toast.type === 'warning'
        ? 'var(--warning)'
        : 'var(--error)';
  const accentMuted =
    toast.type === 'success'
      ? 'var(--success-muted)'
      : toast.type === 'warning'
        ? 'var(--warning-muted)'
        : 'var(--error-muted)';

  return (
    <div
      className={`
        pointer-events-auto flex flex-col min-w-72 max-w-96
        rounded-md overflow-hidden
        ${isExiting ? 'toast-exit-new' : 'toast-enter-new'}
      `}
      style={{
        backgroundColor: accentMuted,
        border: '1px solid var(--border-default)',
        borderLeft: `4px solid ${accent}`,
        color: 'var(--text-primary)',
      }}
      role={isSuccess ? 'status' : 'alert'}
      onMouseEnter={() => setIsHovered(true)}
      onMouseLeave={() => setIsHovered(false)}
      onFocus={() => setHasFocus(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setHasFocus(false);
      }}
    >
      <div className="flex items-center p-3 px-4">
        <span
          className="w-5 h-5 mr-3 flex-shrink-0 flex items-center justify-center"
          style={{ color: accent }}
        >
          {isSuccess ? (
            <svg
              xmlns="http://www.w3.org/2000/svg"
              viewBox="0 0 20 20"
              fill="currentColor"
              className="w-5 h-5"
            >
              <path
                fillRule="evenodd"
                d="M16.704 4.153a.75.75 0 01.143 1.052l-8 10.5a.75.75 0 01-1.127.075l-4.5-4.5a.75.75 0 011.06-1.06l3.894 3.893 7.48-9.817a.75.75 0 011.05-.143z"
                clipRule="evenodd"
              />
            </svg>
          ) : (
            <svg
              xmlns="http://www.w3.org/2000/svg"
              viewBox="0 0 20 20"
              fill="currentColor"
              className="w-5 h-5"
            >
              <path
                fillRule="evenodd"
                d="M18 10a8 8 0 11-16 0 8 8 0 0116 0zm-8-5a.75.75 0 01.75.75v4.5a.75.75 0 01-1.5 0v-4.5A.75.75 0 0110 5zm0 10a1 1 0 100-2 1 1 0 000 2z"
                clipRule="evenodd"
              />
            </svg>
          )}
        </span>

        <span className="text-sm font-medium flex-1">
          {toast.message}
          {toast.actions && (
            <span className="flex gap-3 mt-2">
              {toast.actions.map((action) => (
                <button
                  key={action.label}
                  type="button"
                  onClick={() => {
                    setIsExiting(true);
                    action.onClick();
                  }}
                  className="pad-hover text-sm font-semibold underline focus-ring"
                  style={{ color: 'var(--text-primary)' }}
                >
                  {action.label}
                </button>
              ))}
            </span>
          )}
        </span>

        <button
          onClick={handleDismiss}
          className="ml-3 p-1 rounded transition-colors focus-ring"
          style={{ color: 'var(--text-secondary)' }}
          aria-label="Dismiss"
        >
          <svg
            xmlns="http://www.w3.org/2000/svg"
            viewBox="0 0 20 20"
            fill="currentColor"
            className="w-4 h-4"
          >
            <path d="M6.28 5.22a.75.75 0 00-1.06 1.06L8.94 10l-3.72 3.72a.75.75 0 101.06 1.06L10 11.06l3.72 3.72a.75.75 0 101.06-1.06L11.06 10l3.72-3.72a.75.75 0 00-1.06-1.06L10 8.94 6.28 5.22z" />
          </svg>
        </button>
      </div>

      {!isSticky && (
        <div className="h-1 w-full" style={{ backgroundColor: 'var(--border-muted)' }}>
          {!isHeld && (
            <div
              className="h-full toast-progress-bar"
              style={
                {
                  backgroundColor: accent,
                  '--duration': `${toast.duration}ms`,
                } as React.CSSProperties
              }
            />
          )}
        </div>
      )}
    </div>
  );
};
