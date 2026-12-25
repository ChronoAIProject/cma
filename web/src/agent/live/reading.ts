import { serverDelay } from '@cma/client';
import { WorkspaceReadUnavailable } from '../../api/rest/workspaceRead';
import { agentReadFailure, agentReadRetryAt, retainHistoryOnFailure } from '../controllerError';
import type { AgentResourceState } from '../controllerTypes';
import { conversationFromTranscript } from '../conversation';
import { transientReadFailure } from '../loadAgent';
import { ApprovalBaselineRequired } from '../transport/approvalBaseline';
import { noReviews, withApprovalProjection } from '../transport/externalApprovalProjection';
import { isIdentityChanged } from '../transport/identity';
import { rateLimitDelay, retrySchedule } from '../transport/readRetry';
import type {
  Answer,
  Connected,
  Connection,
  Details,
  LoadedPart,
  LoadRequest,
  Place,
  StreamFact,
} from './connection';
import { DueRead } from './dueRead';
import { Following, type StreamState } from './following';
import { Preparation, type PreparationView, type ReadSandboxEvents } from './preparation';
import { historyOf, isReady, placeOf, unopened, type Ready } from './readyState';

/** An incomplete history is read again after this time, and later after a longer one. */
const REPAIR_MS = 5000;
const LONGEST_REPAIR_MS = 30_000;

/** The page has confirmed the account and its access to the Agent. */
export interface Access {
  /** The page's own number for the account and its rights. It is not a sign-in at the server. */
  readonly epoch: number;
  /** Where the Agent lives, if the check has named it. */
  readonly place?: Place;
  /** The page asks for the account again. Reads wait for that, but an open stream goes on. */
  readonly checking?: boolean;
  /** Nobody looks at the page, so nothing is read. */
  readonly hidden?: boolean;
}

export type Connect = (signal: AbortSignal, place?: Place) => Promise<Connected>;

export interface ReadingOwner {
  readonly state: () => AgentResourceState;
  /** `renewed`: the conversation was read from nothing, because somebody has asked for that. */
  readonly update: (
    change: (current: AgentResourceState) => AgentResourceState,
    renewed?: boolean,
  ) => void;
  /** `refusal` is why the stream has ended. */
  readonly stream: (state: StreamState, refusal?: unknown) => void;
  /** Events may have been missed, and the conversation is up to date again. */
  readonly reconnected: () => void;
  /** The paused Sandbox runs again, and the details do not know it yet. */
  readonly resumed: (at: string) => void;
  readonly preparation: (view: PreparationView) => void;
  /** Absent once another account has answered. */
  readonly connected: (connected: Connected | undefined) => void;
}

/**
 * Decides when the conversation, its details and its stream are read. Everything it learns goes
 * to the owner at once, so it keeps nothing that a person sees.
 */
export class Reading {
  private access?: Access;
  private visit?: Access;
  /** Nothing has been read in this visit yet. A read that was cut off does not count. */
  private arriving = false;
  private connected?: Connected;
  private following?: Following;
  private stream?: AbortController;
  /** The server refused the stream for good, as far as it is known. */
  private refused = false;
  /** Answers that carry their own events and are still being read. */
  private readonly answers = new Set<AbortController>();
  private failures = 0;
  /** A load from nothing goes on and has brought no text yet. What is on the screen is older. */
  private awaitingText = false;
  /** Someone asked for a new conversation and waits for it, also while attempts fail. */
  private requested = false;
  /** That conversation is not complete yet. Its first text may be there already. */
  private unfinished = false;
  /** Reads of the details in the order of their begin. An older one does not replace a newer one. */
  private reads = 0;
  private shownRead = 0;
  private detailsFailed = false;
  /** The server named this time for the details. A failed refresh changes nothing that is shown. */
  private detailsRetryAt = 0;

  private readonly opening = new DueRead((signal) => this.open(signal));
  private readonly details = new DueRead((signal) => this.readDetails(signal));
  private readonly preparation: Preparation;

