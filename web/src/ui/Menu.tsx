import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode, RefObject } from 'react';
import { Menu as AriaMenu, Popover as AriaPopover } from 'react-aria-components/Menu';
import { Input } from './Input';
import { menuCollection, MenuEntriesContext } from './MenuRow';
import type { MenuAlign, MenuSide } from './menuPlacement';
import { usePresenceExiting } from './Presence';
import { isFocusAvailable } from './plate';
import './Menu.css';
import './OverlayMotion.css';

const FOCUS_TARGET =
  'button, a[href], input, select, textarea, summary, [tabindex], [contenteditable="true"]';

/** A row somebody can choose. */
export interface MenuItem {
  readonly id: string;
  readonly label: ReactNode;
  readonly disabled?: boolean;
  readonly reason?: string;
  readonly role?: 'menuitemradio' | 'menuitemcheckbox';
  /** A leading 16px glyph. */
  readonly icon?: ReactNode;
  /** Destructive: error-coloured, with its own hover fill. */
  readonly danger?: boolean;
  /**
   * Where choosing this row goes, when it is navigation.
   *
   * The row becomes a real link, so a modified click or a middle click opens
   * the destination in a new tab as any other link does; an ordinary click
   * still reports the selection and leaves navigation to the owner.
   */
  readonly href?: string;
}

/** A hairline between groups. Not selectable, not focusable. */
export interface MenuSeparator {
  readonly type: 'separator';
  readonly id: string;
}

/** A heading over a group. Not selectable, not focusable. */
export interface MenuLabel {
  readonly type: 'label';
  readonly id: string;
  readonly text: string;
}

/** Compact alternatives within one menu, with independent radio semantics. */
export interface MenuChoices {
  readonly type: 'choices';
  readonly id: string;
  readonly text: string;
  readonly selectedId: string;
  readonly choices: readonly { readonly id: string; readonly label: string }[];
}

export type MenuEntry = MenuItem | MenuSeparator | MenuLabel | MenuChoices;

interface MenuProps {
  readonly id?: string;
  readonly search?: {
    readonly label: string;
    readonly value: string;
    readonly onChange: (value: string) => void;
  };
  readonly footer?: ReactNode;
  readonly open: boolean;
  readonly presentation?: 'run-target';
  /** The trigger, rendered in place. */
  readonly anchor: ReactNode;
  readonly items: readonly MenuEntry[];
  readonly selectedId?: string;
  /**
   * Selected rows, where the menu holds several independent groups.
   *
   * A view-options menu is three questions on one card — what to show, in
   * what order, arranged how — and each has its own current answer. One
   * `selectedId` could only mark one of them.
   */
  readonly selectedIds?: readonly string[];
  readonly onSelect: (id: string) => void;
  readonly onClose: () => void;
  readonly align?: MenuAlign;
  readonly side?: MenuSide;
  /** Tighter rows, for a menu that is mostly a list of values. */
  readonly dense?: boolean;
  /** Extra class for placement only. */
  readonly placement?: string;
  /** Hold the list to at least the anchor's width. */
  readonly matchAnchorWidth?: boolean;
  /** The list's accessible name. */
  readonly label?: string;
  readonly returnFocusRef?: RefObject<HTMLElement | null>;
}

