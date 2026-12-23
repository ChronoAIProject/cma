import { queuedOutcomeText, type QueuedInputOutcome } from './queuedCommandOutcomes';

type Outcome = Pick<QueuedInputOutcome, 'kind' | 'terminal'>;

export interface ManagedQueuedCommand {
  readonly commandId: string;
  readonly responseId?: string;
  readonly delivered?: true;
  readonly outcome?: Outcome;
}

export function queueObservation({
  commandId,
  responseId,
  delivered,
  outcome,
}: ManagedQueuedCommand): ManagedQueuedCommand {
  return {
    commandId,
    responseId,
    delivered,
    outcome: outcome?.kind === 'unknown' ? undefined : outcome,
  };
}

export function quietOutcome(outcome: Outcome | undefined) {
  return (
    outcome?.terminal &&
    (outcome.kind === 'completed' || outcome.kind === 'cancelled' || outcome.kind === 'delivered')
  );
}

export function queueAttention(kind: QueuedInputOutcome['kind']) {
  return kind !== 'unknown' && queuedOutcomeText[kind] !== undefined;
}

export function mergeQueueOutcome(previous: Outcome, next: Outcome, delivered?: true): Outcome {
  if (previous.terminal && (!next.terminal || (quietOutcome(next) && !quietOutcome(previous))))
    return previous;
  if (next.kind === 'unknown' && previous.kind !== 'unknown') return previous;
  if (
    (next.kind === 'waiting' || next.kind === 'starting') &&
    (delivered || queueAttention(previous.kind))
  )
    return previous;
  return next;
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

function keepLatestConfirmedEdit(
  edits: Map<string, ConfirmedQueuedEdit>,
  edit: ConfirmedQueuedEdit,
) {
  const saved = edits.get(edit.commandId);
  if (saved && saved.responseId !== edit.responseId)
    throw new Error('The saved edit belongs to a different response.');
  if (!saved || edit.revision > saved.revision) edits.set(edit.commandId, edit);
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

/** Independent durable intents: uncertainty for one queue entry never replaces another. */
export class QueuedInputJournal {
  constructor(
    private readonly storage: Pick<Storage, 'getItem' | 'setItem'>,
    private readonly key: string,
    private readonly current: () => void,
  ) {}

  managedCommands(): ReadonlySet<string> {
    return new Set(this.observations().keys());
  }

  observations(): ReadonlyMap<string, ManagedQueuedCommand> {
    return this.readManaged().records;
  }

  private readManaged() {
    this.current();
    const managed = this.storage.getItem(`${this.key}:managed`);
    const evidence = this.storage.getItem(`${this.key}:evidence:v1`);
    const ids: unknown = managed === null ? [] : JSON.parse(managed);
    const storedEvidence: unknown = evidence === null ? [] : JSON.parse(evidence);
    if (
      !Array.isArray(ids) ||
      !ids.every((id): id is string => typeof id === 'string' && !!id && id.length <= 256) ||
      !Array.isArray(storedEvidence)
    )
      throw new Error('Your queued message status could not be recovered.');
    const records = new Map<string, ManagedQueuedCommand>(
      ids.map((commandId) => [commandId, { commandId }]),
    );
    const seen = new Set<string>();
    for (const item of storedEvidence) {
      const record = parseManaged(item);
      if (seen.has(record.commandId))
        throw new Error('Your queued message status contains duplicate commands.');
      seen.add(record.commandId);
      if (records.has(record.commandId)) records.set(record.commandId, record);
    }
    return { managed, evidence, records };
  }

  remember(
    observations: readonly (string | ManagedQueuedCommand)[],
    retirements: readonly ManagedQueuedCommand[] = [],
    edits?: ReadonlyMap<string, ConfirmedQueuedEdit>,
  ): ReadonlySet<string> {
    const { managed, evidence, records } = this.readManaged();
    for (const value of observations) {
      const next = parseManaged(value);
      const current = records.get(next.commandId);
      if (current?.responseId && next.responseId && current.responseId !== next.responseId)
        throw new Error('Command response changed.');
      const delivered = current?.delivered ?? next.delivered;
      records.set(next.commandId, {
        commandId: next.commandId,
        responseId: current?.responseId ?? next.responseId,
        delivered,
        outcome:
          current?.outcome && next.outcome
            ? mergeQueueOutcome(current.outcome, next.outcome, delivered)
            : (current?.outcome ?? next.outcome),
      });
    }
    const retired = new Map<string, string | undefined>();
    for (const expected of retirements) {
      const current = records.get(expected.commandId);
      if (
        current &&
        quietOutcome(current.outcome) &&
        current.responseId === expected.responseId &&
        current.delivered === expected.delivered &&
        current.outcome?.kind === expected.outcome?.kind
      ) {
        records.delete(expected.commandId);
        retired.set(current.commandId, current.responseId);
      }
    }
    if (retired.size || edits?.size) {
      const confirmed = this.confirmedEdits();
      for (const [commandId, responseId] of retired)
        if (confirmed.get(commandId)?.responseId === responseId) confirmed.delete(commandId);
      for (const [commandId, edit] of edits ?? [])
        if (!retired.has(commandId)) keepLatestConfirmedEdit(confirmed, parseConfirmed(edit));
      this.saveConfirmedEdits(confirmed);
    }
    // The existing index is the source of membership for both readers, even
    // when saving or pruning evidence fails.
    const ids = JSON.stringify([...records.keys()]);
    const proof = JSON.stringify(
      [...records.values()].filter(
        ({ responseId, delivered, outcome }) =>
          responseId !== undefined || delivered || outcome !== undefined,
      ),
    );
    if (ids !== (managed ?? '[]')) this.storage.setItem(`${this.key}:managed`, ids);
    if (proof !== (evidence ?? '[]')) this.storage.setItem(`${this.key}:evidence:v1`, proof);
    return new Set(retired.keys());
  }

  confirmedEdits(): Map<string, ConfirmedQueuedEdit> {
    this.current();
    const source = this.storage.getItem(`${this.key}:confirmed`);
    const value: unknown = source === null ? [] : JSON.parse(source);
    if (!Array.isArray(value)) throw new Error('Your saved queued edits could not be recovered.');
    const edits = value.map(parseConfirmed);
    const confirmed = new Map(edits.map((edit) => [edit.commandId, edit]));
    if (confirmed.size !== edits.length)
      throw new Error('Your saved queued edits contain duplicate commands.');
    return confirmed;
  }

  private saveConfirmedEdits(edits: ReadonlyMap<string, ConfirmedQueuedEdit>): void {
    const key = `${this.key}:confirmed`;
    const serialized = JSON.stringify([...edits.values()]);
    if (serialized !== (this.storage.getItem(key) ?? '[]')) this.storage.setItem(key, serialized);
  }

  read(): readonly QueuedInputIntent[] {
    return this.readEntries(this.key);
  }

  unappliedEdits(): readonly QueuedInputIntent[] {
    return this.readEntries(`${this.key}:unapplied`);
  }

  private readEntries(key: string): readonly QueuedInputIntent[] {
    this.current();
    const source = this.storage.getItem(key);
    if (source === null) return [];
    const value: unknown = JSON.parse(source);
    if (!Array.isArray(value)) throw new Error('Your queued requests could not be recovered.');
    const entries = value.map(parse);
    if (new Set(entries.map((entry) => entry.responseId)).size !== entries.length)
      throw new Error('Your queued requests contain duplicate targets.');
    return entries;
  }

  retain(intent: QueuedInputIntent): QueuedInputIntent {
    const entries = this.read();
    const previous = entries.find((entry) => entry.responseId === intent.responseId);
    if (previous) {
      if (
        previous.action !== intent.action ||
        previous.commandId !== intent.commandId ||
        previous.revision !== intent.revision ||
        previous.text !== intent.text
      )
        throw new Error('Confirm the pending request for this message before changing it.');
      return previous;
    }
    if (
      intent.action === 'edit' &&
      this.unappliedEdits().some((entry) => entry.responseId === intent.responseId)
    )
      throw new Error('Dismiss the unapplied edit before editing this message again.');
    this.storage.setItem(this.key, JSON.stringify([...entries, parse(intent)]));
    this.remember([intent.commandId]);
    return this.read().find((entry) => entry.key === intent.key)!;
  }

  settle(intent: QueuedInputIntent, result?: true | ConfirmedQueuedEdit): void {
    const entries = this.read();
    const previous = entries.find((entry) => entry.responseId === intent.responseId);
    if (previous?.key !== intent.key || previous.commandId !== intent.commandId)
      throw new Error('The queued receipt changed request identity.');
    if (result === true) {
      const drafts = this.unappliedEdits();
      const saved = drafts.find((entry) => entry.responseId === intent.responseId);
      if (saved && saved.key !== intent.key)
        throw new Error('Dismiss the unapplied edit before keeping another edit.');
      // Preserve the text before clearing recovery so storage failure leaves the exact request.
      if (!saved)
        this.storage.setItem(`${this.key}:unapplied`, JSON.stringify([...drafts, previous]));
    } else if (result) {
      const edit = parseConfirmed(result);
      if (
        previous.action !== 'edit' ||
        edit.commandId !== previous.commandId ||
        edit.responseId !== previous.responseId ||
        edit.revision !== previous.revision + 1 ||
        edit.text !== previous.text
      )
        throw new Error('The queued edit receipt changed request identity or revision.');
      const edits = this.confirmedEdits();
      keepLatestConfirmedEdit(edits, edit);
      this.saveConfirmedEdits(edits);
    }
    this.storage.setItem(
      this.key,
      JSON.stringify(entries.filter((entry) => entry.key !== intent.key)),
    );
  }

  dismissedExpiries(): ReadonlySet<string> {
    this.current();
    const stored: unknown = JSON.parse(
      this.storage.getItem(`${this.key}:dismissed-expiries`) ?? '[]',
    );
    return new Set(
      Array.isArray(stored)
        ? stored.filter((entry): entry is string => typeof entry === 'string')
        : [],
    );
  }

  dismissExpiries(keys: readonly string[]) {
    this.storage.setItem(
      `${this.key}:dismissed-expiries`,
      JSON.stringify([...new Set([...this.dismissedExpiries(), ...keys])]),
    );
  }

  dismissUnappliedEdit(key: string): void {
    const drafts = this.unappliedEdits();
    this.storage.setItem(
      `${this.key}:unapplied`,
      JSON.stringify(drafts.filter((entry) => entry.key !== key)),
    );
  }
}
