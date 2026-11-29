import { useEffect, useRef } from 'react';
import type { ReactNode, RefObject } from 'react';

/**
 * What every floating plate shares — the shared style contracts
 *
 * The focus trap, Escape, and the return of focus on close are written once,
 * here, because they are the parts nobody notices are missing until a
 * keyboard user is stranded behind a plate they cannot leave. The dialog and
 * the command bar both call this; neither carries its own copy.
 */

/** Everything inside `root` that a Tab can reach. */
export function focusable(root: HTMLElement): HTMLElement[] {
  return Array.from(
    root.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
    ),
  ).filter(
    (element) =>
      element.tabIndex >= 0 &&
      !element.matches(':disabled') &&
      element.closest('[hidden], [inert]') === null &&
      element.checkVisibility?.({ visibilityProperty: true }) !== false,
  );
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
  recoverFocusOnContentChange = false,
): void {
  const closeRef = useRef(onClose);

  useEffect(() => {
    closeRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!enabled) return;
    // Remembered before focus moves, so closing returns the user to the
    // control they opened this from rather than the top of the document.
    const opener = document.activeElement as HTMLElement | null;
    const panel = panelRef.current;
    const focusFirst = () => {
      if (panel === null) return;
      const reachable = focusable(panel);
      const first =
        reachable.find((element) => element.dataset.initialFocus === 'true') ?? reachable[0];
      (first ?? (recoverFocusOnContentChange ? panel : undefined))?.focus();
    };
    focusFirst();

    // A state change can remove or disable the focused control without a Tab
    // event. Recover focus after the DOM update while this modal is still open.
    const observer =
      recoverFocusOnContentChange && panel !== null
        ? new MutationObserver(() => {
            if (
              document.activeElement === document.body &&
              panel.isConnected &&
              panel.closest('[hidden], [inert]') === null
            ) {
              focusFirst();
            }
          })
        : undefined;
    if (panel !== null)
      observer?.observe(panel, {
        subtree: true,
        childList: true,
        attributes: true,
        attributeFilter: ['disabled', 'hidden', 'inert'],
      });

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const dialog =
        event.target instanceof Element ? event.target.closest('[role="dialog"]') : null;
      if (dialog !== null && dialog !== panel && !dialog.contains(panel)) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeRef.current();
        return;
      }
      if (event.key !== 'Tab' || panel === null) {
        return;
      }
      // Trapped rather than merely started here: Tab out of a plate lands on
      // the page behind it, which is inert to the eye and not to the keyboard.
      const reachable = focusable(panel);
      const edge = event.shiftKey ? reachable[0] : reachable[reachable.length - 1];
      const wrap = event.shiftKey ? reachable[reachable.length - 1] : reachable[0];
      const active = document.activeElement;
      const outside = !panel.contains(active);
      const target = wrap ?? (recoverFocusOnContentChange ? panel : undefined);
      const recover = recoverFocusOnContentChange && (active === panel || outside);
      if (
        target !== undefined &&
        (active === edge || recover || (getReturnFocus !== undefined && outside))
      ) {
        event.preventDefault();
        target.focus();
      }
    };

    document.addEventListener('keydown', onKeyDown);
    return () => {
      observer?.disconnect();
      document.removeEventListener('keydown', onKeyDown);
      (getReturnFocus?.() ?? opener)?.focus();
    };
  }, [panelRef, enabled, getReturnFocus, recoverFocusOnContentChange]);
}
