import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { Modal } from '../ui/Modal';
import { useRovingCollection } from '../ui/collection/useRovingCollection';
import { IconSearchOutline16 } from '../ui/icons';
import './CommandMenu.css';

/** One thing the menu can jump to or do. */
export interface Command {
  readonly id: string;
  readonly group: string;
  readonly label: string;
  /** A second line that tells similar labels apart, such as where an Agent lives. */
  readonly meta?: string;
  /** A trailing word such as a status. Searched as well as shown. */
  readonly hint?: string;
  /** Explicit lookup terms, such as canonical resource IDs, that are not displayed. */
  readonly searchTerms?: readonly string[];
  /** Lowercase queries that select this command first when they match in full. */
  readonly preferredQueries?: readonly string[];
  readonly icon?: ReactNode;
  readonly run: () => void;
}

/** Enough to find anything by typing; more would only be scrolled past. */
const RESULT_LIMIT = 60;

export function filterCommands(commands: readonly Command[], query: string): Command[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return commands.slice(0, RESULT_LIMIT);
  const phrase = words.join(' ');
  const preferred = commands.find((command) => command.preferredQueries?.includes(phrase));
  const matched = commands.filter((command) => {
    if (command === preferred) return false;
    const text = [
      command.label,
      command.meta,
      command.hint,
      command.group,
      ...(command.searchTerms ?? []),
    ]
      .filter(Boolean)
      .join(' ')
      .toLowerCase();
    return words.every((word) => text.includes(word));
  });
  if (preferred) matched.unshift(preferred);
  return matched.slice(0, RESULT_LIMIT);
}

/**
 * The command menu — the shared style contractsand §15.
 *
 * It only ever shows what the shell has already read: opening it starts no
 * request and no work, so it can be summoned as often as somebody likes.
 * A combobox over a listbox, so focus stays in the field while the arrow keys
 * move the active option, which is what makes typing and choosing one motion.
 */
export function CommandMenu({
  open,
  onClose,
  commands,
}: {
  readonly open: boolean;
  readonly onClose: () => void;
  readonly commands: readonly Command[];
}) {
  return (
    <Modal open={open} onClose={onClose} title="Command menu" headless placement="command-menu">
      <CommandList commands={commands} onClose={onClose} />
    </Modal>
  );
}

function CommandList({
  commands,
  onClose,
}: {
  readonly commands: readonly Command[];
  readonly onClose: () => void;
}) {
  const id = useId();
  const [query, setQuery] = useState('');
  const results = useMemo(() => {
    const counts = new Map<string, number>();
    for (const command of commands) counts.set(command.id, (counts.get(command.id) ?? 0) + 1);
    return filterCommands(
      commands.filter(({ id }) => counts.get(id) === 1),
      query,
    );
  }, [commands, query]);
  const groups = useMemo(() => {
    const ordered: { readonly name: string; readonly items: Command[] }[] = [];
    for (const command of results) {
      const group = ordered.find(({ name }) => name === command.group);
      if (group) group.items.push(command);
      else ordered.push({ name: command.group, items: [command] });
    }
    return ordered;
  }, [results]);
  const drawn = useMemo(() => groups.flatMap(({ items }) => items), [groups]);
  const items = useMemo(() => drawn.map(({ id }) => ({ key: id })), [drawn]);
  const rootRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const collection = useRovingCollection({
    id: `${id}-list`,
    rootRef,
    inputRef,
    items,
    focusMode: 'activedescendant',
    role: 'listbox',
    queryKey: query,
    onActivate: (key) => {
      const command = drawn.find(({ id }) => id === key);
      if (!command) return;
      onClose();
      command.run();
    },
  });

  return (
    <div className="command-menu__body">
      <div className="command-menu__field">
        <IconSearchOutline16 />
        <input
          className="command-menu__input"
          {...collection.inputProps}
          ref={inputRef}
          aria-label="Search commands"
          placeholder="Search agents, sandboxes, workspaces…"
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <kbd className="command-menu__esc">Esc</kbd>
      </div>
      <div
        {...collection.rootProps}
        ref={rootRef}
        className="command-menu__list"
        aria-label="Results"
      >
        {drawn.length === 0 ? (
          <p className="command-menu__empty" role="status">
            No results.
          </p>
        ) : (
          groups.map((group, groupIndex) => (
            // Indexed ids: a group name such as "Go to" contains a space, and
            // aria-labelledby reads a space as a separator between two ids.
            <div
              key={group.name}
              role="group"
              aria-labelledby={`${id}-group-${String(groupIndex)}`}
            >
              <div
                className="command-menu__group"
                id={`${id}-group-${String(groupIndex)}`}
                role="presentation"
              >
                {group.name}
              </div>
              {group.items.map((command) => (
                <div
                  key={command.id}
                  {...collection.itemProps(command.id)}
                  className="command-menu__option"
                >
                  {command.icon === undefined ? null : (
                    <span className="command-menu__icon" aria-hidden="true">
                      {command.icon}
                    </span>
                  )}
                  <span className="command-menu__text">
                    <span className="command-menu__label">{command.label}</span>
                    {command.meta === undefined ? null : (
                      <span className="command-menu__meta">{command.meta}</span>
                    )}
                  </span>
                  {command.hint === undefined ? null : (
                    <span className="command-menu__hint">{command.hint}</span>
                  )}
                </div>
              ))}
            </div>
          ))
        )}
      </div>
    </div>
  );
}

/**
 * ⌘K on Apple keyboards, Ctrl+K elsewhere, toggles the menu from anywhere.
 *
 * Skipped while an input method is composing, where the same chord can belong
 * to the composition rather than to the page.
 */
export function useCommandShortcut(toggle: () => void, enabled = true) {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.isComposing || event.altKey || event.shiftKey) return;
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'k') return;
      event.preventDefault();
      toggle();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [toggle, enabled]);
}
