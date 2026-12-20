/**
 * Shared viewport-aware surface for pointer-positioned sidebar menus. Portaling
 * keeps fixed coordinates independent of sidebar transforms and clipping.
 */
import { useLayoutEffect, useRef, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { applyImpactOrigin, type ImpactPoint } from '@/lib/impactOrigin';
import { isMobilePlatform } from '@/lib/platform';
import { menuItems, moveMenuFocus } from '@/components/ui/menuKeyboard';

interface Size {
  width: number;
  height: number;
}

const EDGE = 8;

export function fitContextMenuPosition(
  point: ImpactPoint,
  menu: Size,
  viewport: Size
): ImpactPoint {
  let x = point.x;
  let y = point.y;

  if (x + menu.width + EDGE > viewport.width && point.x - menu.width >= EDGE) {
    x = point.x - menu.width;
  }
  if (y + menu.height + EDGE > viewport.height && point.y - menu.height >= EDGE) {
    y = point.y - menu.height;
  }

  return {
    x: Math.max(EDGE, Math.min(x, viewport.width - menu.width - EDGE)),
    y: Math.max(EDGE, Math.min(y, viewport.height - menu.height - EDGE)),
  };
}

interface ContextMenuSurfaceProps {
  position: ImpactPoint;
  onClose: () => void;
  children: ReactNode;
}

export function ContextMenuSurface({ position, onClose, children }: ContextMenuSurfaceProps) {
  const surfaceRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const surface = surfaceRef.current;
    if (!surface) return;

    const place = () => {
      const fitted = fitContextMenuPosition(
        position,
        { width: surface.offsetWidth, height: surface.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight }
      );
      surface.style.left = `${fitted.x}px`;
      surface.style.top = `${fitted.y}px`;
      if (isMobilePlatform()) {
        surface.style.left = `clamp(calc(var(--safe-left) + ${EDGE}px), ${fitted.x}px, calc(100vw - var(--safe-right) - ${surface.offsetWidth + EDGE}px))`;
        surface.style.top = `clamp(calc(var(--safe-top) + ${EDGE}px), ${fitted.y}px, calc(var(--app-height) - var(--safe-bottom) - ${surface.offsetHeight + EDGE}px))`;
      }
    };
    const closeOnOutsideScroll = (event: Event) => {
      if (event.target === surface) return;
      onClose();
    };

    // Capture, so Escape closes the menu and not the Index or dialog under it.
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };

    place();
    applyImpactOrigin(surface, position);
    window.addEventListener('resize', place);
    window.addEventListener('scroll', closeOnOutsideScroll, true);
    document.addEventListener('keydown', closeOnEscape, true);
    return () => {
      window.removeEventListener('resize', place);
      window.removeEventListener('scroll', closeOnOutsideScroll, true);
      document.removeEventListener('keydown', closeOnEscape, true);
    };
  }, [onClose, position]);

  // A layout effect, so focus goes back before a dialog the chosen item opens takes it.
  useLayoutEffect(() => {
    const surface = surfaceRef.current;
    // A phone has no arrow keys, and moving focus there would drop its keyboard.
    if (!surface || isMobilePlatform()) return;
    const opener = document.activeElement as HTMLElement | null;
    (menuItems(surface)[0] ?? surface).focus({ preventScroll: true });
    return () => {
      const current = document.activeElement;
      if (!current || current === document.body || surface.contains(current)) {
        opener?.focus?.({ preventScroll: true });
      }
    };
  }, []);

  return createPortal(
    <div
      ref={surfaceRef}
      role="menu"
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key === 'Tab') {
          event.preventDefault();
          onClose();
        } else if (moveMenuFocus(event.currentTarget, event.key)) {
          event.preventDefault();
        }
      }}
      // The flex column is required for WebKit shrink-to-fit sizing when a
      // menu contains both full-width actions and a plain separator.
      className="sidebar-context-menu fixed z-[9999] flex flex-col py-1 min-w-[160px] modal-content-enter impact-surface"
      style={{
        left: position.x,
        top: position.y,
      }}
      onClick={(event) => event.stopPropagation()}
    >
      {children}
    </div>,
    document.body
  );
}
