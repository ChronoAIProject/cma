import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode, RefObject } from 'react';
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
  /** Route changes wait for the dialog to release its focus scope. */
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
  const input = useRef<HTMLInputElement>(null);
  const [pending, setPending] = useState<{ command: Command; dialog: Element }>();
  const [previousOpen, setPreviousOpen] = useState(open);
  if (previousOpen !== open) {
    setPreviousOpen(open);
    if (open) setPending(undefined);
  }

  useEffect(() => {
    if (open || !pending) return;
    let frame: number | undefined;
    const afterExit = () => {
      if (pending.dialog.isConnected) return;
      observer.disconnect();
      // React Aria restores focus on the next frame after removing its focus scope.
      frame = requestAnimationFrame(() => {
        setPending(undefined);
        pending.command.run();
      });
    };
    const observer = new MutationObserver(afterExit);
    observer.observe(document.body, { childList: true, subtree: true });
    afterExit();
    return () => {
      observer.disconnect();
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [open, pending]);

  return (
    <Modal open={open} onClose={onClose} title="Command menu" headless placement="command-menu">
      <CommandList
        commands={commands}
        inputRef={input}
        onChoose={(command) => {
          const dialog = input.current?.closest('[role="dialog"]');
          if (command.navigates && dialog) setPending({ command, dialog });
          onClose();
          if (!command.navigates || !dialog) command.run();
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
  // A reopen during the dialog exit animation starts a new search as well.
  if (exiting && query) setQuery('');
  const results = useMemo(() => filterCommands(commands, query), [commands, query]);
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
