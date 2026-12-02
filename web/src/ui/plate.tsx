import { useEffect, useLayoutEffect, useRef } from 'react';
import type { ReactNode, RefObject } from 'react';

/**
 * What every floating plate shares — the shared style contracts
 *
 * The focus trap, Escape, and the return of focus on close are written once,
 * here, because they are the parts nobody notices are missing until a
 * keyboard user is stranded behind a drawer. Modal trapping is handled by React Aria.
 */

/** A connected element in an interactive, visible part of the document. */
export function isFocusAvailable(element: HTMLElement): boolean {
  return (
    element.isConnected &&
    !element.matches(':disabled') &&
    element.closest('[hidden], [inert]') === null &&
    element.checkVisibility?.({ visibilityProperty: true }) !== false
  );
}

/** Attempt an explicit focus handoff within the active plate. */
export function recoverFocus(target: HTMLElement | null | undefined, options?: FocusOptions) {
  if (!target || !canRecoverFocusWithin(target)) return false;
  target.focus(options);
  return target.ownerDocument.activeElement === target;
}

/** Everything inside `root` that a Tab can reach. */
export function focusable(root: HTMLElement): HTMLElement[] {
  return Array.from(
    root.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])',
    ),
  ).filter((element) => element.tabIndex >= 0 && isFocusAvailable(element));
}

const activePlates: { panel: HTMLElement; layer: 'drawer' | 'modal' }[] = [];

interface EscapeDismissEntry {
  readonly container: HTMLElement;
  readonly close: () => void;
}

const activeEscapeDismisses: EscapeDismissEntry[] = [];

function topPlate() {
  // Portalled modals sit above the frame's drawers even when a drawer mounts later.
  return activePlates.filter((plate) => plate.layer === 'modal').at(-1) ?? activePlates.at(-1);
}

export function canRecoverFocusWithin(root: HTMLElement): boolean {
  const plate = topPlate();
  return isFocusAvailable(root) && (plate === undefined || plate.panel.contains(root));
}

function topEscapeDismiss(platePanel?: HTMLElement): EscapeDismissEntry | undefined {
  for (let index = activeEscapeDismisses.length - 1; index >= 0; index -= 1) {
    const entry = activeEscapeDismisses[index]!;
    if (!entry.container.isConnected || entry.container.closest('[hidden], [inert]') !== null) {
      continue;
    }
    if (platePanel === undefined || platePanel.contains(entry.container)) {
      return entry;
    }
  }
  return undefined;
}

function focusInitial(panel: HTMLElement) {
  const reachable = focusable(panel);
  const first =
    reachable.find((element) => element.dataset.initialFocus === 'true') ?? reachable[0];
  (first ?? panel).focus();
}

/**
 * The scrim behind a plate. Click outside the plate to dismiss — written once
 * here; the keyboard route is Escape, which usePlateFocus carries.
 */
export function PlateScrim({
  onClose,
  className,
  children,
}: {
  readonly onClose: () => void;
  readonly className?: string;
  readonly children: ReactNode;
}) {
  return (
    <div
      className={`dialog__scrim${className === undefined ? '' : ` ${className}`}`}
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      {children}
    </div>
  );
}

/**
 * Trap focus inside the plate, close on Escape, and put focus back where it
 * came from when the plate leaves.
 */
export function usePlateFocus(
  panelRef: RefObject<HTMLElement | null>,
  onClose: () => void,
  enabled = true,
  getReturnFocus?: () => HTMLElement | null,
): void {
  const closeRef = useRef(onClose);

  useEffect(() => {
    closeRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const panel = panelRef.current;
    if (!enabled || panel === null) return;
    // Remembered before focus moves, so closing returns the user to the
    // control they opened this from rather than the top of the document.
    const opener = document.activeElement as HTMLElement | null;
    const plate = { panel, layer: 'drawer' as const };
    activePlates.push(plate);
    if (topPlate() === plate) focusInitial(panel);

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || topPlate() !== plate) return;
      const dialog =
        event.target instanceof Element ? event.target.closest('[role="dialog"]') : null;
      if (
        dialog !== null &&
        dialog !== panel &&
        !dialog.contains(panel) &&
        !activePlates.some((other) => other.panel === dialog)
      )
        return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        const nested = topEscapeDismiss(panel);
        if (nested) {
          nested.close();
        } else {
          closeRef.current();
        }
        return;
      }
      if (event.key !== 'Tab') {
        return;
      }
      // Trapped rather than merely started here: Tab out of a plate lands on
      // the page behind it, which is inert to the eye and not to the keyboard.
      const reachable = focusable(panel);
      const edge = event.shiftKey ? reachable[0] : reachable[reachable.length - 1];
      const wrap = event.shiftKey ? reachable[reachable.length - 1] : reachable[0];
      const active = document.activeElement;
      if (active === edge || !reachable.some((element) => element === active)) {
        event.preventDefault();
        (wrap ?? panel).focus();
      }
    };

    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('keydown', onKeyDown);
      const wasTop = topPlate() === plate;
      activePlates.splice(activePlates.indexOf(plate), 1);
      if (!wasTop) return;
      const remaining = topPlate();
      const active = panel.ownerDocument.activeElement;
      // Navigation can move focus to its destination before the drawer effect cleans up.
      if (
        active instanceof HTMLElement &&
        active !== panel.ownerDocument.body &&
        !panel.contains(active) &&
        (!remaining || remaining.panel.contains(active)) &&
        isFocusAvailable(active)
      )
        return;
      const target = getReturnFocus?.() ?? opener;
      if (remaining && !remaining.panel.contains(target)) focusInitial(remaining.panel);
      else target?.focus();
    };
  }, [panelRef, enabled, getReturnFocus]);
}

