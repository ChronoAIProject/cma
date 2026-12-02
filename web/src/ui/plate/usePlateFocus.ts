import { useEffect, useLayoutEffect, useRef, type KeyboardEvent, type RefObject } from 'react';
import { activeControl, focusInitial, isFocusAvailable, type FocusTarget } from './focusTargets';
import {
  capturePlateOpener,
  dismissOnEscape,
  isTopPlate,
  openBranch,
  openDisclosure,
  openPlate,
  plateHasFocus,
  type Plate,
} from './stack';

type ElementRef = RefObject<HTMLElement | null>;

function isStillOpen(panel: HTMLElement, panelRef: ElementRef, active: boolean) {
  return active && panelRef.current === panel && isFocusAvailable(panel);
}

export interface PlateFocusOptions {
  readonly panelRef: ElementRef;
  readonly onClose: () => void;
  readonly enabled: boolean;
  readonly layer: 'drawer' | 'modal';
  readonly focus?: {
    readonly initial?: FocusTarget;
    readonly returnTo?: FocusTarget;
    readonly fallback?: FocusTarget;
  };
  readonly recoverFocusOnContentChange?: boolean;
}

export interface PlateBranchOptions {
  readonly anchorRef: ElementRef;
  readonly panelRef: ElementRef;
  readonly active: boolean;
  readonly onClose: () => void;
  readonly returnTo: FocusTarget;
}

function useLatest<T>(value: T) {
  const latest = useRef(value);
  useLayoutEffect(() => {
    latest.current = value;
  });
  return latest;
}

export function usePlateFocus(options: PlateFocusOptions): void;
/** @deprecated Pass a PlateFocusOptions object. */
export function usePlateFocus(
  panelRef: ElementRef,
  onClose: () => void,
  enabled?: boolean,
  getReturnFocus?: FocusTarget,
  layer?: PlateFocusOptions['layer'],
  recoverFocusOnContentChange?: boolean,
): void;
export function usePlateFocus(
  options: PlateFocusOptions | ElementRef,
  onClose?: () => void,
  enabled = true,
  getReturnFocus?: FocusTarget,
  layer: PlateFocusOptions['layer'] = 'drawer',
  recoverFocusOnContentChange = false,
) {
  usePlate(
    'panelRef' in options
      ? options
      : {
          panelRef: options,
          onClose: onClose!,
          enabled,
          layer,
          focus: { returnTo: getReturnFocus },
          recoverFocusOnContentChange,
        },
  );
}

function usePlate(options: PlateFocusOptions) {
  const { panelRef, enabled, layer } = options;
  const latest = useLatest(options);
  const opening = useRef<{ opener: HTMLElement | null; registered: boolean } | undefined>(
    undefined,
  );

  useLayoutEffect(() => {
    const panel = panelRef.current;
    if (enabled && panel && !opening.current) {
      // Descendant effects may focus a portalled menu before this plate registers.
      opening.current = { opener: capturePlateOpener(panel.ownerDocument), registered: false };
    }
  }, [enabled, panelRef]);

  useEffect(() => {
    const panel = panelRef.current;
    const session = opening.current;
    if (!enabled || !panel || !session) return;
    const { opener, registered } = session;
    session.registered = true;
    const plate: Plate = {
      panel,
      layer,
      close: () => latest.current.onClose(),
      focus: () => focusInitial(panel, latest.current.focus?.initial),
      focusedWithin: false,
    };
    const close = openPlate(
      plate,
      () => latest.current.focus?.returnTo?.() ?? opener,
      () => latest.current.focus?.fallback?.() ?? null,
      registered,
    );
    const observer = new MutationObserver(() => {
      if (
        latest.current.recoverFocusOnContentChange &&
        isTopPlate(plate) &&
        plate.focusedWithin &&
        !plateHasFocus(plate) &&
        isFocusAvailable(panel)
      ) {
        const active = activeControl(panel.ownerDocument);
        if (!active || !isFocusAvailable(active)) plate.focus();
      }
    });
    observer.observe(panel, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['disabled', 'hidden', 'inert', 'style', 'class'],
    });
    const isOpen = () => isStillOpen(panel, panelRef, latest.current.enabled);
    return () => {
      observer.disconnect();
      // React replays effects on a connected, still-open panel in Strict Mode.
      const replay = isOpen();
      if (!replay) opening.current = undefined;
      close(!replay);
    };
  }, [enabled, layer, latest, panelRef]);
}

export function usePlateBranch(options: PlateBranchOptions) {
  const { anchorRef, panelRef, active, onClose } = options;
  const latest = useLatest(options);
  useEffect(() => {
    const anchor = anchorRef.current;
    const panel = panelRef.current;
    if (!active || !anchor || !panel) return;
    const close = openBranch({
      anchor,
      panel,
      focusedWithin: false,
      close: () => latest.current.onClose(),
      returnTo: () => latest.current.returnTo(),
    });
    const isOpen = () => isStillOpen(panel, panelRef, latest.current.active);
    return () => close(!isOpen());
  }, [active, anchorRef, latest, panelRef]);

  return (event: KeyboardEvent<HTMLElement>) => {
    if (
      active &&
      event.target instanceof Node &&
      (anchorRef.current?.contains(event.target) || panelRef.current?.contains(event.target))
    ) {
      // React bubbles a portal event through its parent overlay before the
      // document listener runs. Deliver Escape here while the branch owns it.
      dismissOnEscape(event, onClose);
    }
  };
}

/** Escape dismisses an active disclosure before its enclosing plate. */
export function useEscapeDismiss(
  containerRef: ElementRef,
  onClose: () => void,
  enabled = true,
): void {
  const close = useLatest(onClose);
  useEffect(() => {
    const container = containerRef.current;
    if (!enabled || !container) return;
    return openDisclosure({ container, close: () => close.current() });
  }, [close, containerRef, enabled]);
}
