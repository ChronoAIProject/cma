import { subscribeToPageFocus } from '../data/pageFocus';
import { focusTarget } from '../ui/focus';
import { DragHandle } from './ColumnDragHandle';
import { SidebarContext } from './sidebarContext';
import { useCallback, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode, Ref } from 'react';
import { flushSync } from 'react-dom';
import {
  CENTER_MIN,
  SIDEBAR_AUTO_COLLAPSE,
  SIDEBAR_DEFAULT,
  SIDEBAR_MAX,
  SIDEBAR_MIN,
  DETAILS_MAX,
  DETAILS_MIN,
  clampWidth,
  computeColumns,
  computeWorkspaceColumns,
} from './columns';
import { IconPanelLeftOutline16 } from '../ui/icons';
import './AppFrame.css';
import { usePlateFocus } from '../ui/plate';
import { HomeMasthead, type NewAgentAction } from './HomeMasthead';
import masthead from './HomeMasthead.module.css';

/**
 * The page — the shared style contracts
 *
 * Widths are **preferences, not settings**. They are not remembered across a
 * reload, deliberately: a width is a response to the window somebody has open
 * right now, and restoring yesterday's into today's window is how a layout
 * arrives wrong on a machine with a different screen.
 *
 * The frame measures **its own box** rather than the window. They are the
 * same today and would stop being the same the moment anything is placed
 * beside it, and a layout that silently assumed otherwise would be wrong in a
 * way nobody could see in the code.
 */

/** The phone drawer, for work that finishes outside the sidebar. */
export interface NavigationDrawer {
  /** Closes an open drawer. A permanent sidebar keeps its place. */
  readonly close: () => void;
}

interface AppFrameProps {
  readonly sidebar:
    | ReactNode
    | ((state: {
        readonly collapsed: boolean;
        readonly onToggle: () => void;
        readonly onNavigate: () => void;
      }) => ReactNode);
  readonly center: ReactNode;
  readonly mainContent?: { readonly id: string; readonly path?: string };
  /** Always rendered. A closed details column is zero-wide, never unmounted. */
  readonly details?: ReactNode;
  /** Whether the details column is asked for. */
  readonly detailsOpen: boolean;
  readonly detailsExpanded?: boolean;
  readonly workspaceDetails?: boolean;
  readonly taskLayout?: boolean;
  readonly compactDetailsOverlay?: boolean;
  readonly compactDetailsInline?: boolean;
  readonly onDetailsClose?: () => void;
  /** The frame owns the column width even when the sidebar expands. */
  readonly sidebarCollapsed?: boolean;
  /** Landing pages retain a collapsed rail without any expansion interaction. */
  readonly sidebarLocked?: boolean;
  /** Records an explicit collapse or expansion; automatic collapse stays derived. */
  readonly onSidebarCollapsedChange?: (collapsed: boolean) => void;
  readonly drawer?: Ref<NavigationDrawer>;
  /** Things that float over every column — a banner, a dialog's own layer. */
  readonly overlay?: ReactNode;
  /** What the phone top bar names, beside its navigation button. */
  readonly phoneTitle?: string | null;
  readonly homeMasthead?: boolean;
  readonly homeAction?: NewAgentAction;
}

