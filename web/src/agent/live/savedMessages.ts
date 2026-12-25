import { attachmentMessage } from '../attachments';
import { acceptDraftCommand, readAgentDraft } from '../draftStorage';
import { earlierMessages, type RecordPlace } from './earlierMessages';
import { commandOf, type Delivery, type InputMessage, type SavedInput } from './input';
import { copyIsGone, mayHaveArrived, writeOlderRecords } from './olderRecords';

export interface SavedMessages {
  /** Once, when the conversation opens. */
  read(): SavedInput;
  /**
   * Before a request goes out, and after everything that happens to a message. It throws when
   * the browser refuses to save, because an unsaved message must not be sent, and when this tab
   * belongs to another account by now. A late answer must not bring back what a sign-out cleared.
   */
  write(input: SavedInput): void;
}

const nothing: SavedInput = { messages: [], changes: [], settled: [] };
/** A record of another version is not read. Raise it with every change that is not optional. */
const VERSION = 1;

export const RECORD_UNREADABLE =
  'Messages saved in this browser could not be read. Check the conversation before you send again.';
export const RECORD_UNSAVED =
  'This browser couldn’t save what became of your message. Keep this page open.';

/**
 * The one record of the messages of one Agent in this tab. It survives a reload.
 * `requireCurrent` fails once the tab belongs to another account. `unreadable` is called when the
 * page opens without what the record says.
 */
export function savedMessages(
  place: RecordPlace,
  requireCurrent: () => void,
  unreadable: () => void,
): SavedMessages {
  const { storage } = place;
  // It starts with the name that a sign-out clears, in every version.
  const key = `${place.key}:messages:${place.epoch}`;
  let written: string | undefined;
  const write = (input: SavedInput) => {
    requireCurrent();
    const record = JSON.stringify({ version: VERSION, ...input });
    // Much that happens to a message box says nothing about a message, for example its lock while
    // the page is left. This compares text, so another order of the fields only writes once more.
    if (record === written) return;
    storage.setItem(key, record);
    written = record;
    emptyMessageBox(place, input.messages);
    writeOlderRecords(place, input);
  };
  return {
    read() {
      const record = parsed(storage.getItem(key));
      if (record === 'unreadable') unreadable();
      const saved = record === 'unreadable' ? nothing : (record ?? nothing);
      let input = saved;
      try {
        const earlier = earlierMessages(place);
        input = withEarlier(saved, earlier);
        if (input !== saved || copyIsGone(place, saved, earlier.messages))
          input = { ...input, messages: input.messages.map(neverRepeated) };
        if (input !== saved) write(input);
      } catch {
        console.warn('Could not take over the messages of an earlier version of this page.');
      }
      return input;
    },
    write,
  };
}

/**
 * An earlier version also leaves the text of an unanswered message in the message box. There one
 * press would send it a second time. It is taken out if it is the text of a message shown here.
 */
function emptyMessageBox({ user, agent, storage }: RecordPlace, messages: readonly InputMessage[]) {
  try {
    const { commandKey, content, attachments } = readAgentDraft(user, agent, storage);
    const sent = messages.find(({ id }) => id === commandKey);
    if (sent && attachmentMessage(content, attachments) === sent.text)
      acceptDraftCommand(user, agent, sent.id, storage);
  } catch {
    // A draft that cannot be read is not in the message box either.
  }
}

/**
 * An earlier version was open in between, or it looks like that because the browser refused the
 * copy. What was sent there may have been this text again, and nothing in the conversation has to
 * show it yet. So nobody can say any more that a message is safe to repeat. The page still asks the
 * server whether it arrived.
 */
function neverRepeated(message: InputMessage): InputMessage {
  if (!message.request || !message.from || !mayHaveArrived(message)) return message;
  // Nobody can ask the server about this one. The conversation can still show it, by its place.
  const unknown: Delivery = { phase: 'unknown', because: 'not-recorded' };
  if (message.request.kind === 'interrupt') return { ...message, delivery: unknown };
  return { ...message, from: undefined };
}

/** A message that is known here, by its key or by its command, is not taken over again. */
function withEarlier(
  saved: SavedInput,
  earlier: Pick<SavedInput, 'messages' | 'changes'>,
): SavedInput {
  // Without an answer a message has no command. Two of those are still two messages.
  const names = (message: InputMessage) => [message.id, commandOf(message) ?? message.id];
  const known = new Set([
    ...saved.settled.map(({ commandId }) => commandId),
    ...saved.messages.flatMap(names),
  ]);
  const messages = earlier.messages.filter(
    (message) => !names(message).some((name) => known.has(name)),
  );
  const changes = earlier.changes.filter(
    ({ commandId }) => !saved.changes.some((row) => row.commandId === commandId),
  );
  if (messages.length === 0 && changes.length === 0) return saved;
  return {
    ...saved,
    messages: [...saved.messages, ...messages],
    changes: [...saved.changes, ...changes],
  };
}

function parsed(source: string | null): SavedInput | 'unreadable' | undefined {
  if (source === null) return undefined;
  try {
    const { version, ...saved } = JSON.parse(source) as SavedInput & { readonly version?: unknown };
    if (version === VERSION) return saved;
  } catch {
    // Handled like a record of another version.
  }
  return 'unreadable';
}
