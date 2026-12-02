import { useContext, useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { AppRoute } from '../routing/routes';
import { routePath } from '../routing/routes';
import { Menu, type MenuEntry } from '../ui/Menu';
import { useRovingTreeRow } from './roving/RovingTree';
import { focusable } from '../ui/plate';
import { TreeNavigationContext } from './treeNavigationContext';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconEllipsisOutline16,
} from '../ui/icons';

export interface TreeRowAction {
  readonly id: string;
  readonly label: string;
  readonly icon: ReactNode;
  readonly danger?: boolean;
  readonly disabled?: boolean;
  readonly reason?: string;
  readonly route?: AppRoute;
}

interface TreeRowProps {
  readonly nodeId: string;
  readonly parentId?: string;
  readonly level: 1 | 2 | 3;
  readonly label: string;
  readonly accessibleLabel?: string;
  readonly actionTargetLabel?: string;
  readonly disambiguationContext?: string;
  readonly controlsId?: string;
  readonly icon: ReactNode;
  readonly meta?: ReactNode;
  readonly route?: AppRoute;
  readonly selected?: boolean;
  readonly expanded?: boolean;
  readonly dimmed?: boolean;
  readonly disabled?: boolean;
  readonly reviving?: boolean;
  /**
   * `line` draws the label and its facts on one row and leaves the facts and
   * the menu key to hover, focus and the current row (the shared style contracts).
   */
  readonly layout?: 'stacked' | 'line';
  readonly actions?: readonly TreeRowAction[];
  readonly onNavigate: (route: AppRoute) => void;
  /** Called for a navigation intent before activation, such as hover/focus. */
  readonly onIntentStart?: () => void;
  /** Cancels preparation when the pointer/focus leaves this row. */
  readonly onIntentEnd?: () => void;
  readonly onToggle?: () => void;
  readonly onActivate?: () => void;
  readonly onAction?: (id: string) => void;
}