/** Keep the app's explicit focus targets and inline Escape priority inside React Aria. */
export function useModalFocus(
  panelRef: RefObject<HTMLElement | null>,
  openerRef: RefObject<Element | null>,
  active: boolean,
  restoreOnClose: boolean,
  getReturnFocus: (() => HTMLElement | null) | undefined,
  recoverOnChange: boolean,
): void {
  const returnFocus = useRef(getReturnFocus);
  useLayoutEffect(() => {
    returnFocus.current = getReturnFocus;
  }, [getReturnFocus]);

  useLayoutEffect(() => {
    const panel = panelRef.current;
    if (!active || !panel) return;
    const opener = openerRef.current;
    const plate = { panel, layer: 'modal' as const };
    activePlates.push(plate);
    // Child layout effects may run before the overlay ref is refreshed on reopen.
    const overlay = panel.closest('.react-aria-ModalOverlay');
    overlay?.removeAttribute('inert');
    overlay?.removeAttribute('aria-hidden');
    focusInitial(panel);

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || topPlate() !== plate) return;
      const focused = panel.ownerDocument.activeElement;
      // A focused heading or recovery message enters the tab order at the dialog boundary.
      if (
        event.key === 'Tab' &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.isComposing &&
        focused?.getAttribute('tabindex') === '-1' &&
        panel.contains(focused)
      ) {
        const controls = focusable(panel);
        event.preventDefault();
        event.stopPropagation();
        (event.shiftKey ? controls.at(-1) : controls[0])?.focus();
        return;
      }
      if (event.key !== 'Escape') return;
      const nested = topEscapeDismiss(panel);
      if (!nested) return;
      event.preventDefault();
      event.stopPropagation();
      nested.close();
    };
    panel.addEventListener('keydown', onKeyDown);

    const observer = recoverOnChange
      ? new MutationObserver(() => {
          if (topPlate() === plate && document.activeElement === document.body) {
            focusInitial(panel);
          }
        })
      : undefined;
    observer?.observe(panel, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['disabled', 'hidden', 'inert'],
    });

    return () => {
      observer?.disconnect();
      panel.removeEventListener('keydown', onKeyDown);
      const wasTop = topPlate() === plate;
      activePlates.splice(activePlates.indexOf(plate), 1);
      if (!wasTop) return;
      const explicit = returnFocus.current;
      if (!explicit && !restoreOnClose && !topPlate() && !panel.isConnected) return;
      // Wait for React Aria to release the background's inert state.
      const restore = (retry: boolean) => {
        const target = explicit?.() ?? (opener instanceof HTMLElement ? opener : null);
        const remaining = topPlate();
        if (remaining?.layer === 'modal') return;
        if (target?.isConnected && (!remaining || remaining.panel.contains(target))) {
          if (recoverFocus(target, { preventScroll: true })) return;
          if (retry) {
            requestAnimationFrame(() => restore(false));
            return;
          }
        }
        if (remaining) focusInitial(remaining.panel);
      };
      queueMicrotask(() => restore(true));
    };
  }, [panelRef, openerRef, active, restoreOnClose, recoverOnChange]);
}

/**
 * Dismiss an inline disclosure or details view on Escape before any enclosing
 * modal or drawer plate handles it. When no plate is active, handles
 * document-level Escape directly so the same component works both inside a
 * dialog and on a top-level page.
 */
export function useEscapeDismiss(
  containerRef: RefObject<HTMLElement | null>,
  onClose: () => void,
  enabled = true,
): void {
  const closeRef = useRef(onClose);

  useEffect(() => {
    closeRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const container = containerRef.current;
    if (!enabled || container === null) return;
    const entry: EscapeDismissEntry = {
      container,
      close: () => closeRef.current(),
    };
    activeEscapeDismisses.push(entry);

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.key !== 'Escape') return;
      // When a modal or drawer plate is active, the top plate owns Escape
      // precedence and delegates to nested disclosures inside its panel.
      if (topPlate() !== undefined) return;
      const dialog =
        event.target instanceof Element ? event.target.closest('[role="dialog"]') : null;
      if (dialog !== null && !container.contains(dialog)) return;
      if (topEscapeDismiss() !== entry) return;
      event.preventDefault();
      event.stopPropagation();
      closeRef.current();
    };

    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('keydown', onKeyDown);
      const index = activeEscapeDismisses.indexOf(entry);
      if (index >= 0) activeEscapeDismisses.splice(index, 1);
    };
  }, [containerRef, enabled]);
}