export function AppFrame({
  sidebar,
  center,
  mainContent,
  details,
  detailsOpen,
  detailsExpanded = false,
  workspaceDetails = false,
  taskLayout = false,
  compactDetailsOverlay = false,
  compactDetailsInline = false,
  onDetailsClose,
  overlay,
  sidebarCollapsed = false,
  sidebarLocked = false,
  onSidebarCollapsedChange,
  drawer,
  phoneTitle = 'CMA',
  homeMasthead = false,
  homeAction,
}: AppFrameProps) {
  const frameRef = useRef<HTMLDivElement>(null);
  const detailsRef = useRef<HTMLDivElement>(null);
  const sidebarRef = useRef<HTMLDivElement>(null);
  const sidebarOpener = useRef<HTMLButtonElement>(null);
  const [viewport, setViewport] = useState(0);
  /*
   * The last measured frame width whose tracks have been resolved without
   * easing. Before the first measurement they are a placeholder solve for a
   * zero-wide box, and on a live viewport resize (such as desktop to mobile)
   * easing fixed pixel tracks left the centre shifted and clipped past the
   * narrower frame for the entire transition. Each measured width is drawn as
   * it is; only user-driven sidebar/details changes at a steady width animate.
   */
  const [settledViewport, setSettledViewport] = useState(0);
  const settled = viewport > 0 && settledViewport === viewport;
  const [taskSidebarChoice, setTaskSidebarChoice] = useState<boolean>();
  const [sidebarWidth, setSidebarWidth] = useState(SIDEBAR_DEFAULT);
  const [detailsWidth, setDetailsWidth] = useState(DETAILS_MIN);
  const [workspaceWidth, setWorkspaceWidth] = useState<number>();
  const [dragging, setDragging] = useState(false);
  /*
   * A handle reports displacement from pointer-down, so its width must be
   * anchored at pointer-down too. Reading `columns` on every rendered move
   * re-added the cumulative displacement to the width from the move before it:
   * a slow 60px drag reached the 420px clamp after only a few frames.
   */
  const sidebarDragStart = useRef(SIDEBAR_DEFAULT);
  const detailsDragStart = useRef(DETAILS_MIN);
  /**
   * Whether the sidebar was opened by hand at a width that collapses it.
   *
   * Without this the toggle does nothing below 1024px: the auto-collapse would
   * win on the next render and the panel would shut again immediately, which
   * reads as a broken control rather than as a deliberate rule.
   */
  const [expandedAnyway, setExpandedAnyway] = useState(false);

  // Measured before the first paint, so a new frame never shows the placeholder.
  useLayoutEffect(() => {
    const element = frameRef.current;
    if (element === null) {
      return;
    }
    let currentWidth = 0;
    const measure = (sync = false) => {
      const width = element.getBoundingClientRect().width;
      if (width > 0 && width !== currentWidth) {
        currentWidth = width;
        if (sync) {
          flushSync(() => {
            setViewport(width);
          });
        } else {
          setViewport(width);
        }
      }
    };
    let frame: number | null = null;
    const cancelScheduledMeasure = () => {
      if (frame !== null) {
        cancelAnimationFrame(frame);
        frame = null;
      }
    };
    const scheduleMeasure = () => {
      // Coalesced to one measurement per frame: a resize drag fires this far
      // faster than anything can be laid out in response.
      frame ??= requestAnimationFrame(() => {
        frame = null;
        measure(true);
      });
    };
    const measureNow = () => {
      cancelScheduledMeasure();
      measure(true);
    };
    const measureOnForeground = () => {
      if (document.visibilityState !== 'visible') {
        return;
      }
      /*
       * A background tab can defer requestAnimationFrame indefinitely. Its
       * first ResizeObserver delivery may therefore still be queued when the
       * user returns, leaving the centre at the zero-width initial solve.
       * Foregrounding is rare and needs the repaired layout immediately, so
       * bypass the frame throttle for this lifecycle edge.
       */
      measureNow();
    };
    const observer = new ResizeObserver(scheduleMeasure);
    // ResizeObserver normally reports once after observe(), but a direct-load
    // frame must not depend on that delivery to give its center a width.
    measure();
    observer.observe(element);
    // Viewport resizes already fire at paint cadence; measuring immediately
    // avoids a stale desktop-width frame clipped inside a narrowed viewport.
    window.addEventListener('resize', measureNow);
    window.addEventListener('focus', measureOnForeground);
    const unsubscribe = subscribeToPageFocus(measureOnForeground);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measureNow);
      window.removeEventListener('focus', measureOnForeground);
      unsubscribe();
      cancelScheduledMeasure();
    };
  }, []);

  useLayoutEffect(() => {
    const element = frameRef.current;
    if (settled || viewport === 0 || element === null) {
      return;
    }
    // Resolve the measured tracks while transitions are still off, so turning
    // them on leaves nothing earlier for the columns to ease from.
    element.getBoundingClientRect();
    setSettledViewport(viewport);
  }, [settled, viewport]);

  const narrow =
    viewport > 0 &&
    (taskLayout
      ? viewport < CENTER_MIN || (detailsOpen && viewport < 1180)
      : viewport < SIDEBAR_AUTO_COLLAPSE);
  /*
   * Asked for, or forced by the width. Both reach the solver as a preference
   * of zero, which is what `computeColumns` already reads as closed — so the
   * two routes to a closed sidebar produce one result rather than two.
   *
   * An explicit collapse outranks `expandedAnyway`: that flag exists to keep
   * a hand-opened sidebar open against the automatic rule, not against its
   * owner asking a second time for it to close.
   */
  const effectiveSidebarCollapsed =
    sidebarLocked ||
    (taskLayout
      ? taskSidebarChoice === undefined
        ? sidebarCollapsed || narrow
        : onSidebarCollapsedChange
          ? sidebarCollapsed
          : taskSidebarChoice
      : sidebarCollapsed || (narrow && !expandedAnyway));
  const sidebarPreference = effectiveSidebarCollapsed ? 0 : sidebarWidth;
  /*
   * A phone has no room for a permanent rail: 56px is a seventh of a 375px
   * screen. Below the centre's floor the sidebar is therefore either gone or
   * a sheet over the page, and a top bar holds the way back to it.
   */
  const phone = viewport > 0 && viewport < CENTER_MIN;
  const solved =
    workspaceDetails && detailsOpen
      ? computeWorkspaceColumns(viewport, sidebarPreference, workspaceWidth)
      : computeColumns(viewport, sidebarPreference, detailsOpen ? detailsWidth : 0);
  const columns = phone
    ? { sidebar: effectiveSidebarCollapsed ? 0 : solved.sidebar, center: viewport, details: 0 }
    : solved;
  const toggleSidebar = useCallback(() => {
    if (sidebarLocked) return;
    setTaskSidebarChoice(!effectiveSidebarCollapsed);
    if (effectiveSidebarCollapsed) {
      onSidebarCollapsedChange?.(false);
      if (narrow) {
        setExpandedAnyway(true);
      }
      return;
    }

    onSidebarCollapsedChange?.(true);
    setExpandedAnyway(false);
  }, [effectiveSidebarCollapsed, narrow, onSidebarCollapsedChange, sidebarLocked]);

  const dismissSidebarForNavigation = () => {
    if (narrow && !taskLayout) setExpandedAnyway(false);
    if (taskLayout && phone) {
      setTaskSidebarChoice(true);
      onSidebarCollapsedChange?.(true);
    }
  };
  useImperativeHandle(drawer, () => ({
    close: () => {
      if (!effectiveSidebarCollapsed) dismissSidebarForNavigation();
    },
  }));
  const sidebarOwnsToggle = typeof sidebar === 'function';
  const homeHeader = homeMasthead
    ? `${masthead.mastheadHeader} ${homeAction ? masthead.mastheadHasAction : ''}`
    : '';
  const renderedSidebar = sidebarOwnsToggle
    ? sidebar({
        collapsed: effectiveSidebarCollapsed,
        onToggle: toggleSidebar,
        onNavigate: dismissSidebarForNavigation,
      })
    : sidebar;

  const onSidebarDrag = useCallback((to: number) => {
    setSidebarWidth(clampWidth(to, SIDEBAR_MIN, SIDEBAR_MAX));
  }, []);
  const onDetailsDrag = useCallback(
    (to: number) => {
      if (workspaceDetails) setWorkspaceWidth(clampWidth(to, 360, viewport - solved.sidebar - 420));
      else setDetailsWidth(clampWidth(to, DETAILS_MIN, DETAILS_MAX));
    },
    [workspaceDetails, viewport, solved.sidebar],
  );
  /*
   * An unmeasured frame solves every column for a zero-wide box, where the
   * details column has no room. That is not a compact frame: treating it as one
   * moved focus into the panel and made the page inert on a wide screen.
   */
  const compactDetails = viewport > 0 && detailsOpen && columns.details === 0;
  const detailsInline = compactDetails && compactDetailsInline;
  const detailsOverlay = compactDetails && compactDetailsOverlay && !detailsInline;
  const detailsModal = detailsOpen && (detailsOverlay || detailsExpanded);
  const sidebarOverlay = phone && !effectiveSidebarCollapsed && !detailsModal;
  // The top bar is already inert by the time the drawer's focus effect runs.
  const getSidebarOpener = useCallback(() => sidebarOpener.current, []);
  usePlateFocus(sidebarRef, toggleSidebar, sidebarOverlay, getSidebarOpener);
  usePlateFocus(
    detailsRef,
    onDetailsClose ?? (() => {}),
    detailsModal && onDetailsClose !== undefined,
  );
  const narrowToggle =
    narrow && !sidebarOwnsToggle && !sidebarLocked ? (
      <button
        ref={sidebarOverlay ? undefined : sidebarOpener}
        type="button"
        className="frame__narrowtoggle"
        aria-expanded={!effectiveSidebarCollapsed}
        onClick={toggleSidebar}
      >
        {effectiveSidebarCollapsed ? 'Show navigation' : 'Hide navigation'}
      </button>
    ) : null;
  // Give each destination a fresh link so native accessibility clients release the old URL.
  const skipLink =
    mainContent && !detailsModal ? (
      <a
        key={mainContent.path}
        className="frame__skip-link sr-only"
        href={`${mainContent.path ?? ''}#${mainContent.id}`}
        onClick={(event) => {
          if (
            event.defaultPrevented ||
            event.button !== 0 ||
            event.metaKey ||
            event.ctrlKey ||
            event.shiftKey ||
            event.altKey
          )
            return;
          const main = frameRef.current?.querySelector<HTMLElement>(
            `#${CSS.escape(mainContent.id)}`,
          );
          if (!main) return;
          event.preventDefault();
          // Commit the drawer close and its focus restoration before entering main.
          if (sidebarOverlay) flushSync(toggleSidebar);
          focusTarget(main);
        }}
      >
        Skip to main content
      </a>
    ) : null;

  const content = (
    <div
      ref={frameRef}
      className="frame"
      data-workspace={taskLayout || undefined}
      data-dragging={dragging ? '' : undefined}
      data-measuring={settled ? undefined : ''}
      data-details-collapsed={columns.details === 0 ? '' : undefined}
      data-details-overlay={detailsOverlay ? '' : undefined}
      data-details-expanded={detailsOpen && detailsExpanded ? '' : undefined}
      data-details-inline={detailsInline ? '' : undefined}
      data-sidebar-overlay={sidebarOverlay ? '' : undefined}
      data-phone={phone ? '' : undefined}
      style={{
        gridTemplateColumns: sidebarOverlay
          ? `0px ${String(viewport)}px 0px`
          : `${String(columns.sidebar)}px ${String(columns.center)}px ${String(columns.details)}px`,
      }}
    >
      {sidebarOverlay ? null : skipLink}
      <div
        ref={sidebarRef}
        className="frame__sidebar"
        inert={detailsModal || undefined}
        hidden={phone && !sidebarOverlay}
        role={sidebarOverlay ? 'dialog' : undefined}
        aria-modal={sidebarOverlay || undefined}
        tabIndex={sidebarOverlay ? -1 : undefined}
        aria-label={sidebarOverlay ? 'Navigation' : undefined}
        style={
          sidebarOverlay
            ? { width: Math.min(columns.sidebar, Math.max(0, viewport - 48)) }
            : undefined
        }
      >
        {renderedSidebar}
        {sidebarOverlay ? narrowToggle : null}
        {/* The drawer wraps reverse Tab from its first control to this link. */}
        {sidebarOverlay ? skipLink : null}
      </div>
      <div
        className={`frame__center ${masthead.center}`}
        inert={sidebarOverlay || detailsModal || undefined}
      >
        {phone && sidebarOwnsToggle ? (
          <header className={`frame__topbar ${homeHeader}`}>
            {sidebarLocked ? null : (
              <button
                ref={sidebarOpener}
                type="button"
                className={`frame__menu ${homeMasthead ? masthead.mastheadMenu : ''}`}
                aria-label="Show navigation"
                aria-expanded={!effectiveSidebarCollapsed}
                onClick={toggleSidebar}
              >
                <IconPanelLeftOutline16 />
              </button>
            )}
            {homeMasthead ? (
              <HomeMasthead action={sidebarOverlay ? undefined : homeAction} />
            ) : phoneTitle !== null ? (
              <span className="frame__title">{phoneTitle}</span>
            ) : null}
          </header>
        ) : null}
        {center}
      </div>
      {sidebarOverlay ? (
        <div className="frame__scrim" aria-hidden="true" onClick={toggleSidebar} />
      ) : null}
      <div
        className="frame__details"
        ref={detailsRef}
        inert={sidebarOverlay || undefined}
        role={detailsModal ? 'dialog' : undefined}
        aria-modal={detailsModal || undefined}
        tabIndex={detailsModal ? -1 : undefined}
        aria-label={detailsModal ? 'Agent panel' : undefined}
      >
        {details}
      </div>

      {/* Keep the handles outside the clipping columns so they can straddle their borders. */}
      {(!sidebarLocked && !phone) || columns.details > 0 ? (
        <section className="frame__resize-controls" aria-label="Panel resizing">
          {sidebarLocked || phone ? null : (
            <DragHandle
              side="sidebar"
              at={columns.sidebar}
              label="Resize navigation"
              value={columns.sidebar}
              min={SIDEBAR_MIN}
              max={SIDEBAR_MAX}
              onResize={onSidebarDrag}
              onDrag={(dx) => {
                onSidebarDrag(sidebarDragStart.current + dx);
              }}
              onDraggingChange={(active) => {
                if (active) {
                  sidebarDragStart.current = columns.sidebar;
                }
                setDragging(active);
              }}
            />
          )}
          {columns.details === 0 ? null : (
            <DragHandle
              side="details"
              at={columns.sidebar + columns.center}
              label="Resize the details column"
              value={columns.details}
              min={workspaceDetails ? 360 : DETAILS_MIN}
              max={
                workspaceDetails
                  ? viewport - columns.sidebar - 360
                  : Math.min(DETAILS_MAX, viewport - columns.sidebar - CENTER_MIN)
              }
              onResize={onDetailsDrag}
              onDrag={(dx) => {
                // Dragging left widens: the column grows from its leading edge.
                onDetailsDrag(detailsDragStart.current - dx);
              }}
              onDraggingChange={(active) => {
                if (active) {
                  detailsDragStart.current = columns.details;
                }
                setDragging(active);
              }}
            />
          )}
        </section>
      ) : null}

      <div className="frame__overlay">{overlay}</div>
      {sidebarOverlay || detailsModal ? null : narrowToggle}
    </div>
  );
  return (
    <SidebarContext
      value={{
        collapsed: effectiveSidebarCollapsed,
        toggle: toggleSidebar,
        onNavigate: dismissSidebarForNavigation,
      }}
    >
      {content}
    </SidebarContext>
  );
}