export function TreeRow({
  nodeId,
  parentId,
  level,
  label,
  accessibleLabel,
  actionTargetLabel,
  disambiguationContext,
  controlsId,
  icon,
  meta,
  route,
  selected = false,
  expanded,
  dimmed = false,
  disabled: disabledByCaller = false,
  reviving = false,
  layout = 'stacked',
  actions = [],
  onNavigate,
  onIntentStart,
  onIntentEnd,
  onToggle,
  onActivate,
  onAction,
}: TreeRowProps) {
  const [localMenuOpen, setLocalMenuOpen] = useState(false);
  const [menuFromRow, setMenuFromRow] = useState(false);
  const legacyTree = useContext(TreeNavigationContext);
  const rowRef = useRef<HTMLDivElement>(null);
  const menuId = useId();
  const tree = useRovingTreeRow();
  const binding = tree?.collection.itemProps(nodeId);
  const disabled = disabledByCaller || binding?.['aria-disabled'] === true;
  const menuOpen = tree ? tree.openActionKey === nodeId : localMenuOpen;
  const setMenuOpen = (open: boolean) => {
    if (tree) tree.changeActions(nodeId, open, menuId);
    else setLocalMenuOpen(open);
  };
  const actionTarget = actionTargetLabel ?? label;
  const menuItems: MenuEntry[] = actions.map((action) => ({
    id: action.id,
    label: action.label,
    reason: action.reason,
    icon: action.icon,
    danger: action.danger,
    disabled: action.disabled,
    href: action.route ? routePath(action.route) : undefined,
  }));

  const labelContent = (
    <>
      <span className="tree-row__icon" aria-hidden="true">
        {icon}
      </span>
      <span className="tree-row__content">
        <span className="tree-row__name" title={label}>
          {label}
        </span>
        {disambiguationContext === undefined ? null : (
          <span className="sr-only">{` ${disambiguationContext}${meta === undefined ? '' : ' '}`}</span>
        )}
        {meta === undefined ? null : <span className="tree-row__meta">{meta}</span>}
      </span>
    </>
  );

  return (
    <div
      className="tree-row"
      role="treeitem"
      ref={rowRef}
      tabIndex={legacyTree ? -1 : 0}
      {...binding}
      aria-label={accessibleLabel}
      aria-description={
        tree && actions.length > 0
          ? 'Press Shift+F10 or the Context Menu key for options.'
          : undefined
      }
      aria-keyshortcuts={
        (tree || legacyTree) && actions.length > 0 ? 'Shift+F10 ContextMenu' : undefined
      }
      aria-level={level}
      aria-expanded={expanded}
      aria-selected={binding?.['aria-selected'] ?? selected}
      aria-disabled={disabled || undefined}
      data-node-id={nodeId}
      data-parent-id={parentId}
      data-dimmed={dimmed ? '' : undefined}
      data-reviving={reviving ? '' : undefined}
      data-level={level}
      data-layout={layout}
      onMouseEnter={onIntentStart}
      onMouseLeave={onIntentEnd}
      onFocus={(event) => {
        binding?.onFocus?.(event);
        if (event.currentTarget.contains(event.target)) onIntentStart?.();
      }}
      onBlur={onIntentEnd}
      onKeyDown={(event) => {
        if (!(tree || legacyTree) || actions.length === 0) return;
        if (menuOpen && event.key === 'Tab') {
          setMenuOpen(false);
          // The portal is after the shell in DOM order, so resume from the row.
          const row = event.currentTarget;
          const dialog = row.closest<HTMLElement>('[role="dialog"]');
          const stops = focusable(dialog ?? document.body).filter(
            (stop) => !stop.closest('[role="menu"]'),
          );
          const next = stops[stops.indexOf(row) + (event.shiftKey ? -1 : 1)];
          const wrap = dialog ? (event.shiftKey ? stops.at(-1) : stops[0]) : undefined;
          const target = next ?? wrap;
          if (target) event.preventDefault();
          (target ?? row).focus();
        } else if (
          !tree &&
          event.target === event.currentTarget &&
          (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))
        ) {
          event.preventDefault();
          setMenuFromRow(true);
          setMenuOpen(true);
        }
      }}
    >
      {onToggle === undefined ? (
        <span className="tree-row__disclosure" />
      ) : (
        <button
          type="button"
          className="tree-row__disclosure"
          tabIndex={-1}
          aria-label={`${expanded === true ? 'Collapse' : 'Expand'} ${actionTarget}`}
          aria-expanded={expanded === true}
          aria-controls={controlsId}
          onClick={disabled ? undefined : onToggle}
        >
          {expanded === true ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        </button>
      )}
      {route === undefined && onToggle === undefined && onActivate === undefined ? (
        <span className="tree-row__label">{labelContent}</span>
      ) : route === undefined ? (
        <button
          type="button"
          className="tree-row__label"
          tabIndex={-1}
          aria-current={selected ? 'page' : undefined}
          aria-expanded={
            onActivate === undefined && onToggle !== undefined ? expanded === true : undefined
          }
          aria-controls={
            onActivate === undefined && onToggle !== undefined ? controlsId : undefined
          }
          onClick={disabled ? undefined : (onActivate ?? onToggle)}
        >
          {labelContent}
        </button>
      ) : (
        <a
          aria-label={accessibleLabel}
          className="tree-row__label"
          href={disabled ? undefined : routePath(route)}
          role={disabled ? 'link' : undefined}
          aria-disabled={disabled || undefined}
          tabIndex={-1}
          aria-current={selected ? 'page' : undefined}
          onClick={(event) => {
            if (disabled) {
              event.preventDefault();
              return;
            }
            if (
              event.button !== 0 ||
              event.metaKey ||
              event.ctrlKey ||
              event.shiftKey ||
              event.altKey
            ) {
              return;
            }
            event.preventDefault();
            onNavigate(route);
          }}
        >
          {labelContent}
        </a>
      )}
      {actions.length === 0 ? null : (
        <Menu
          id={menuId}
          open={menuOpen}
          align="end"
          items={menuItems}
          label={`Actions for ${actionTarget}`}
          returnFocusRef={menuFromRow ? rowRef : undefined}
          onClose={() => {
            setMenuOpen(false);
          }}
          onSelect={(id) => {
            setMenuOpen(false);
            const destination = actions.find((action) => action.id === id)?.route;
            if (destination) onNavigate(destination);
            else onAction?.(id);
          }}
          anchor={
            <button
              type="button"
              className="tree-row__menu"
              aria-label={`Options for ${actionTarget}`}
              title={`Options for ${label}`}
              tabIndex={tree || legacyTree ? -1 : undefined}
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              aria-controls={menuOpen ? menuId : undefined}
              onClick={() => {
                setMenuFromRow(false);
                setMenuOpen(!menuOpen);
              }}
            >
              <IconEllipsisOutline16 />
            </button>
          }
        />
      )}
    </div>
  );
}