export function Menu({
  id,
  open,
  presentation,
  anchor,
  items,
  selectedId,
  selectedIds,
  onSelect,
  onClose,
  align = 'start',
  side = 'bottom',
  dense = false,
  placement,
  matchAnchorWidth = false,
  label,
  returnFocusRef,
  search,
  footer,
}: MenuProps) {
  const root = useRef<HTMLSpanElement>(null);
  const popover = useRef<HTMLElement>(null);
  const outsideFocus = useRef<HTMLElement | null>(null);
  const [labelText, setLabelText] = useState<ReadonlyMap<string, string>>(() => new Map());
  const updateLabelText = useCallback((id: string, text: string) => {
    setLabelText((values) => (values.get(id) === text ? values : new Map(values).set(id, text)));
  }, []);
  const parentExiting = usePresenceExiting();
  const active = open && !parentExiting;
  const searchable = search !== undefined;
  const rememberOutsideFocus = useCallback((element: Element) => {
    const control = element.closest(FOCUS_TARGET);
    if (control instanceof HTMLElement && isFocusAvailable(control)) {
      outsideFocus.current = control;
    }
  }, []);
  const focusSelectedLink = useCallback(
    (list: HTMLDivElement | null) => {
      if (!list || !active || searchable || selectedId === undefined) return;
      queueMicrotask(() => {
        if (!list.isConnected || list.closest('[inert]')) return;
        const links = list.querySelectorAll<HTMLAnchorElement>('a[data-id]');
        Array.from(links)
          .find((link) => link.dataset.id === selectedId)
          ?.focus();
      });
    },
    [active, searchable, selectedId],
  );

  useEffect(() => {
    if (!active) return;
    // React Aria's non-modal popover dismisses on blur. A click on otherwise
    // unfocusable page chrome must dismiss it as well.
    const dismissOutside = (event: MouseEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (root.current?.contains(target) || popover.current?.contains(target)) return;
      if (target instanceof Element) rememberOutsideFocus(target);
      onClose();
    };
    document.addEventListener('click', dismissOutside, true);
    return () => document.removeEventListener('click', dismissOutside, true);
  }, [active, onClose, rememberOutsideFocus]);

  const wasActive = useRef(false);

  useLayoutEffect(() => {
    const opening = !wasActive.current && active;
    const closing = wasActive.current && !active;
    wasActive.current = active;
    if (opening) {
      outsideFocus.current = null;
      // An interrupted exit reuses the collection, so RAC's mount autofocus
      // has already run. Restore its starting item when that frame reopens.
      const overlay = popover.current;
      if (overlay && !overlay.contains(document.activeElement)) {
        const rows = Array.from(overlay.querySelectorAll<HTMLElement>('.react-aria-MenuItem'));
        const first = rows.find((row) => row.dataset.id === selectedId) ?? rows[0];
        (overlay.querySelector('input') ?? first)?.focus();
      }
    }
    if (!closing || parentExiting) return;
    const focused = document.activeElement;
    if (focused !== document.body && !popover.current?.contains(focused)) return;
    if (outsideFocus.current && isFocusAvailable(outsideFocus.current)) {
      outsideFocus.current.focus({ preventScroll: true });
      if (document.activeElement === outsideFocus.current) return;
    }
    (returnFocusRef?.current ?? root.current?.querySelector<HTMLElement>('button, a[href]'))?.focus(
      { preventScroll: true },
    );
  }, [active, parentExiting, returnFocusRef, selectedId]);

  const selected = [...(selectedId === undefined ? [] : [selectedId]), ...(selectedIds ?? [])];
  const collection = menuCollection(
    items,
    labelText,
    selected,
    selectedId !== undefined || selectedIds !== undefined,
    (key) => {
      if (active) onSelect(key);
    },
  );

  return (
    <span
      ref={root}
      className={placement ? `menu-root ${placement}` : 'menu-root'}
      onFocusCapture={(event) => {
        const list = event.target;
        if (
          !active ||
          searchable ||
          !(list instanceof HTMLElement) ||
          !list.classList.contains('react-aria-Menu') ||
          !popover.current?.contains(list)
        ) {
          return;
        }
        // The collection can receive focus before its initial row is ready.
        requestAnimationFrame(() => {
          if (document.activeElement !== list || list.closest('[inert]')) return;
          list
            .querySelector<HTMLElement>('.react-aria-MenuItem[data-focused][tabindex="0"]')
            ?.focus({ preventScroll: true });
        });
      }}
      onKeyDown={(event) => {
        // A controlled menu can open while focus stays on a caller-owned trigger.
        if (
          active &&
          root.current?.contains(event.target as Node) &&
          event.key === 'Escape' &&
          !event.defaultPrevented
        ) {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
      }}
    >
      {anchor}
      <MenuEntriesContext value={{ items, updateLabelText }}>
        <AriaPopover
          ref={(element) => {
            popover.current = element;
            element?.toggleAttribute('inert', !active);
            if (active) element?.removeAttribute('aria-hidden');
            else element?.setAttribute('aria-hidden', 'true');
          }}
          triggerRef={root}
          trigger="MenuTrigger"
          isOpen={active}
          onOpenChange={(next) => {
            if (!next && active) onClose();
          }}
          isNonModal
          shouldCloseOnInteractOutside={(element) => {
            if (root.current?.contains(element)) return false;
            rememberOutsideFocus(element);
            return true;
          }}
          placement={side === 'right' ? 'right top' : `${side} ${align}`}
          offset={4}
          containerPadding={12}
          className={
            dense
              ? 'react-aria-Popover menu-popover menu--dense'
              : 'react-aria-Popover menu-popover'
          }
          style={{ zIndex: 1100 }}
          data-presentation={presentation}
          data-match-anchor={matchAnchorWidth ? '' : undefined}
          onClick={(event) => event.stopPropagation()}
        >
          {search && (
            <Input
              autoFocus
              aria-label={search.label}
              placeholder="Search by name"
              value={search.value}
              maxLength={128}
              onChange={(event) => search.onChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
                const rows = popover.current?.querySelectorAll<HTMLElement>('.react-aria-MenuItem');
                const row = event.key === 'ArrowDown' ? rows?.[0] : rows?.[rows.length - 1];
                if (!row) return;
                event.preventDefault();
                row.focus();
              }}
            />
          )}
          <AriaMenu
            ref={focusSelectedLink}
            id={id}
            aria-label={label}
            autoFocus={search ? false : 'first'}
            selectionMode={selectedId === undefined ? 'none' : 'single'}
            selectedKeys={selected}
            shouldFocusWrap
            shouldCloseOnSelect={false}
          >
            {collection}
          </AriaMenu>
          {footer}
        </AriaPopover>
      </MenuEntriesContext>
    </span>
  );
}