  constructor(
    private readonly id: string,
    private readonly connect: Connect,
    readSandboxEvents: ReadSandboxEvents,
    private readonly owner: ReadingOwner,
  ) {
    this.preparation = new Preparation(
      {
        state: owner.state,
        update: owner.update,
        show: owner.preparation,
        connection: () => this.connected?.connection,
        epoch: () => this.visit!.epoch,
        complete: (signal, onChecked) => this.complete(signal, onChecked),
        identityChanged: (error) => this.identityChanged(error),
        failed: (error) => {
          if (error instanceof ApprovalBaselineRequired) this.withdrawReviews();
        },
      },
      readSandboxEvents,
    );
  }

  /** Without access everything stops and nothing is lost. It goes on once there is access again. */
  permit(access: Access | undefined) {
    const state = this.owner.state();
    if (access && !sameVisit(access, this.visit)) {
      // What was started with other rights, or for another place, ends first.
      this.allow(undefined);
      this.visit = access;
      this.arriving = true;
      // An incomplete history already has its own waiting time.
      if (!(isReady(state) && state.historyUnavailable && this.opening.owed))
        this.opening.request(this.retryAt);
    } else if (access && !this.access && state.status === 'error' && !this.opening.owed) {
      // The reason may be gone when a person comes back, and nothing else would try again.
      this.opening.request();
    }
    this.allow(access);
  }

  /** The server wants to be left alone until then, whichever read it has said that to. */
  private get retryAt() {
    return Math.max(agentReadRetryAt(this.owner.state()), this.detailsRetryAt);
  }

  private allow(access: Access | undefined) {
    this.access = access;
    if (!access) {
      for (const answer of this.answers) answer.abort();
      this.answers.clear();
    }
    for (const read of [this.opening, this.details, this.preparation])
      read.permit(access !== undefined && !access.checking);
    this.changed();
  }

  /** Another Agent is open now. The next visit begins with a look at the details. */
  close() {
    this.permit(undefined);
    this.details.clear();
    this.preparation.leave();
    this.visit = undefined;
  }

  /**
   * Looks at the state again. The owner calls it after every change. What may start begins at once.
   * Everything that begins in one call shares one check of the account, which follows a check that
   * is going on.
   */
  changed() {
    const state = this.owner.state();
    const ready = isReady(state) ? state : undefined;
    const streaming =
      ready !== undefined &&
      this.access !== undefined &&
      !this.awaitingText &&
      this.answers.size === 0 &&
      this.canFollow(ready);
    if (streaming && !this.stream) this.startStream();
    else if (!streaming && this.stream) this.endStream();
    this.preparation.changed();
  }

  /** Whether a conversation that somebody asked for again is still being read. */
  get rereading() {
    return this.unfinished;
  }

  /** Absent before the first load, and in the older protocol. */
  get commands() {
    return this.connected?.connection.commands;
  }

  private canFollow(state: Ready) {
    const { connection } = this.connected ?? {};
    return connection?.canFollow(state.conversation, historyOf(state)) ?? false;
  }

  /**
   * Reads the conversation again as if nothing were known of it. What is on the screen stays there
   * until something new can take its place. While the server wants to be left alone it does nothing
   * and answers `false`.
   */
  reload(): boolean {
    const state = this.owner.state();
    if (this.retryAt > Date.now()) return false;
    this.beginAnew(
      isReady(state)
        ? { ...state, historyLoading: true, historyUnavailable: false }
        : { status: 'loading' },
    );
    return true;
  }

  private beginAnew(state: AgentResourceState) {
    this.startOver(state, true);
    this.opening.request(agentReadRetryAt(state));
  }

  /** The Agent was restarted. What is known of its details is out of date until they are read. */
  restarted() {
    this.owner.update((current) => (isReady(current) ? { ...current, restarting: true } : current));
    if (this.reload()) return;
    // The history has to wait, the details perhaps not. An answer that began before is too old.
    this.details.clear();
    this.details.request();
  }

