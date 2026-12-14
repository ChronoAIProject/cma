import { focusTarget } from '../ui/focus';
import { useId, useRef, useState } from 'react';
import type { ComponentPropsWithRef, ReactNode } from 'react';
import type { AppRoute } from '../routing/routes';
import { routePath } from '../routing/routes';
import { Menu, type MenuEntry } from '../ui/Menu';
import { useTreeCollection } from '../ui/treeCollectionContext';
import { focusable } from '../ui/plate';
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
  readonly quick?: boolean;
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
  readonly description?: string;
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
  readonly children?: ReactNode;
  readonly branchNotice?: ReactNode;
}

export function TreeRow({
  nodeId,
  parentId,
  level,
  label,
  accessibleLabel,
  description,
  actionTargetLabel,
  disambiguationContext,
  controlsId,
  icon,
  meta,
  route,
  selected = false,
  expanded,
  dimmed = false,
  disabled = false,
  reviving = false,
  layout = 'stacked',
  actions = [],
  onNavigate,
  onIntentStart,
  onIntentEnd,
  onToggle,
  onActivate,
  onAction,
  children,
  branchNotice,
}: TreeRowProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [menuFromRow, setMenuFromRow] = useState(false);
  const collection = useTreeCollection();
  const Disclosure = collection?.TreeDisclosure ?? 'button';
  const Item = collection?.TreeItem;
  const rowRef = useRef<HTMLDivElement>(null);
  const menuId = useId();
  const labelId = useId();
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
      <span id={labelId} className="tree-row__content">
        <span className="tree-row__name" title={label}>
          {label}
        </span>
        {disambiguationContext === undefined ? null : (
          <span className="sr-only">{` ${disambiguationContext}${meta === undefined ? '' : ' '}`}</span>
        )}
        {meta === undefined ? null : (
          <>
            {' '}
            <span className="tree-row__meta">{meta}</span>
          </>
        )}
      </span>
    </>
  );

  const row: Omit<ComponentPropsWithRef<'div'>, 'ref'> = {
    className: 'tree-row',
    role: 'treeitem',
    'aria-label': accessibleLabel,
    'aria-description': description,
    'aria-labelledby': collection && !accessibleLabel ? labelId : undefined,
    tabIndex: collection ? -1 : 0,
    'aria-keyshortcuts': collection && actions.length > 0 ? 'Shift+F10 ContextMenu' : undefined,
    'aria-level': level,
    'aria-expanded': expanded,
    'aria-selected': selected,
    'aria-disabled': disabled || undefined,
    onMouseEnter: onIntentStart,
    onMouseLeave: onIntentEnd,
    onFocus: onIntentStart,
    onBlur: onIntentEnd,
    onKeyDown: (event) => {
      if (
        collection &&
        event.target === event.currentTarget &&
        (event.key === 'Enter' || event.key === ' ')
      ) {
        event.preventDefault();
        event.currentTarget.querySelector<HTMLElement>('.tree-row__label')?.click();
        return;
      }
      if (!collection || actions.length === 0) return;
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
        focusTarget(target ?? row);
      } else if (
        event.target === event.currentTarget &&
        (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))
      ) {
        event.preventDefault();
        setMenuFromRow(true);
        setMenuOpen(true);
      }
    },
    children: (
      <>
        {onToggle === undefined ? (
          <span className="tree-row__disclosure" />
        ) : (
          <Disclosure
            type="button"
            className="tree-row__disclosure"
            tabIndex={-1}
            aria-label={`${expanded === true ? 'Collapse' : 'Expand'} ${actionTarget}`}
            aria-expanded={expanded === true}
            aria-controls={controlsId}
            onClick={collection ? undefined : onToggle}
          >
            {expanded === true ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
          </Disclosure>
        )}
        {route === undefined && onToggle === undefined && onActivate === undefined ? (
          <span className="tree-row__label">{labelContent}</span>
        ) : route === undefined ? (
          <button
            type="button"
            className="tree-row__label"
            aria-description={description}
            tabIndex={-1}
            aria-current={selected ? 'page' : undefined}
            aria-expanded={
              onActivate === undefined && onToggle !== undefined ? expanded === true : undefined
            }
            aria-controls={
              onActivate === undefined && onToggle !== undefined ? controlsId : undefined
            }
            onClick={onActivate ?? onToggle}
          >
            {labelContent}
          </button>
        ) : (
          <a
            aria-label={accessibleLabel}
            aria-description={description}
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
        {actions.some(({ quick }) => quick) ? (
          <span className="tree-row__quick-actions">
            {actions
              .filter(({ quick }) => quick)
              .map((action) => (
                <button
                  key={action.id}
                  type="button"
                  className="tree-row__menu"
                  aria-label={`${action.label} ${actionTarget}`}
                  title={action.reason ?? action.label}
                  tabIndex={collection ? -1 : undefined}
                  disabled={action.disabled}
                  onKeyDown={(event) => {
                    if (event.key === 'Enter' || event.key === ' ') event.stopPropagation();
                  }}
                  onClick={(event) => {
                    event.stopPropagation();
                    onAction?.(action.id);
                  }}
                >
                  {action.icon}
                </button>
              ))}
          </span>
        ) : null}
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
                tabIndex={collection ? -1 : undefined}
                aria-label={`Options for ${actionTarget}`}
                title={`Options for ${label}`}
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                aria-controls={menuOpen ? menuId : undefined}
                onKeyDown={(event) => {
                  // React Aria's row press can cancel the Options button's native click.
                  if (event.key === 'Enter' || event.key === ' ') event.stopPropagation();
                }}
                onClick={() => {
                  setMenuFromRow(false);
                  setMenuOpen((open) => !open);
                }}
              >
                <IconEllipsisOutline16 />
              </button>
            }
          />
        )}
      </>
    ),
  };
  const styled = {
    ...row,
    'data-node-id': nodeId,
    'data-parent-id': parentId,
    'data-dimmed': dimmed ? '' : undefined,
    'data-reviving': reviving ? '' : undefined,
    'data-level': level,
    'data-layout': layout,
  };
  return Item ? (
    <Item
      nodeId={nodeId}
      label={label}
      controlsId={controlsId}
      row={styled}
      rowRef={rowRef}
      branchNotice={branchNotice}
    >
      {children}
    </Item>
  ) : children === undefined ? (
    <div {...styled} ref={rowRef} />
  ) : (
    <div className="resource-tree__branch">
      <div {...styled} ref={rowRef} />
      <div id={controlsId} hidden={!expanded}>
        {expanded ? <div role="group">{children}</div> : null}
      </div>
    </div>
  );
}
