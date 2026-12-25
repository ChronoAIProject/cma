import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
  type RefObject,
} from 'react';
import { forgetAnnouncements } from '../../ui/announcements';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { PressButton } from '../../ui/Button';
import { IconWarningOutline16 } from '../../ui/icons';
import { recoveryOrder } from '../../ui/focus/recoveryPolicy';
import { recoverFocus } from '../../ui/plate';
import { presentUserMessage } from '../attachments';
import { UserMessage } from '../UserMessage';
import {
  isSent,
  messageView,
  onScreen,
  type Input,
  type MessageView,
  type QueueView,
} from './input';
import styles from './InputMessages.module.css';

export type MessageAction = MessageView['actions'][number]['type'];

/** The messages of this tab that the conversation does not show yet, and what can be done now. */
export function InputMessages({
  placement,
  input,
  queue,
  sentElsewhere = false,
  box,
  onAction,
  find,
  mayTakeFocus,
}: {
  readonly placement?: string;
  /** From `useCurrentInput`. */
  readonly input: Input;
  /** Absent if this page shows no list of what waits. */
  readonly queue?: QueueView;
  /** The conversation shows the messages about which nobody has to decide anything. */
  readonly sentElsewhere?: boolean;
  /** A text goes back into an empty message box only. `none`: this person may not write. */
  readonly box: 'empty' | 'in-use' | 'none';
  /** The button shows that it is at work until the promise ends. */
  readonly onAction: (id: string, action: MessageAction) => Promise<void> | void;
  /** Where the focus goes when its button has left together with the last line. */
  readonly find: (place: 'message box' | 'conversation') => HTMLElement | null | undefined;
  /** Nobody uses the focus now. Absent if a refusal never takes it. */
  readonly mayTakeFocus?: () => boolean;
}) {
  const { others } = onScreen(input, queue);
  const rows = (sentElsewhere ? others.filter((row) => !isSent(row)) : others).map((message) => {
    const { id, text } = message;
    const view = messageView(input, message);
    return { id, text, view, undecided: view.actions.length > 0 || input.inBox === id };
  });
  const list = useRef<HTMLOListElement>(null);
  useRevealed(list, rows);
  useFocusOnRefusal(list, input, rows, mayTakeFocus);
  const onFocusLost = useFocusAfterButton(
    list,
    rows.map(({ id }) => id),
    input.inBox,
    find,
  );
  const empty = rows.length === 0;
  // They name the texts of the messages, so they leave the page together with these.
  useEffect(() => (empty ? undefined : forgetAnnouncements), [empty]);
  if (empty) return null;
  return (
    <section
      className={[styles.messages, placement].filter(Boolean).join(' ')}
      aria-label="Message status"
    >
      <ol className={styles.list} ref={list}>
        {rows.map(({ id, text, view }) => (
          <li key={id}>
            <article
              aria-label={view.showsText && text === '' ? NAMELESS : 'You'}
              data-message-key={`local:${id}`}
              tabIndex={-1}
            >
              {view.showsText ? <Text text={text} /> : null}
              <div className={view.failed ? styles.failure : styles.status}>
                {view.failed ? <IconWarningOutline16 /> : null}
                <AsyncStatus
                  kind={view.failed ? 'error' : 'refresh'}
                  message={view.status}
                  announcement={announcement(text, view)}
                />
              </div>
              {view.text === undefined ? null : <p className={styles.reason}>{view.text}</p>}
              {view.actions.length === 0 ? null : (
                <Actions
                  id={id}
                  text={view.showsText ? text : ''}
                  actions={view.actions}
                  box={box}
                  act={(action) => onAction(id, action)}
                  onFocusLost={onFocusLost}
                />
              )}
            </article>
          </li>
        ))}
      </ol>
    </section>
  );
}

/** Several messages can wait, so it says which one, what became of it and why. */
function announcement(text: string, { status, text: reason }: MessageView) {
  const { copyText } = presentUserMessage(text);
  const start = copyText.length > 60 ? `${copyText.slice(0, 60)}…` : copyText;
  const which = start === '' ? 'Your message' : `Your message “${start}”`;
  return [`${which}: ${status.replace(/\.$/, '')}`, reason].filter(Boolean).join('. ');
}

function Actions({
  id,
  text,
  actions,
  box,
  act,
  onFocusLost,
}: {
  readonly id: string;
  /** Empty if it stands somewhere else, or if nobody knows it. */
  readonly text: string;
  readonly actions: MessageView['actions'];
  readonly box: 'empty' | 'in-use' | 'none';
  readonly act: (action: MessageAction) => Promise<void> | void;
  readonly onFocusLost: (id: string) => void;
}) {
  const hint = useId();
  const [copy, setCopy] = useState<{ readonly done: boolean }>();
  const buttons = useRef<HTMLDivElement>(null);
  // Whoever presses has to see that it worked, also the second time.
  useLayoutEffect(() => {
    if (copy) reveal(buttons.current?.closest('li'));
  }, [copy]);
  const copyText = async () => {
    try {
      await navigator.clipboard.writeText(presentUserMessage(text).copyText);
      setCopy({ done: true });
    } catch {
      setCopy({ done: false });
    }
  };
  const lost = useCallback(() => onFocusLost(id), [id, onFocusLost]);
  const waitsForBox =
    box === 'in-use' && text !== '' && actions.some(({ type }) => type === 'returned');
  const button = ({ type, label, enabled }: (typeof actions)[number]) =>
    type === 'returned' && box === 'none' ? null : (
      <ActionButton
        key={type}
        label={label}
        // The safe answer has the outline, as in every other notice.
        variant={type === 'discarded' ? undefined : 'outline'}
        enabled={enabled && (type !== 'returned' || box === 'empty')}
        describedBy={type === 'returned' && waitsForBox ? hint : undefined}
        act={() => act(type)}
        onFocusLost={lost}
      />
    );
  return (
    <>
      <div className={styles.actions} ref={buttons}>
        {actions.filter(({ type }) => type !== 'discarded').map(button)}
        {text === '' ? null : (
          <ActionButton label="Copy message" enabled act={copyText} onFocusLost={lost} />
        )}
        {actions.filter(({ type }) => type === 'discarded').map(button)}
        {waitsForBox ? <p id={hint}>To restore it, empty the message box first.</p> : null}
      </div>
      {copy === undefined ? null : (
        <AsyncStatus
          className={styles.status}
          kind={copy.done ? 'complete' : 'error'}
          message={
            copy.done
              ? 'Message text copied.'
              : 'Could not copy. Select the message text and copy it manually.'
          }
        />
      )}
    </>
  );
}

