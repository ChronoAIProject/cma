import { ApiError, type V2CommandStatus } from '@cma/client';
import type { ConversationMessage, ConversationState } from '../model';
import { recordedQueueInputs } from '../queuePresentation';
import type { AgentV2Session } from './client';
import { createIdentityHandoff } from './identityGate';
import type { QueuedInputRow } from './queuedInputsStatus';
import {
  commandOutcome,
  queuedOutcomeText,
  type QueuedInputOutcome,
} from './queuedCommandOutcomes';
import { rateLimitDelay, readRetryDelay } from './readRetry';
import { pendingRemovals, type PendingRemoval } from './queuedRemoval';
import {
  mergeQueueOutcome,
  queueAttention,
  queueObservation,
  quietOutcome,
  type ManagedQueuedCommand,
} from './queuedInputJournal';

interface KnownCommand {
  commandId: string;
  responseId?: string;
  input?: string;
  row?: QueuedInputRow;
  present: boolean;
  outcome: Pick<QueuedInputOutcome, 'kind' | 'terminal'>;
  revision: number;
  mutating: boolean;
  due: number;
  failures: number;
  delivered?: true;
  reading?: boolean;
  checkReview?: boolean;
  retryingRemoval?: boolean;
}
const queueError = 'The message queue could not be refreshed. Your messages are retained.';

export class QueuedCommandTracker {
  private readonly known = new Map<string, KnownCommand>();
  private generation = 0;
  private cursor = 0;
  private discoveryRetryAt = 0;
  private discoveryPollAt = 0;
  private refreshRevision = 0;
  private queueRevision?: string;
  private discoveryNext = Infinity;
  private discoveryFailures = 0;
  private discoveryRetry = 1000;
  private throttleUntil = 0;
  private discoveryError?: string;
  private storageError?: string;
  private transcript = recordedQueueInputs([], undefined);
  private binding?: ConversationState['responseBinding'];

  constructor(
    private readonly session: AgentV2Session,
    readonly epoch: number,
  ) {}

  private retain(commandId: string, responseId?: string, input?: string) {
    let entry = this.known.get(commandId);
    if (!entry) {
      entry = {
        commandId,
        present: false,
        outcome: { kind: 'unknown', terminal: false },
        revision: 0,
        mutating: false,
        due: 0,
        failures: 0,
      };
      this.known.set(commandId, entry);
    }
    if (responseId && entry.responseId && responseId !== entry.responseId)
      throw new Error('Command response changed.');
    entry.responseId ??= responseId;
    entry.input ??= input;
    return entry;
  }

  private validate(commandId: string, status: V2CommandStatus) {
    const responseId = this.known.get(commandId)?.responseId;
    if (
      status.receipt.command_id !== commandId ||
      status.receipt.agent_id !== this.session.journal.agentId ||
      status.receipt.response_id === null ||
      (responseId !== undefined && status.receipt.response_id !== responseId)
    )
      throw new Error('Command identity did not match.');
    return status.receipt.response_id;
  }