  private get restarting() {
    const state = this.owner.state();
    return isReady(state) && state.restarting === true;
  }

  /** A hint is dropped while the server wants to be left alone. The next one asks again. */
  refreshDetails() {
    if (isReady(this.owner.state()) && !this.details.held) this.details.request();
  }

  /**
   * Reads what was recorded up to now, beside an open stream. The read begins after this call.
   * It fails if it does not reach the present end or if the history is not complete.
   */
  async catchUp(signal: AbortSignal) {
    const state = this.owner.state();
    if (!isReady(state) || historyOf(state) !== 'complete')
      throw new Error('The conversation is not complete.');
    if (!this.access || this.access.checking || !this.connected)
      throw new Error('The conversation cannot be read now.');
    const { connection } = this.connected;
    await connection.follow({ signal, from: state.conversation, once: true }, this.report);
  }

  /** The stream has news, so a lost one should not wait. `ended`: the running reply has ended. */
  hurryStream(ended?: boolean) {
    this.following?.hurry(ended);
  }

  /**
   * In the older protocol the answer to a message carries its events, and the stream pauses. An
   * answer ends with the access at the latest. What it still brings then comes with the stream, once
   * there is access again. Absent in the other protocol.
   */
  answer(): Answer | undefined {
    const state = this.owner.state();
    const answer = this.connected?.connection.answer;
    if (!answer || !this.access || !isReady(state)) return;
    const read = answer(state.conversation, this.report);
    const over = new AbortController();
    const { signal } = over;
    this.answers.add(over);
    this.changed();
    return {
      read: (event) => {
        if (!signal.aborted) read(event);
      },
      signal,
      end: () => {
        over.abort();
        if (this.answers.delete(over)) this.changed();
      },
    };
  }

  /** Ends everything if another account has answered. */
  identityChanged(error: unknown) {
    if (!isIdentityChanged(error)) return false;
    this.disconnect();
    this.startOver(agentReadFailure(error));
    return true;
  }

  private startOver(state: AgentResourceState, requested = false) {
    this.opening.clear();
    this.details.clear();
    this.failures = 0;
    this.detailsFailed = false;
    this.detailsRetryAt = 0;
    this.awaitingText = false;
    this.requested = this.unfinished = requested;
    this.arriving = false;
    this.owner.update(() => state);
  }

  private async join(signal: AbortSignal) {
    if (!this.connected) {
      const connected = await this.connect(signal, this.access?.place);
      signal.throwIfAborted();
      this.connected = connected;
      this.following = new Following(connected.connection, {
        conversation: () => (this.owner.state() as Ready).conversation,
        report: this.report,
        changed: this.owner.stream,
        reconnected: this.owner.reconnected,
      });
      this.owner.connected(connected);
    }
    return this.connected.connection;
  }

  private disconnect() {
    this.endStream();
    this.connected = undefined;
    this.following = undefined;
    this.owner.connected(undefined);
  }

  private async open(signal: AbortSignal): Promise<number | undefined> {
    const read = ++this.reads;
    const state = this.owner.state();
    const held = isReady(state) ? state : undefined;
    const complete = held !== undefined && historyOf(held) === 'complete';
    const repairing = held?.historyUnavailable === true;
    let gap: LoadedPart | undefined;
    let over = false;
    this.awaitingText = !complete && !repairing;
    // The stream of the older conversation ends.
    if (this.awaitingText) this.changed();
    try {
      const connection = await this.join(signal);
      const place = this.access?.place ?? (held && placeOf(held));
      if (place && complete) {
        // The stream brings everything else.
        const details = await connection.readDetails(place, signal);
        signal.throwIfAborted();
        this.showDetails(details, read);
      } else {
        const { arriving } = this;
        await load(connection, { signal, place, anew: !repairing, arriving }, (part) => {
          signal.throwIfAborted();
          // Another part can still arrive after the load has failed. It must not hide the failure.
          if (over) return;
          gap = part.history === 'unavailable' ? part : undefined;
          this.show(part, read);
        });
      }
      this.failures = 0;
      return gap && this.repairLater(gap.failure);
    } catch (error) {
      over = true;
      if (!signal.aborted) return this.openingFailed(error, repairing);
    } finally {
      if (!signal.aborted) this.arriving = false;
    }
  }

