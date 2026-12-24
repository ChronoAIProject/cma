import type { AnswerContext } from '@cma/client';
import { tabStorage } from '../../state/persisted';
import { readInterruption, type InterruptionRecord } from '../transport/interruptionJournal';
import { agentTransportJournal } from '../transport/journal';
import { parseRecord, type InputRecord } from '../transport/journalRecord';
import { readSuggestion } from '../transport/legacySuggestionJournal';
import type {
  ConfirmedQueuedEdit,
  ManagedQueuedCommand,
  QueuedInputIntent,
} from '../transport/queuedInputJournal';

const storage = tabStorage();
const parsed = <Value>(name: string, none: Value) =>
  JSON.parse(storage.getItem(name) ?? JSON.stringify(none)) as Value;
const write = (name: string, value: unknown) => storage.setItem(name, JSON.stringify(value));
/** That version refused an answer to a message that it did not have. */
const requireKey = (saved: { readonly key: string } | null, key: string) => {
  if (saved?.key !== key) throw new Error('This tab has no such message.');
};

/**
 * A version of this page without `savedMessages`. This one still has the code for Stop and approvals.
 * What the other one saved about messages is written here with the same names and in the same form.
 */
export function earlierVersion(newProtocol = true) {
  const journal = agentTransportJournal(storage, 'person-1', 'agent-1', () => 'old-key');
  journal.select(newProtocol);
  const { key: record, epoch } = journal.record;
  const names = {
    interruption: `${record}:interruption:${epoch}`,
    suggestion: `${record}:suggestion:${epoch}`,
    queued: `${record}:queued-inputs:${epoch}`,
  };
  const current = () => parseRecord(storage.getItem(record)!, 'agent-1', epoch);
  const save = (input: InputRecord | null) => write(record, { ...current(), input });
  const read = () => current().input;
  const interruption = () => readInterruption(storage, names.interruption);
  const suggestion = () => readSuggestion(storage, names.suggestion);
  const changes = (name = names.queued) => parsed<readonly QueuedInputIntent[]>(name, []);

  return {
    selected: () => journal.selected(),
    readControl: () => journal.readControl(),
    retainControl: journal.retainControl.bind(journal),
    acceptedControl: journal.acceptedControl.bind(journal),
    read,
    retain(input: string, answerContext?: AnswerContext, afterTurnSequence?: number) {
      const key = 'old-key';
      save({ state: 'pending', key, input, receipt: null, answerContext, afterTurnSequence });
      return { key };
    },
    accepted(key: string, receipt: { readonly responseId: string; readonly commandId: string }) {
      requireKey(read(), key);
      save({ ...read()!, state: 'accepted', receipt });
    },
    refused(key: string) {
      requireKey(read(), key);
      save(null);
    },
    interruption: {
      read: interruption,
      retain: (saved: InterruptionRecord) => write(names.interruption, saved),
      accepted(key: string, receipt: NonNullable<InterruptionRecord['receipt']>) {
        requireKey(interruption(), key);
        write(names.interruption, { ...interruption(), receipt });
      },
      refused(key: string) {
        requireKey(interruption(), key);
        storage.removeItem(names.interruption);
      },
    },
    legacySuggestion: {
      read: suggestion,
      retain(input: string, answerContext: AnswerContext) {
        const key = 'old-key';
        write(names.suggestion, { key, input, answerContext, state: 'pending', receipt: null });
        return { key };
      },
      accepted(key: string, runId: string) {
        requireKey(suggestion(), key);
        write(names.suggestion, { ...suggestion(), state: 'accepted', receipt: { runId } });
      },
      refused(key: string) {
        requireKey(suggestion(), key);
        write(names.suggestion, null);
      },
    },
    queuedInputs: {
      /** What it saw of a message that waits, and the text that the message had then. */
      remember(seen: ManagedQueuedCommand, text: ConfirmedQueuedEdit) {
        const others = <Row extends { readonly commandId: string }>(name: string) =>
          parsed<readonly Row[]>(name, []).filter(({ commandId }) => commandId !== seen.commandId);
        const managed = `${names.queued}:managed`;
        const evidence = `${names.queued}:evidence:v1`;
        const confirmed = `${names.queued}:confirmed`;
        write(managed, [...new Set([...parsed<readonly string[]>(managed, []), seen.commandId])]);
        write(evidence, [...others(evidence), seen]);
        write(confirmed, [...others(confirmed), text]);
      },
      retain: (change: QueuedInputIntent) => write(names.queued, [...changes(), change]),
      /** The server refused an edit. Its text stays. */
      refused(change: QueuedInputIntent) {
        const unapplied = `${names.queued}:unapplied`;
        write(unapplied, [...changes(unapplied), change]);
        write(
          names.queued,
          changes().filter(({ key }) => key !== change.key),
        );
      },
      dismissExpiries: (ids: readonly string[]) => write(`${names.queued}:dismissed-expiries`, ids),
    },
  };
}