  private seed(source: 'observation' | 'transcript' = 'observation') {
    const transcriptOnly = source === 'transcript';
    const paired = new Set<string>();
    const retain = (commandId: string, responseId?: string, input?: string) => {
      if (transcriptOnly && responseId !== undefined) paired.add(commandId);
      if (!transcriptOnly || this.transcript(commandId, responseId))
        return this.retain(commandId, responseId, input);
    };
    let removals: PendingRemoval[] = [];
    let legacy: string[] = [];
    try {
      const observations = this.session.journal.queuedInputs.observations();
      for (const proof of observations.values()) {
        if (transcriptOnly && proof.responseId === undefined) continue;
        const entry = retain(proof.commandId, proof.responseId);
        if (!entry || transcriptOnly) continue;
        if (proof.delivered) this.markDelivered(entry);
        if (proof.outcome) {
          if (entry.outcome.kind === 'unknown' && proof.outcome.kind === 'review')
            entry.checkReview = true;
          entry.outcome = mergeQueueOutcome(entry.outcome, proof.outcome, entry.delivered);
        }
      }
      const last = this.session.journal.read();
      if (last?.state === 'accepted')
        retain(last.receipt.commandId, last.receipt.responseId, last.input);
      const interrupt = this.session.journal.interruption.read();
      if (interrupt?.receipt)
        retain(interrupt.receipt.commandId, interrupt.receipt.responseId, interrupt.body.text);
      const intents = this.session.journal.queuedInputs.read();
      for (const intent of intents) retain(intent.commandId, intent.responseId, intent.original);
      removals = pendingRemovals(this.session, intents);
      for (const intent of removals) retain(intent.commandId, intent.responseId, intent.input);
      if (transcriptOnly)
        legacy = [...observations.values()]
          .filter((proof) => proof.responseId === undefined)
          .map((proof) => proof.commandId);
      else this.storageError = undefined;
    } catch {
      this.storageError = 'Queued message recovery is unavailable. Your messages are retained.';
    }
    for (const { receipt, input } of this.session.knownInputs())
      retain(receipt.commandId, receipt.responseId, input);
    // A cancellation or other retained receipt can identify the pair even in a legacy journal.
    for (const commandId of legacy) if (!paired.has(commandId)) retain(commandId);
    return removals;
  }

  observeTranscript(
    messages: readonly ConversationMessage[] = [],
    binding?: ConversationState['responseBinding'],
  ) {
    this.binding = binding;
    const matchInput = recordedQueueInputs(messages, binding);
    this.transcript = (commandId, responseId) => {
      const match = matchInput(commandId, responseId);
      if (!match || responseId !== undefined) return match;
      const ambiguous = messages.some(
        (message) =>
          message !== match.message &&
          message.commandId === commandId &&
          message.role === 'user' &&
          message.status === 'complete' &&
          !message.liveOnly,
      );
      return ambiguous ? undefined : match;
    };
    if (messages.length) this.seed('transcript');
    const delivered = [...this.known.values()].filter((entry) => this.matchTranscript(entry));
    if (delivered.length) this.remember({ entries: delivered });
    return delivered.length > 0;
  }

  private matchTranscript(entry: KnownCommand) {
    const match = this.transcript(entry.commandId, entry.responseId);
    if (!match) return false;
    const responseId = match.kind === 'bound' ? match.responseId : match.message.responseId;
    const changed =
      !entry.delivered || (entry.responseId === undefined && responseId !== undefined);
    entry.responseId ??= responseId;
    this.markDelivered(entry);
    return changed;
  }
  private markDelivered(entry: KnownCommand) {
    entry.delivered = true;
    entry.present = false;
    entry.row = undefined;
  }
  private update(entry: KnownCommand, status: V2CommandStatus, row?: QueuedInputRow) {
    entry.responseId = this.validate(entry.commandId, status);
    if (status.delivery === 'execution_observed') this.markDelivered(entry);
    this.matchTranscript(entry);
    if (row && entry.row && entry.row.revision > row.revision) {
      entry.present = !entry.delivered && !entry.outcome.terminal;
      return;
    }
    const outcome = commandOutcome(status);
    entry.outcome = mergeQueueOutcome(entry.outcome, outcome, entry.delivered);
    entry.present =
      row !== undefined &&
      !entry.delivered &&
      !entry.outcome.terminal &&
      !queueAttention(entry.outcome.kind);
    entry.row = entry.present ? row : undefined;
    if (entry.present) entry.input = row?.input;
    return outcome;
  }

  private remember({
    entries = [...this.known.values()],
    retirements,
  }: { entries?: readonly KnownCommand[]; retirements?: readonly ManagedQueuedCommand[] } = {}) {
    try {
      const retired = this.session.journal.queuedInputs.remember(
        entries.map(queueObservation),
        retirements,
      );
      if (retired.size) this.generation += 1;
      for (const id of retired) {
        this.session.forgetAcceptedInput(id, this.known.get(id)?.responseId);
        this.known.delete(id);
      }
    } catch {
      this.storageError =
        'Queued message recovery could not be saved. Keep this page open and refresh status.';
    }
  }