  private repairLater(failure: unknown) {
    const named = serverDelay(failure);
    // Only a time that the server named also counts for a person who asks.
    if (named !== undefined)
      this.owner.update((current) =>
        isReady(current) ? { ...current, historyRetryAt: Date.now() + named } : current,
      );
    return rateLimitDelay(failure, REPAIR_MS);
  }

  private openingFailed(error: unknown, repairing: boolean) {
    this.failures += 1;
    const state = this.owner.state();
    const retained = retainHistoryOnFailure(error, state, this.id);
    let wait: number | undefined;
    if (transientReadFailure(error))
      wait = repairing
        ? rateLimitDelay(
            error,
            Math.min(REPAIR_MS * 2 ** Math.min(this.failures, 3), LONGEST_REPAIR_MS),
            this.failures,
          )
        : retrySchedule(error, this.failures).next;
    const retryAt = wait === undefined ? undefined : Date.now() + wait;
    if (wait === undefined) this.unfinished = false;
    // What was on the screen before a new load stays, and its stream goes on.
    this.awaitingText = false;
    if (isIdentityChanged(error)) this.disconnect();
    this.owner.update(() =>
      retained && isReady(retained)
        ? { ...retained, historyRetryAt: retryAt }
        : agentReadFailure(error, retryAt),
    );
    // A repair shows nothing before its end, and it may fail again.
    if (this.restarting) this.details.request(retryAt);
    return wait;
  }

  private show(part: LoadedPart, read: number) {
    const before = this.owner.state();
    const kept = isReady(before) ? before.conversation : undefined;
    const old = kept ?? conversationFromTranscript({ agentId: this.id, turns: [], throughSeq: 0 });
    const text = part.change?.(old, isReady(before) ? historyOf(before) : 'loading');
    // An empty part replaces nothing, unless it says that the whole history is empty.
    const next =
      part.history === 'complete' || text?.messages.length || !old.messages.length
        ? text
        : undefined;
    if (next || part.history === 'unavailable') {
      this.awaitingText = false;
      // What was refused may be allowed for the conversation as it is now.
      if (this.refused) this.endStream();
    }
    const newer = this.shownRead > read;
    this.shownRead = Math.max(this.shownRead, read);
    // Whoever asked still has the old conversation until the text of the new one is there.
    const renewed = this.requested && (!kept || next !== undefined);
    if (renewed) this.requested = false;
    if (part.history !== 'loading') this.unfinished = false;
    this.owner.update((current) => {
      const held = isReady(current) ? current : undefined;
      const { detail, workspace } = held && newer ? held : part.details;
      return {
        status: 'ready',
        detail,
        workspace,
        workspaceUnavailable: newer && held?.workspaceUnavailable,
        sandboxEvents: held?.sandboxEvents,
        conversation: next ?? old,
        v2: this.connected?.connection.session,
        v2Items: next ? part.items : held?.v2Items,
        historyLoading: part.history === 'loading',
        historyUnavailable: part.history === 'unavailable',
      };
    }, renewed);
    if (renewed && kept) this.owner.reconnected();
  }

