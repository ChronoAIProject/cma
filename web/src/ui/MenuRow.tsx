import { createContext, useContext, type ReactNode } from 'react';
import { Header, MenuItem, MenuSection, Separator, Text } from 'react-aria-components';
import { IconCheckOutline16 } from './icons';
import type { MenuEntry, MenuItem as MenuItemProps } from './Menu';

export const MenuEntriesContext = createContext<readonly MenuEntry[]>([]);

function LiveMenuLabel({ id, label }: { readonly id: string; readonly label: ReactNode }) {
  const entry = useContext(MenuEntriesContext).find((item) => item.id === id);
  // Labels can contain refs that the caller reads in a layout or passive effect.
  return entry && !('type' in entry) ? entry.label : label;
}

export function menuCollection(
  entries: readonly MenuEntry[],
  selected: readonly string[],
  choosing: boolean,
  onSelect: (key: string) => void,
) {
  const collection = [];
  let group: { id: string; label: string; rows: React.ReactElement[] } | undefined;
  const flush = () => {
    if (!group) return;
    collection.push(
      <MenuSection key={group.id} id={group.id}>
        <Header className="react-aria-Header menu__label">{group.label}</Header>
        {group.rows}
      </MenuSection>,
    );
    group = undefined;
  };

  for (const entry of entries) {
    if (!('type' in entry)) {
      const row = renderItem(entry, selected.includes(entry.id), choosing, onSelect);
      if (group) group.rows.push(row);
      else collection.push(row);
    } else if (entry.type === 'label') {
      flush();
      group = { id: entry.id, label: entry.text, rows: [] };
    } else if (entry.type === 'separator') {
      flush();
      collection.push(<Separator key={entry.id} id={entry.id} />);
    } else {
      flush();
      collection.push(
        <MenuSection
          key={entry.id}
          id={entry.id}
          className="react-aria-MenuSection menu__choice-group"
        >
          <Header className="react-aria-Header menu__label">{entry.text}</Header>
          {entry.choices.map((choice) =>
            renderItem(
              { ...choice, role: 'menuitemradio' },
              choice.id === entry.selectedId,
              false,
              onSelect,
              true,
            ),
          )}
        </MenuSection>,
      );
    }
  }

  flush();
  return collection;
}

function renderItem(
  entry: MenuItemProps,
  selected: boolean,
  choosing: boolean,
  onSelect: (key: string) => void,
  compact = false,
) {
  const unavailable = entry.disabled === true;
  const href = unavailable ? undefined : entry.href;
  const className = [
    'react-aria-MenuItem',
    entry.danger ? 'menu__item--danger' : '',
    compact ? 'menu__choice' : '',
  ]
    .filter(Boolean)
    .join(' ');
  const role = entry.role ?? (choosing ? 'menuitemradio' : 'menuitem');
  const label = typeof entry.label === 'string' ? entry.label : undefined;

  return (
    <MenuItem
      key={entry.id}
      id={entry.id}
      href={href}
      textValue={label}
      className={className}
      data-id={entry.id}
      data-has-reason={entry.reason === undefined ? undefined : ''}
      render={(props) => {
        // RAC uses one selection mode per collection. The adapter also supports
        // mixed commands and independent choices with caller-owned selection.
        const semantics = {
          role,
          'aria-checked': role === 'menuitem' ? undefined : selected,
          'aria-disabled': unavailable,
          'data-disabled': unavailable || undefined,
          'data-selected': selected || undefined,
        };
        if (!('href' in props)) {
          return (
            <div
              {...props}
              {...semantics}
              onKeyDown={(event) => {
                if (!compact || (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight')) {
                  props.onKeyDown?.(event);
                  return;
                }
                const choices = Array.from(
                  event.currentTarget.parentElement?.querySelectorAll<HTMLElement>(
                    '.menu__choice',
                  ) ?? [],
                );
                const current = choices.indexOf(event.currentTarget);
                const offset = event.key === 'ArrowRight' ? 1 : -1;
                choices[(current + offset + choices.length) % choices.length]?.focus();
                event.preventDefault();
                event.stopPropagation();
              }}
            />
          );
        }
        return (
          <a
            {...props}
            {...semantics}
            onClick={(event) => {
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
              props.onClick?.(event);
            }}
          />
        );
      }}
      onAction={() => {
        if (!unavailable) onSelect(entry.id);
      }}
    >
      {entry.icon && (
        <span className="menu__icon" aria-hidden="true">
          {entry.icon}
        </span>
      )}
      <span className="menu__itemlabel">
        <Text slot="label">
          <span className={entry.reason ? 'menu__labeltext' : undefined}>
            {label ?? <LiveMenuLabel id={entry.id} label={entry.label} />}
          </span>
          {!entry.role && entry.reason && (
            <>
              {' '}
              <span className="menu__reason">{entry.reason}</span>
            </>
          )}
        </Text>
        {entry.role && entry.reason && (
          <Text slot="description" className="menu__reason">
            {entry.reason}
          </Text>
        )}
      </span>
      {selected && !compact ? <IconCheckOutline16 className="menu__check" /> : null}
    </MenuItem>
  );
}