/** After a page load the text comes with the conversation, which can take longer. */
const NAMELESS = 'Previously submitted message';
function Text({ text }: { readonly text: string }) {
  return text === '' ? <p>{NAMELESS}</p> : <UserMessage message={presentUserMessage(text)} />;
}

function ActionButton({
  label,
  variant,
  enabled,
  describedBy,
  act,
  onFocusLost,
}: {
  readonly label: string;
  readonly variant?: ComponentProps<typeof PressButton>['variant'];
  readonly enabled: boolean;
  readonly describedBy?: string;
  readonly act: () => Promise<void> | void;
  /** The button has left the page while it had the focus. */
  readonly onFocusLost: () => void;
}) {
  const id = useId();
  // This runs before the button leaves the page, so it still has the focus here.
  useLayoutEffect(
    () => () => {
      if (document.activeElement?.id === id) onFocusLost();
    },
    [id, onFocusLost],
  );
  const [working, setWorking] = useState(false);
  const press = async () => {
    if (working) return;
    setWorking(true);
    try {
      await act();
    } finally {
      setWorking(false);
    }
  };
  return (
    <PressButton
      id={id}
      size="sm"
      variant={variant}
      isDisabled={!enabled}
      aria-describedby={describedBy}
      busy={working}
      onPress={() => void press()}
    >
      {label}
    </PressButton>
  );
}

/** Only the list moves: `scrollIntoView` would also move the page. */
function reveal(row: Element | null | undefined) {
  const box = row?.closest('ol')?.parentElement;
  if (!box || !row) return;
  // Its border covers what is behind it.
  const border = box.clientTop;
  const above = row.getBoundingClientRect().top - box.getBoundingClientRect().top - border;
  if (above < 0) box.scrollTop += above;
  // Last, because the buttons are at the end of the row.
  const below = row.getBoundingClientRect().bottom - box.getBoundingClientRect().bottom + border;
  if (below > 0) box.scrollTop += below;
}

/**
 * Scrolls to the first message that starts to need a decision, so that its buttons are not below
 * the edge.
 */
function useRevealed(
  list: RefObject<HTMLOListElement | null>,
  rows: readonly { readonly id: string; readonly undecided: boolean }[],
) {
  const known = useRef<ReadonlySet<string>>(new Set());
  useLayoutEffect(() => {
    const next = rows.findIndex(({ id, undecided }) => undecided && !known.current.has(id));
    // An automatic check that finds nothing out is no new decision.
    const seen = rows.filter(({ id, undecided }) => undecided || known.current.has(id));
    known.current = new Set(seen.map(({ id }) => id));
    reveal(list.current?.children[next]);
  });
}

/**
 * Whoever has just sent a message is put in front of the reason why it was refused. A message that
 * was sent before this page opened takes no focus.
 */
function useFocusOnRefusal(
  list: RefObject<HTMLOListElement | null>,
  { messages }: Input,
  rows: readonly { readonly id: string }[],
  mayTakeFocus: (() => boolean) | undefined,
) {
  const sent = useRef(new Set<string>());
  useLayoutEffect(() => {
    let refused: string | undefined;
    for (const { id, delivery } of messages)
      if (delivery.phase === 'sending') sent.current.add(id);
      else if (delivery.phase === 'refused' && sent.current.delete(id)) refused = id;
    if (refused === undefined || !mayTakeFocus?.()) return;
    const row = list.current?.children[rows.findIndex(({ id }) => id === refused)];
    recoverFocus(row?.querySelector('article'), { preventScroll: true });
  });
}

/**
 * The focus follows what the button was about: a text that went back to the message box, else its
 * line, the next one, the one before, or the conversation. The box gets it with its text only,
 * because it opens the keyboard of a phone.
 */
function useFocusAfterButton(
  list: RefObject<HTMLOListElement | null>,
  ids: readonly string[],
  inBox: string | undefined,
  find: ComponentProps<typeof InputMessages>['find'],
) {
  const before = useRef(ids);
  const lost = useRef<string>(undefined);
  useLayoutEffect(() => {
    const id = lost.current;
    const order = before.current;
    lost.current = undefined;
    before.current = ids;
    if (id === undefined) return;
    if (inBox === id) {
      recoverFocus(find('message box'));
      return;
    }
    const next = recoveryOrder(id, order, ids)[0];
    const row = next === undefined ? undefined : list.current?.children[ids.indexOf(next)];
    recoverFocus(row?.querySelector('article') ?? find('conversation'), { preventScroll: true });
    reveal(row);
  });
  return useCallback((id: string) => void (lost.current = id), []);
}