  snapshot() {
    const items: QueuedInputRow[] = [];
    const outcomes: QueuedInputOutcome[] = [];
    let unresolvedIdentity = false;
    for (const entry of this.known.values()) {
      if (entry.delivered && entry.outcome.kind === 'unknown') continue;
      if (entry.present && entry.row && !entry.outcome.terminal) items.push(entry.row);
      else if (entry.responseId)
        outcomes.push({
          commandId: entry.commandId,
          responseId: entry.responseId,
          input: entry.input,
          ...entry.outcome,
        });
      else if (!entry.delivered && !quietOutcome(entry.outcome)) unresolvedIdentity = true;
    }
    return {
      items,
      outcomes,
      managedCommandIds: new Set(this.known.keys()),
      error:
        this.storageError ??
        this.discoveryError ??
        (unresolvedIdentity ? queuedOutcomeText.unknown : undefined),
    };
  }

  refresh(mode: 'background' | 'user' | 'retry' = 'background') {
    this.refreshRevision += 1;
    this.discoveryPollAt = 0;
    if (mode !== 'background' && this.discoveryFailures === 0) this.discoveryRetryAt = 0;
    if (mode === 'user') {
      for (const entry of this.known.values()) {
        if (entry.outcome.kind !== 'review' || entry.reading) continue;
        entry.checkReview = true;
        entry.due = 0;
      }
    }
  }
  get retryAt() {
    return Math.max(this.discoveryRetryAt, this.throttleUntil);
  }

  beginMutation(item: QueuedInputRow) {
    const entry = this.retain(item.commandId, item.responseId, item.input);
    entry.mutating = true;
    entry.revision += 1;
    this.generation += 1;
  }

  finishMutation(
    item: QueuedInputRow,
    result?: { response: V2CommandStatus; row?: QueuedInputRow },
    retryingRemoval = false,
  ) {
    const entry = this.retain(item.commandId, item.responseId, item.input);
    entry.mutating = false;
    entry.revision += 1;
    this.generation += 1;
    entry.due = 0;
    entry.retryingRemoval = retryingRemoval && !result;
    if (!result) return;
    this.update(entry, result.response, result.row);
    this.remember();
  }

