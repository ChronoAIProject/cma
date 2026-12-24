import { attachmentMessage } from '../attachments';
import { acceptDraftCommand, readAgentDraft } from '../draftStorage';
import { earlierMessages, type RecordPlace } from './earlierMessages';
import type { InputMessage, QueueChange, SavedInput } from './input';
import { writeOlderRecords } from './olderRecords';

export interface SavedMessages {
  /** Once, when the conversation opens. */
  read(): SavedInput;
  /**
   * Before a request goes out, and after everything that happens to a message. It throws when
   * the browser refuses to save, because an unsaved message must not be sent.
   */
  write(input: SavedInput): void;
}

const nothing: SavedInput = { messages: [], changes: [], settled: [] };

/** The one record of the messages this tab sent to one Agent. It survives a reload. */
export function savedMessages(place: RecordPlace): SavedMessages {
  const { storage } = place;
  // It starts with the name that a sign-out clears, in every version.
  const key = `${place.key}:messages:${place.epoch}`;
  const write = (input: SavedInput) => {
    storage.setItem(key, JSON.stringify(input));
    emptyMessageBox(place, input.messages);
    writeOlderRecords(place, input);
  };
  return {
    read() {
      const saved = parsed(storage.getItem(key)) ?? nothing;
      let input = saved;
      try {
        const earlier = earlierMessages(place);
        if (earlier.messages.length === 0 && earlier.changes.length === 0) return saved;
        input = withEarlier(saved, earlier);
        write(input);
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

function withEarlier(
  saved: SavedInput,
  { messages, changes }: Pick<SavedInput, 'messages' | 'changes'>,
): SavedInput {
  const isNew = ({ id }: InputMessage) => !saved.messages.some((row) => row.id === id);
  const isFree = ({ commandId }: QueueChange) =>
    !saved.changes.some((row) => row.commandId === commandId);
  return {
    ...saved,
    messages: [...saved.messages, ...messages.filter(isNew)],
    changes: [...saved.changes, ...changes.filter(isFree)],
  };
}

function parsed(source: string | null): SavedInput | undefined {
  if (source === null) return undefined;
  try {
    const value = JSON.parse(source) as Partial<SavedInput> | null;
    if (
      Array.isArray(value?.messages) &&
      Array.isArray(value.changes) &&
      Array.isArray(value.settled)
    )
      return value as SavedInput;
  } catch {
    // Handled like a record of another shape.
  }
  console.warn('Could not read the saved messages of this tab.');
  return undefined;
}
