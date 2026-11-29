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
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])',
    ),
  ).filter(
    (element) =>
      element.tabIndex >= 0 &&
      !element.matches(':disabled') &&
      element.closest('[hidden], [inert]') === null &&
      element.checkVisibility?.({ visibilityProperty: true }) !== false,
  );
}

const activePlates: { panel: HTMLElement; layer: 'drawer' | 'modal' }[] = [];

function topPlate() {
  // Portalled modals sit above the frame's drawers even when a drawer mounts later.
  return activePlates.filter((plate) => plate.layer === 'modal').at(-1) ?? activePlates.at(-1);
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
  layer: 'drawer' | 'modal' = 'drawer',
  recoverFocusOnContentChange = false,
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
    const plate = { panel, layer };
    activePlates.push(plate);
    if (topPlate() === plate) focusInitial(panel);

    // A state change can remove or disable the focused control without a Tab
    // event. Only the active plate may recover focus after the DOM update.
    const observer = recoverFocusOnContentChange
      ? new MutationObserver(() => {
          if (
            topPlate() === plate &&
            document.activeElement === document.body &&
            panel.isConnected &&
            panel.closest('[hidden], [inert]') === null
          ) {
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
        closeRef.current();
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
      observer?.disconnect();
      document.removeEventListener('keydown', onKeyDown);
      const wasTop = topPlate() === plate;
      activePlates.splice(activePlates.indexOf(plate), 1);
      if (!wasTop) return;
      const remaining = topPlate();
      const target = getReturnFocus?.() ?? opener;
      if (remaining && !remaining.panel.contains(target)) focusInitial(remaining.panel);
      else target?.focus();
    };
  }, [panelRef, enabled, getReturnFocus, layer, recoverFocusOnContentChange]);
}