  private async readDetails(signal: AbortSignal): Promise<number | undefined> {
    const read = ++this.reads;
    const state = this.owner.state();
    if (!isReady(state)) return;
    try {
      const connection = await this.join(signal);
      const details = await connection.readDetails(placeOf(state), signal);
      signal.throwIfAborted();
      this.detailsFailed = false;
      this.showDetails(details, read);
    } catch (error) {
      if (signal.aborted || this.identityChanged(error)) return;
      if (!transientReadFailure(error)) {
        console.warn('[agent.detail] Metadata access changed; revalidating the Agent view.');
        // Nothing of what was allowed before may stay on the screen.
        this.beginAnew(unopened(this.retryAt));
        return;
      }
      if (error instanceof WorkspaceReadUnavailable)
        this.owner.update((current) =>
          isReady(current) ? { ...current, workspaceUnavailable: true } : current,
        );
      const wait = rateLimitDelay(error, REPAIR_MS);
      this.details.holdUntil(Date.now() + wait);
      const named = serverDelay(error);
      if (named !== undefined) this.detailsRetryAt = Date.now() + named;
      // Without a hint once more is enough, but an accepted restart waits for its result.
      this.detailsFailed = !this.detailsFailed || this.restarting;
      console.warn('[agent.detail] Metadata refresh unavailable.', {
        retryScheduled: this.detailsFailed,
        cooldownMs: wait,
      });
      return this.detailsFailed ? wait : undefined;
    }
  }

  private showDetails({ detail, workspace }: Details, read: number) {
    if (read < this.shownRead) return;
    this.shownRead = read;
    this.owner.update((current) =>
      isReady(current)
        ? { ...current, detail, workspace, workspaceUnavailable: false, restarting: false }
        : current,
    );
  }

  /** Completes what is held, beside its stream. */
  private async complete(signal: AbortSignal, onChecked: () => void) {
    const read = ++this.reads;
    const place = placeOf(this.owner.state() as Ready);
    const { connection } = this.connected!;
    await load(connection, { signal, place, anew: false, onChecked }, (part) => {
      signal.throwIfAborted();
      this.show(part, read);
    });
  }

  /** The rules for approvals changed while they were read, so nothing may be reviewed for now. */
  private withdrawReviews() {
    this.owner.update((current) =>
      isReady(current)
        ? { ...current, conversation: withApprovalProjection(current.conversation, noReviews) }
        : current,
    );
  }

  private startStream() {
    const stream = new AbortController();
    this.stream = stream;
    this.following!.run(stream.signal).catch((error: unknown) => {
      if (stream.signal.aborted || this.identityChanged(error)) return;
      this.refused = true;
      this.owner.stream('ended', error);
    });
  }

  private endStream() {
    if (!this.stream) return;
    this.stream.abort();
    this.stream = undefined;
    this.refused = false;
    this.owner.stream('off');
  }

  private readonly report = (fact: StreamFact) => {
    const before = this.owner.state();
    const { change } = fact;
    if (!change || !isReady(before)) return;
    this.owner.update((current) => {
      if (!isReady(current)) return current;
      const conversation = change(current.conversation, historyOf(current));
      return conversation === current.conversation ? current : { ...current, conversation };
    });
    const about = fact.type === 'event' ? fact.about : undefined;
    if (about?.news === 'prepared') this.preparation.hint();
    if (about?.news !== 'resumed') return;
    const { conversation } = this.owner.state() as Ready;
    if (conversation.cursor > before.conversation.cursor) this.owner.resumed(about.at);
  };
}

function sameVisit(left: Access, right: Access | undefined) {
  return (
    left.epoch === right?.epoch &&
    left.place?.workspaceId === right.place?.workspaceId &&
    left.place?.sandboxId === right.place?.sandboxId
  );
}

/** A load that fails can leave requests behind that nobody waits for any more. They end with it. */
async function load(
  connection: Connection,
  request: LoadRequest,
  show: (part: LoadedPart) => void,
) {
  const attempt = new AbortController();
  const signal = AbortSignal.any([request.signal, attempt.signal]);
  try {
    await connection.load({ ...request, signal }, show);
  } catch (error) {
    attempt.abort();
    throw error;
  }
}
