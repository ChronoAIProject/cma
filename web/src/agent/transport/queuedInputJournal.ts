import { queuedOutcomeText, type QueuedInputOutcome } from './queuedCommandOutcomes';

type Outcome = Pick<QueuedInputOutcome, 'kind' | 'terminal'>;

export interface ManagedQueuedCommand {
  readonly commandId: string;
  readonly responseId?: string;
  readonly delivered?: true;
  readonly outcome?: Outcome;
}

export function quietOutcome(outcome: Outcome | undefined) {
  return (
    outcome?.terminal &&
    (outcome.kind === 'completed' || outcome.kind === 'cancelled' || outcome.kind === 'delivered')
  );
}

function queueAttention(kind: QueuedInputOutcome['kind']) {
  return kind !== 'unknown' && queuedOutcomeText[kind] !== undefined;
}

function parseManaged(value: unknown): ManagedQueuedCommand {
  const validId = (id: unknown): id is string =>
    typeof id === 'string' && id.trim().length > 0 && id.length <= 256;
  if (validId(value)) return { commandId: value };
  if (
    typeof value === 'object' &&
    value !== null &&
    'commandId' in value &&
    validId(value.commandId)
  ) {
    const responseId = 'responseId' in value ? value.responseId : undefined;
    const delivered = 'delivered' in value ? value.delivered : undefined;
    const outcome = 'outcome' in value ? value.outcome : undefined;
    if (
      (responseId === undefined || validId(responseId)) &&
      (delivered === undefined || delivered === true) &&
      (outcome === undefined || (responseId !== undefined && isOutcome(outcome)))
    )
      return {
        commandId: value.commandId,
        responseId,
        delivered,
        outcome:
          outcome &&
          outcome.kind !== 'unknown' &&
          (delivered ||
            outcome.terminal ||
            outcome.kind === 'waiting' ||
            outcome.kind === 'starting' ||
            queueAttention(outcome.kind))
            ? { kind: outcome.kind, terminal: outcome.terminal }
            : undefined,
      };
  }
  throw new Error('Your queued message status could not be recovered.');
}

function isOutcome(value: unknown): value is Outcome {
  return (
    typeof value === 'object' &&
    value !== null &&
    'kind' in value &&
    typeof value.kind === 'string' &&
    Object.hasOwn(queuedOutcomeText, value.kind) &&
    'terminal' in value &&
    typeof value.terminal === 'boolean'
  );
}

export interface QueuedInputIntent {
  readonly key: string;
  readonly responseId: string;
  readonly commandId: string;
  readonly revision: number;
  readonly original: string;
  readonly action: 'edit' | 'remove';
  readonly text?: string;
}

export interface ConfirmedQueuedEdit {
  readonly commandId: string;
  readonly responseId: string;
  readonly revision: number;
  readonly text: string;
}

function id(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    !!value.trim() &&
    new TextEncoder().encode(value).length <= 256 &&
    [...value].every((char) => {
      const code = char.charCodeAt(0);
      return code > 32 && (code < 127 || code > 159);
    })
  );
}

function text(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    !!value.trim() &&
    new TextEncoder().encode(value).length <= 256 * 1024
  );
}

function revision(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 1;
}

function parseConfirmed(value: unknown): ConfirmedQueuedEdit {
  if (
    typeof value === 'object' &&
    value !== null &&
    'commandId' in value &&
    id(value.commandId) &&
    'responseId' in value &&
    id(value.responseId) &&
    'revision' in value &&
    revision(value.revision) &&
    'text' in value &&
    text(value.text)
  ) {
    return {
      commandId: value.commandId,
      responseId: value.responseId,
      revision: value.revision,
      text: value.text,
    };
  }
  throw new Error('Your saved queued edit could not be recovered.');
}

function parse(value: unknown): QueuedInputIntent {
  if (value === null || typeof value !== 'object') throw new Error('Invalid queued request.');
  const row = value as Record<string, unknown>;
  if (
    !id(row.key) ||
    !id(row.responseId) ||
    !id(row.commandId) ||
    !revision(row.revision) ||
    !text(row.original) ||
    !['edit', 'remove'].includes(String(row.action)) ||
    (row.action === 'edit' ? !text(row.text) : row.text !== undefined) ||
    Object.keys(row).some(
      (key) =>
        !['key', 'responseId', 'commandId', 'revision', 'original', 'action', 'text'].includes(key),
    )
  )
    throw new Error('Your queued request could not be recovered.');
  return row as unknown as QueuedInputIntent;
}

/** What a version before `savedMessages` left about the messages that waited. */
export class QueuedInputRecords {
  constructor(
    private readonly storage: Pick<Storage, 'getItem'>,
    private readonly key: string,
  ) {}

  /** What it knew about each message, by command. */
  observations(): ReadonlyMap<string, ManagedQueuedCommand> {
    const ids = this.list('managed');
    if (!ids.every((id): id is string => typeof id === 'string' && !!id && id.length <= 256))
      throw new Error('Your queued message status could not be recovered.');
    const records = new Map<string, ManagedQueuedCommand>(
      ids.map((commandId) => [commandId, { commandId }]),
    );
    const seen = new Set<string>();
    for (const item of this.list('evidence:v1')) {
      const record = parseManaged(item);
      if (seen.has(record.commandId))
        throw new Error('Your queued message status contains duplicate commands.');
      seen.add(record.commandId);
      if (records.has(record.commandId)) records.set(record.commandId, record);
    }
    return records;
  }

  confirmedEdits(): ReadonlyMap<string, ConfirmedQueuedEdit> {
    const edits = this.list('confirmed').map(parseConfirmed);
    const confirmed = new Map(edits.map((edit) => [edit.commandId, edit]));
    if (confirmed.size !== edits.length)
      throw new Error('Your saved queued edits contain duplicate commands.');
    return confirmed;
  }

  /** The edits and removals without an answer. */
  read(): readonly QueuedInputIntent[] {
    return this.entries();
  }

  unappliedEdits(): readonly QueuedInputIntent[] {
    return this.entries('unapplied');
  }

  dismissedExpiries(): ReadonlySet<string> {
    const keys = this.list('dismissed-expiries');
    return new Set(keys.filter((key): key is string => typeof key === 'string'));
  }

  private entries(name?: string): readonly QueuedInputIntent[] {
    const entries = this.list(name).map(parse);
    if (new Set(entries.map((entry) => entry.responseId)).size !== entries.length)
      throw new Error('Your queued requests contain duplicate targets.');
    return entries;
  }

  private list(name?: string): readonly unknown[] {
    const source = this.storage.getItem(name ? `${this.key}:${name}` : this.key);
    const value: unknown = source === null ? [] : JSON.parse(source);
    if (!Array.isArray(value)) throw new Error('Your queued messages could not be recovered.');
    return value;
  }
}
