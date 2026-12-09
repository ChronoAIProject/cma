import { useEffect, useInsertionEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode, RefObject } from 'react';
import { flushSync } from 'react-dom';
import { focusLostToDocument, focusTarget } from '../ui/focus';
import { ComboBox } from '../ui/ComboBox';
import { Modal } from '../ui/Modal';
import { usePresenceExiting } from '../ui/Presence';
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
  /** Warm the selected destination's code without starting its data reads. */
  readonly prepare?: () => void;
  /** Restore opener focus before the destination observes focus changes. */
  readonly navigates?: boolean;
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
 * The command menu — the shared style contracts and §15.
 *
 * It only ever shows what the shell has already read: opening it starts no
 * data request. A matching search may prepare the destination module.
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
  const input = useRef<HTMLInputElement>(null);
  const opener = useRef<Element | null>(null);
  const [routeHandoff, setRouteHandoff] = useState(false);
  useInsertionEffect(() => {
    if (open) opener.current = document.activeElement;
  }, [open]);
  if (open && routeHandoff) setRouteHandoff(false);
  // Ordinary dismissal keeps the shared Modal's inert exit frame.
  if (!open && routeHandoff) return null;

  return (
    <Modal open={open} onClose={onClose} title="Command menu" headless placement="command-menu">
      <CommandList
        commands={commands}
        inputRef={input}
        onChoose={(command) => {
          if (command.navigates) {
            // Finish focus restoration before a lazy destination starts watching
            // for user focus changes. React Aria's later restoration then yields.
            flushSync(() => {
              setRouteHandoff(true);
              onClose();
            });
            if (focusLostToDocument() && opener.current instanceof HTMLElement)
              focusTarget(opener.current, { preventScroll: true });
          } else onClose();
          command.run();
        }}
      />
    </Modal>
  );
}

function CommandList({
  commands,
  inputRef,
  onChoose,
}: {
  readonly commands: readonly Command[];
  readonly inputRef: RefObject<HTMLInputElement | null>;
  readonly onChoose: (command: Command) => void;
}) {
  const [query, setQuery] = useState('');
  const exiting = usePresenceExiting();
  // An exiting ancestor can close the modal while the command owner remains open.
  if (exiting && query) setQuery('');
  const results = useMemo(() => filterCommands(commands, query), [commands, query]);
  useEffect(() => {
    if (query.trim()) results[0]?.prepare?.();
  }, [query, results]);
  const groups = useMemo(() => {
    const ordered: { name: string; options: { id: string; text: string; content: ReactNode }[] }[] =
      [];
    for (const command of results) {
      const option = {
        id: command.id,
        text: [command.label, command.meta, command.hint].filter(Boolean).join(' '),
        content: (
          <>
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
          </>
        ),
      };
      const group = ordered.find(({ name }) => name === command.group);
      if (group) group.options.push(option);
      else ordered.push({ name: command.group, options: [option] });
    }
    return ordered;
  }, [results]);

  return (
    <ComboBox
      label="Search commands"
      listLabel="Results"
      query={query}
      inputRef={inputRef}
      onQueryChange={setQuery}
      onChoose={(id) => {
        const command = results.find((entry) => entry.id === id);
        if (command) onChoose(command);
      }}
      options={groups.flatMap((group) => group.options)}
      groups={groups}
      open
      commandNavigation
      className="command-menu__body"
      inputClassName="command-menu__input"
      placeholder="Search agents, sandboxes, workspaces…"
      listClassName="command-menu__list"
      optionClassName="command-menu__option"
      groupClassName="command-menu__group"
      field={(input) => (
        <div className="command-menu__field">
          <IconSearchOutline16 />
          {input}
          <kbd className="command-menu__esc">Esc</kbd>
        </div>
      )}
      empty="No results."
      emptyClassName="command-menu__empty"
    />
  );
}