  async observe(
    signal: AbortSignal,
    isActive: () => boolean,
    identityChanged: (error: unknown) => boolean,
    resolved?: (responseId: string) => void,
    isCurrent = () => !signal.aborted,
    discovery?: {
      readonly onAuthorize: () => void;
      readonly onDispatch: () => () => void;
      readonly onPublish: () => void;
    },
  ) {
    if (Date.now() < this.throttleUntil)
      return { next: Math.max(2000, this.throttleUntil - Date.now()), cooldown: 2000 };
    const discoveryAfter = () => Math.max(this.discoveryRetryAt, this.discoveryPollAt);
    if (Date.now() >= discoveryAfter()) discovery?.onAuthorize();
    await this.session.authorize(signal);
    if (!isCurrent()) return;
    const removals = this.seed();
    for (const entry of this.known.values()) this.matchTranscript(entry);
    for (const intent of removals) {
      const entry = this.known.get(intent.commandId);
      if (
        entry?.responseId === intent.responseId &&
        !entry.mutating &&
        this.transcript(intent.commandId, intent.responseId)?.kind === 'exact'
      )
        this.resolve(intent, resolved);
    }
    const discoveryDue = discoveryAfter();
    let discoveryProof: (() => boolean) | undefined;
    if (Date.now() >= discoveryDue) {
      const generation = this.generation;
      const refreshRevision = this.refreshRevision;
      const quiet = [...this.known.values()].filter(
        (entry) => quietOutcome(entry.outcome) && !entry.mutating && !entry.reading,
      );
      try {
        const acknowledge = discovery?.onDispatch();
        const page = await this.session.responses.listQueuedInputs(this.session.journal.agentId, {
          signal,
        });
        await this.session.authorize(signal);
        discoveryProof = createIdentityHandoff();
        signal.throwIfAborted();
        if (!isCurrent()) return;
        if (generation === this.generation && refreshRevision === this.refreshRevision) {
          for (const item of page.data)
            this.validate(item.response.receipt.command_id, item.response);
          const listed = new Set(page.data.map((item) => item.response.receipt.command_id));
          for (const entry of this.known.values()) {
            if (entry.present && !listed.has(entry.commandId)) entry.due = 0;
            entry.present = false;
          }
          for (const item of page.data) {
            const receipt = item.response.receipt;
            const responseId = receipt.response_id!;
            const entry = this.retain(receipt.command_id, responseId, item.text);
            if (entry.mutating) continue;
            this.update(entry, item.response, {
              responseId,
              commandId: receipt.command_id,
              revision: item.command_revision,
              input: item.text,
              busy: !item.editable,
            });
            if (entry.present && !removals.some((intent) => intent.commandId === entry.commandId))
              entry.due = 0;
          }
          this.retire(quiet, listed);
          this.discoveryError = undefined;
          this.discoveryFailures = 0;
          this.discoveryRetryAt = 0;
          this.discoveryRetry = 2000;
          acknowledge?.();
          discovery?.onPublish();
        }
        const revision = JSON.stringify(
          page.data.map(({ response, command_revision, editable }) => [
            response.receipt.command_id,
            command_revision,
            editable,
            response.status,
            response.delivery,
            response.failure,
          ]),
        );
        const unchanged = this.queueRevision === revision;
        this.queueRevision = revision;
        const idle = page.data.length === 0 && !isActive();
        const delay = page.data.length > 0 && !unchanged ? 2000 : 10000;
        this.discoveryNext = idle ? Infinity : Date.now() + delay;
        if (refreshRevision === this.refreshRevision)
          this.discoveryPollAt = idle ? 0 : this.discoveryNext;
      } catch (error) {
        discoveryProof = undefined;
        if (signal.aborted || identityChanged(error)) throw error;
        if (error instanceof ApiError && error.status === 404) {
          this.discoveryRetryAt = Date.now() + 2000;
          this.discoveryNext = Date.now() + 30000;
        } else {
          this.discoveryError = queueError;
          this.discoveryRetry = Math.min(this.discoveryRetry * 2, 10000);
          const delay = rateLimitDelay(error, this.discoveryRetry, ++this.discoveryFailures);
          this.discoveryNext = this.discoveryRetryAt = Date.now() + delay;
          this.throttle(error, delay);
        }
      }
    } else {
      this.discoveryNext = Math.min(this.discoveryNext, discoveryDue);
    }
    this.remember();
    await this.reconcile(signal, identityChanged, removals, resolved, isCurrent, discoveryProof);
    signal.throwIfAborted();
    return this.schedule(removals);
  }

  private retire(candidates: readonly KnownCommand[], listed: ReadonlySet<string>) {
    if (!candidates.length) return;
    try {
      const pinned = this.session.retainedQueueCommands();
      const eligible = candidates.filter(
        (entry) =>
          this.known.get(entry.commandId) === entry &&
          quietOutcome(entry.outcome) &&
          !entry.reading &&
          !entry.mutating &&
          !listed.has(entry.commandId) &&
          !pinned.has(entry.commandId) &&
          this.binding?.commandId !== entry.commandId,
      );
      this.remember({ retirements: eligible });
    } catch {
      this.storageError = 'Queued message recovery is unavailable. Your messages are retained.';
    }
  }

  private throttle(error: unknown, delay: number) {
    if (error instanceof ApiError && (error.status === 429 || error.retryAfterMs !== undefined))
      this.throttleUntil = Math.max(this.throttleUntil, Date.now() + delay);
  }

  private resolve(intent: PendingRemoval, resolved?: (responseId: string) => void) {
    try {
      if (!intent.resolve()) return false;
      resolved?.(intent.responseId);
      return true;
    } catch {
      this.storageError = 'Queued message recovery is unavailable. Your messages are retained.';
      return false;
    }
  }

