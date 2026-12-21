import React, {
  useState,
  useRef,
  useEffect,
  useCallback,
  useContext,
  useId,
  createContext,
} from 'react';
import { applyImpactOrigin, captureImpactOrigin } from '@/lib/impactOrigin';
import { moveMenuFocus } from './menuKeyboard';

/**
 * Closes the innermost open menu and every menu it was opened from. A choice
 * made in a menu nested inside another ends the whole interaction; leaving the
 * outer menu open kept it on screen under the toast the action raised.
 */
const DropdownCloseContext = createContext<(() => void) | null>(null);

export function useCloseMenus(): (() => void) | null {
  return useContext(DropdownCloseContext);
}

interface DropdownProps {
  trigger: React.ReactNode;
  children: React.ReactNode;
  position?: 'left' | 'right' | 'center';
  openDirection?: 'up' | 'down';
  className?: string;
  /**
   * Keep the menu's contents mounted, hidden, while it is closed. A menu
   * holding other menus needs this: their dialogs are portalled out but still
   * owned by them, and unmounting them on close would close the dialog a
   * choice had just opened.
   */
  keepMounted?: boolean;
}

export function Dropdown({
  trigger,
  children,
  position = 'left',
  openDirection = 'down',
  className = '',
  keepMounted = false,
}: DropdownProps) {
  const [isOpen, setIsOpen] = useState(false);
  const closeParent = useContext(DropdownCloseContext);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const triggerId = useId();
  const menuId = useId();
  // Focus left in a closed menu is lost: hand it back to what opened the menu.
  const close = useCallback(() => {
    if (document.getElementById(menuId)?.contains(document.activeElement)) {
      document.getElementById(triggerId)?.querySelector<HTMLElement>('button, [tabindex]')?.focus();
    }
    setIsOpen(false);
  }, [menuId, triggerId]);
  const closeMenus = useCallback(() => {
    close();
    closeParent?.();
  }, [close, closeParent]);
  const setMenu = useCallback(
    (node: HTMLDivElement | null) => {
      menuRef.current = node;
      if (isOpen) applyImpactOrigin(node);
    },
    [isOpen]
  );
  // A dialog opened from a menu item is portalled to <body>, outside this
  // menu's DOM but inside its React tree. A press in that dialog must not
  // close the menu, because closing it unmounts the dialog as well.
  const pressInTreeRef = useRef<Event | null>(null);

  useEffect(() => {
    const handleClickOutside = (event: MouseEvent) => {
      if (pressInTreeRef.current === event) return;
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setIsOpen(false);
      }
    };

    if (isOpen) {
      document.addEventListener('mousedown', handleClickOutside);
    }

    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
    };
  }, [isOpen]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      // Escape closes one menu at a time, innermost first.
      if (menuRef.current?.querySelector('[aria-haspopup][aria-expanded="true"]')) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    };

    if (isOpen) {
      document.addEventListener('keydown', handleKeyDown);
    }

    return () => {
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [isOpen, close]);

  const positionClasses = {
    left: 'left-0',
    right: 'right-0',
    center: 'left-1/2 -translate-x-1/2',
  };

  const directionClasses = openDirection === 'up' ? 'bottom-full mb-1' : 'top-full mt-1';

  const withCloseHandler = (nodes: React.ReactNode): React.ReactNode =>
    React.Children.map(nodes, (child) => {
      if (!React.isValidElement(child)) return child;

      if (child.type === React.Fragment) {
        return React.cloneElement(
          child,
          undefined,
          withCloseHandler((child.props as { children?: React.ReactNode }).children)
        );
      }

      // A filter box is not a choice. Closing the menu when it is clicked
      // would make it impossible to focus, let alone type in.
      if (child.type === DropdownSearch) return child;

      // Neither is a setting you are adjusting *before* you act. Anything
      // inside a static region keeps the menu open, including its descendants,
      // so picking a site leaves you looking at the button that publishes to it.
      if (child.type === DropdownStatic) return child;

      const clickable = child as React.ReactElement<{
        onClick?: React.MouseEventHandler<HTMLElement>;
      }>;
      return React.cloneElement(clickable, {
        onClick: (event) => {
          clickable.props.onClick?.(event);
          closeMenus();
        },
      });
    });

  return (
    <div
      ref={dropdownRef}
      className={`relative ${className}`}
      onMouseDownCapture={(event) => {
        pressInTreeRef.current = event.nativeEvent;
      }}
    >
      <div
        id={triggerId}
        onClick={(event) => {
          if (!isOpen) captureImpactOrigin(event.currentTarget);
          setIsOpen(!isOpen);
        }}
        aria-expanded={isOpen}
        aria-haspopup="menu"
        onKeyDown={(event) => {
          if (!isOpen || event.key !== 'ArrowDown' || !menuRef.current) return;
          event.preventDefault();
          event.stopPropagation();
          moveMenuFocus(menuRef.current, 'Home');
        }}
      >
        {trigger}
      </div>

      {(isOpen || keepMounted) && (
        <div
          ref={setMenu}
          id={menuId}
          role="menu"
          onKeyDown={(event) => {
            const target = event.target as HTMLElement;
            if (target.closest('[role="menu"]') !== event.currentTarget) return;
            if (target instanceof HTMLInputElement && event.key !== 'ArrowDown') return;
            if (moveMenuFocus(event.currentTarget, event.key)) event.preventDefault();
          }}
          // `flex flex-col` is load-bearing, not styling. A shrink-to-fit popup
          // (fixed/absolute, no width) that holds BOTH percentage-width children
          // and a plain block child — the DropdownSeparator — is sized to the whole
          // available width by WebKit instead of to its content: this menu paints
          // ~1000px wide beside a 360px sidebar. Blink shrink-wraps it, so it
          // looks correct in every browser check. A flex column sizes from the
          // items in both engines. `width: max-content` does NOT fix it in WebKit.
          className={`absolute ${directionClasses} ${positionClasses[position]} z-50 flex flex-col min-w-[180px] py-1 modal-content-enter impact-surface`}
          style={{
            backgroundColor: 'var(--bg-elevated)',
            border: '1px solid var(--border-muted)',
            borderRadius: 'var(--radius-md)',
            display: isOpen ? undefined : 'none',
          }}
        >
          <DropdownCloseContext.Provider value={closeMenus}>
            {withCloseHandler(children)}
          </DropdownCloseContext.Provider>
        </div>
      )}
    </div>
  );
}