  private async reconcile(
    signal: AbortSignal,
    identityChanged: (error: unknown) => boolean,
    removals: readonly PendingRemoval[],
    resolved: ((responseId: string) => void) | undefined,
    isCurrent: () => boolean,
    discoveryProof?: () => boolean,
  ) {
    const entries = [...this.known.values()];
    const batch: KnownCommand[] = [];
    for (let scanned = 0; scanned < entries.length && batch.length < 8; scanned++) {
      const entry = entries[this.cursor % entries.length]!;
      this.cursor = (this.cursor + 1) % entries.length;
      if (this.needsRead(entry, removals) && entry.due <= Date.now()) batch.push(entry);
    }
    let index = 0;
    // Both workers start synchronously as one read batch. Later reads can
    // only follow the same worker's own successful post-read identity check.
    const firstBatch = batch.length > 0 && discoveryProof?.();
    const worker = async () => {
      let admitted = firstBatch;
      while (index < batch.length && Date.now() >= this.throttleUntil) {
        const entry = batch[index++]!;
        if (!isCurrent()) return;
        if (this.known.get(entry.commandId) !== entry || !this.needsRead(entry, removals)) continue;
        const revision = entry.revision;
        entry.reading = true;
        entry.checkReview = false;
        try {
          if (!admitted) await this.session.authorize(signal);
          admitted = false;
          signal.throwIfAborted();
          this.session.journal.read();
          const status = await this.session.responses.readCommand(entry.commandId, { signal });
          await this.session.authorize(signal);
          const nextRead = createIdentityHandoff();
          if (!isCurrent()) return;
          if (entry.revision !== revision || entry.mutating) continue;
          const outcome = this.update(entry, status, entry.present ? entry.row : undefined);
          this.remember({ entries: [entry] });
          entry.retryingRemoval = false;
          if (outcome?.terminal || status.delivery === 'execution_observed') {
            for (const intent of removals)
              if (
                intent.commandId === entry.commandId &&
                intent.responseId === entry.responseId &&
                this.resolve(intent, resolved)
              ) {
                entry.present = false;
              }
          }
          entry.failures = 0;
          entry.due =
            entry.outcome.terminal &&
            !removals.some((intent) => intent.commandId === entry.commandId)
              ? Infinity
              : Date.now() + 10000;
          admitted = index < batch.length && removals.length === 0 && nextRead();
        } catch (error) {
          if (signal.aborted || identityChanged(error)) throw error;
          if (!isCurrent()) return;
          if (entry.revision !== revision || entry.mutating) continue;
          if (!entry.delivered && !entry.outcome.terminal && !queueAttention(entry.outcome.kind))
            entry.outcome = { kind: 'unknown', terminal: false };
          const delay = readRetryDelay(error, ++entry.failures, 2000);
          entry.due = Date.now() + delay;
          this.throttle(error, delay);
        } finally {
          entry.reading = false;
        }
      }
    };
    await Promise.all([worker(), worker()]);
  }

  private schedule(removals: readonly PendingRemoval[] = []) {
    let nextAt = this.discoveryNext;
    for (const entry of this.known.values())
      if (this.needsRead(entry, removals)) nextAt = Math.min(nextAt, entry.due);
    nextAt = Math.max(nextAt, this.throttleUntil);
    const next = Number.isFinite(nextAt) ? Math.max(2000, nextAt - Date.now()) : undefined;
    return { next, cooldown: Math.max(2000, this.discoveryPollAt - Date.now()) };
  }

  private needsRead(entry: KnownCommand, removals: readonly PendingRemoval[]) {
    if (entry.mutating || entry.reading) return false;
    if (entry.outcome.kind === 'review' && !entry.retryingRemoval)
      return entry.checkReview === true && !entry.outcome.terminal;
    return (
      (!entry.present && !entry.outcome.terminal) ||
      removals.some((intent) => intent.commandId === entry.commandId)
    );
  }
}