interface DropdownItemProps {
  children: React.ReactNode;
  onClick?: () => void;
  icon?: React.ReactNode;
  variant?: 'default' | 'danger' | 'primary';
  disabled?: boolean;
}

export function DropdownItem({
  children,
  onClick,
  icon,
  variant = 'default',
  disabled = false,
}: DropdownItemProps) {
  return (
    <button
      onClick={disabled ? undefined : onClick}
      role="menuitem"
      // `primary` marks the action the menu exists for. The accent is the one
      // colour this design holds back for a single thing at a time, so it reads
      // as "this is the button" without a filled block shouting in a menu of
      // quiet rows.
      className={`w-full px-3 py-2 text-sm text-left flex items-center gap-2 transition-colors focus-ring${
        variant === 'primary' ? ' dropdown-item-primary' : ''
      }`}
      style={{
        color:
          variant === 'danger'
            ? 'var(--error)'
            : variant === 'primary'
              ? 'var(--accent)'
              : 'var(--text-primary)',
        fontWeight: variant === 'primary' ? 600 : undefined,
        opacity: disabled ? 0.5 : 1,
        cursor: disabled ? 'not-allowed' : 'pointer',
      }}
      onMouseEnter={(e) => {
        if (!disabled) e.currentTarget.style.backgroundColor = 'var(--hover-overlay)';
      }}
      onMouseLeave={(e) => {
        e.currentTarget.style.backgroundColor = 'transparent';
      }}
      disabled={disabled}
      aria-disabled={disabled}
    >
      {icon && <span className="w-4 h-4 flex-shrink-0">{icon}</span>}
      {children}
    </button>
  );
}

/**
 * A filter box that lives inside a menu without dismissing it.
 *
 * `Dropdown` closes on any child's click so that picking an item works without
 * every caller wiring it up. That is wrong for a text field: the first click to
 * focus it would shut the menu. `Dropdown` skips the close handler for this
 * component specifically, which is why it has to be its own type rather than a
 * plain `<input>` passed as a child.
 */
export function DropdownSearch({
  value,
  onChange,
  placeholder,
  label,
}: {
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  label: string;
}) {
  return (
    <div className="px-2 pb-1" onClick={(event) => event.stopPropagation()}>
      <input
        type="text"
        value={value}
        aria-label={label}
        placeholder={placeholder}
        autoFocus
        onChange={(event) => onChange(event.target.value)}
        className="w-full px-2 py-1 text-sm focus-ring"
        style={{
          background: 'var(--bg-base)',
          border: '1px solid var(--border-muted)',
          color: 'var(--text-primary)',
        }}
      />
    </div>
  );
}

/**
 * A region of a menu that does not dismiss it.
 *
 * `Dropdown` closes on any child's click, which is right for a choice that ends
 * the interaction and wrong for one that sets up the next step. Choosing which
 * site to publish to is the second kind: closing there hides the Publish button
 * the choice was made for, and you have to reopen the menu to find it.
 */
export function DropdownStatic({ children }: { children: React.ReactNode }) {
  return <>{children}</>;
}

export function DropdownDivider() {
  return <div className="my-1" style={{ borderTop: '1px solid var(--border-muted)' }} />;
}

export function DropdownLabel({ children }: { children: React.ReactNode }) {
  return <div className="section-header px-3 py-1.5">{children}</div>;
}
