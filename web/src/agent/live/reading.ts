import { serverDelay } from '@cma/client';
import { WorkspaceReadUnavailable } from '../../api/rest/workspaceRead';
import type { AgentDetail } from '../../api/types';
import { agentReadFailure, agentReadRetryAt, retainHistoryOnFailure } from '../controllerError';
import type { AgentResourceState } from '../controllerTypes';
import { conversationFromTranscript } from '../conversation';
import { transientReadFailure } from '../loadAgent';
import { ApprovalBaselineRequired } from '../transport/approvalBaseline';
import { noReviews, withApprovalProjection } from '../transport/externalApprovalProjection';
import { isIdentityChanged } from '../transport/identity';
import { rateLimitDelay, retrySchedule } from '../transport/readRetry';
import type { Connected, Details, History, LoadedPart, Place, StreamFact } from './connection';
import { DueRead } from './dueRead';
import { Following, type StreamState } from './following';
import {
  awaitsFirstMessage,
  isPreparing,
  preparationBackoff,
  sameLocation,
  samePreparation,
} from './preparation';

/** An incomplete history is read again after this time, and later after a longer one. */
const REPAIR_MS = 5000;
const LONGEST_REPAIR_MS = 30_000;
/** Hints do not ask about an Agent that is being prepared more often than this. */
const PREPARATION_PAUSE_MS = 1000;
const PREPARATION_STEP_MS = 1500;

/** The page has confirmed the account and its access to the Agent, and a person looks at it. */
export interface Access {
  /** The page's own number for the account and its rights. It is not a sign-in at the server. */
  readonly epoch: number;
  /** Where the Agent lives, if the check has named it. */
  readonly place?: Place;
  /** The page asks for the account again. Reads wait for that, but an open stream goes on. */
  readonly checking?: boolean;
}

export type Connect = (signal: AbortSignal, place?: Place) => Promise<Connected>;

type Ready = Extract<AgentResourceState, { status: 'ready' }>;

export interface ReadingOwner {
  readonly state: () => AgentResourceState;
  readonly update: (change: (current: AgentResourceState) => AgentResourceState) => void;
  /** `refusal` is why the stream has ended. */
  readonly stream: (state: StreamState, refusal?: unknown) => void;
  /** Events may have been missed, and the conversation is up to date again. */
  readonly reconnected: () => void;
  /** The conversation was read from nothing, because a person or the older Stop asked for it. */
  readonly renewed: () => void;
  /** The paused Sandbox runs again, and the details do not know it yet. */
  readonly resumed: (at: string) => void;
  /** The Agent is being prepared, perhaps not for the first time. */
  readonly preparationBegan: () => void;
  /** The server answered at this time how the preparation goes, and whether that is new. */
  readonly preparationRead: (startedAt: number, epoch: number, news: boolean) => void;
  /** One step of the preparation was read completely, and this is what the Agent does now. */
  readonly preparationStep: (status: AgentDetail['status']) => void;
  readonly preparationFailed: (failure: unknown) => void;
}

/**
 * Decides when the conversation, its details and its stream are read. Everything it learns goes
 * to the owner at once, so it keeps nothing that a person sees.
 */
export class Reading {
  private access?: Access;
  private visit?: Access;
  private connected?: Connected;
  private following?: Following;
  private stream?: AbortController;
  /** The server refused the stream for good, as far as it is known. */
  private refused = false;
  /** Answers that carry their own events and are still being read. */
  private answers = 0;
  private failures = 0;
  /** A load from nothing goes on and has brought no text yet. What is on the screen is older. */
  private awaitingText = false;
  /** Someone asked for a new conversation and waits for it, also while attempts fail. */
  private requested = false;
  /** Reads of the details in the order of their begin. An older one does not replace a newer one. */
  private reads = 0;
  private shownRead = 0;
  private detailsFailed = false;
  private preparing = false;
  private unchanged = 0;
  private preparationFailures = 0;
  private starts: (() => void)[] = [];

  private readonly opening = new DueRead((signal) => this.open(signal));
  private readonly details = new DueRead((signal) => this.readDetails(signal));
  private readonly preparation = new DueRead((signal) => this.prepare(signal));

  constructor(
    private readonly id: string,
    private readonly connect: Connect,
    private readonly owner: ReadingOwner,
  ) {}

  /** Without access everything stops and nothing is lost. It goes on once there is access again. */
  permit(access: Access | undefined) {
    const state = this.owner.state();
    if (access && !sameVisit(access, this.visit)) {
      // What was started with other rights, or for another place, ends first.
      this.allow(undefined);
      this.visit = access;
      // An incomplete history already has its own waiting time.
      if (!(isReady(state) && state.historyUnavailable && this.opening.owed))
        this.opening.request(agentReadRetryAt(state));
    } else if (access && !this.access && state.status === 'error' && !this.opening.owed) {
      // The reason may be gone when a person comes back, and nothing else would try again.
      this.opening.request();
    }
    this.allow(access);
  }

  private allow(access: Access | undefined) {
    this.access = access;
    for (const read of [this.opening, this.details, this.preparation])
      read.permit(access !== undefined && !access.checking);
    this.changed();
    // Nothing has asked for the account yet, so everything that starts now shares one check.
    this.startAll();
  }

  /** Another Agent is open now. The next visit begins with a look at the details. */
  close() {
    this.permit(undefined);
    this.details.clear();
    this.visit = undefined;
  }

  /** Looks at the state again. The owner calls it after every change. */
  changed() {
    const state = this.owner.state();
    const ready = isReady(state) ? state : undefined;
    const streaming =
      ready !== undefined &&
      this.access !== undefined &&
      !this.awaitingText &&
      this.answers === 0 &&
      this.canFollow(ready);
    if (streaming && !this.stream) this.startStream();
    else if (!streaming && this.stream) this.endStream();
    const preparing =
      ready !== undefined && historyOf(ready) === 'complete' && isPreparing(ready.detail);
    if (preparing === this.preparing) return;
    this.preparing = preparing;
    this.unchanged = 0;
    this.preparationFailures = 0;
    if (!preparing) return this.preparation.clear();
    this.owner.preparationBegan();
    this.soon(() => this.preparing && this.preparation.request());
  }

  private canFollow(state: Ready) {
    const { connection } = this.connected ?? {};
    return connection?.canFollow(state.conversation, historyOf(state)) ?? false;
  }

  /**
   * A read that is going on asks for the account first. What starts here together shares the
   * check after that one.
   */
  private soon(start: () => void) {
    this.starts.push(start);
    if (this.starts.length > 1) return;
    setTimeout(() => this.startAll());
  }

  private startAll() {
    for (const start of this.starts.splice(0)) start();
  }

  /**
   * Reads the conversation again as if nothing were known of it. What is on the screen stays there
   * until something new can take its place. Does nothing while the server wants to be left alone.
   */
  reload(): boolean {
    const state = this.owner.state();
    if (agentReadRetryAt(state) > Date.now()) return false;
    this.beginAnew(
      isReady(state)
        ? { ...state, historyLoading: true, historyUnavailable: false }
        : { status: 'loading' },
    );
    return true;
  }

  private beginAnew(state: AgentResourceState, at?: number) {
    this.startOver(state);
    this.requested = true;
    this.opening.request(at);
  }

  /** The Agent was restarted. What is known of its details is out of date until they are read. */
  restarted() {
    this.owner.update((current) => (isReady(current) ? { ...current, restarting: true } : current));
    if (this.reload()) return;
    // The history has to wait, the details perhaps not. An answer that began before is too old.
    this.details.clear();
    this.details.request();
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

  /** Something was accepted that the stream will report, so a lost stream should not wait. */
  hurryStream() {
    this.following?.hurry();
  }

  /**
   * In the older protocol the answer to a message carries its events, and the stream pauses.
   * Absent in the other one.
   */
  answer() {
    const state = this.owner.state();
    const answer = this.connected?.connection.answer;
    if (!answer || !isReady(state)) return;
    this.answers += 1;
    this.changed();
    let ended = false;
    return {
      read: answer(state.conversation, this.report),
      end: () => {
        if (ended) return;
        ended = true;
        this.answers -= 1;
        this.changed();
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

  private startOver(state: AgentResourceState) {
    this.opening.clear();
    this.details.clear();
    this.failures = 0;
    this.detailsFailed = false;
    this.awaitingText = false;
    this.requested = false;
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
    }
    return this.connected.connection;
  }

  private disconnect() {
    this.endStream();
    this.connected = undefined;
    this.following = undefined;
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
    this.changed();
    try {
      const connection = await this.join(signal);
      const place = this.access?.place ?? (held && placeOf(held));
      if (place && complete) {
        // The stream brings everything else.
        const details = await connection.readDetails(place, signal);
        signal.throwIfAborted();
        this.showDetails(details, read);
      } else {
        await connection.load({ signal, place, anew: !repairing }, (part) => {
          signal.throwIfAborted();
          // Another part can still arrive after the load has failed. It must not hide the failure.
          if (over) return;
          gap = part.history === 'unavailable' ? part : undefined;
          this.show(part, read);
        });
      }
      this.failures = 0;
      return gap && this.waitAfter(gap.failure);
    } catch (error) {
      over = true;
      if (!signal.aborted) return this.openingFailed(error, repairing);
    }
  }

  /** A time that the server named also counts for the next visit and for a person who asks. */
  private waitAfter(failure: unknown) {
    const named = serverDelay(failure);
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
    // What was on the screen before a new load stays, and its stream goes on.
    this.awaitingText = false;
    if (isIdentityChanged(error)) this.disconnect();
    this.owner.update(() =>
      retained && isReady(retained)
        ? { ...retained, historyRetryAt: retryAt }
        : agentReadFailure(error, retryAt),
    );
    return wait;
  }

  private show(part: LoadedPart, read: number) {
    const { change } = part;
    const kept = isReady(this.owner.state());
    if (change) {
      this.awaitingText = false;
      // What was refused may be allowed for the conversation as it is now.
      if (this.refused) this.endStream();
    }
    const newer = this.shownRead > read;
    this.shownRead = Math.max(this.shownRead, read);
    this.owner.update((current) => {
      const held = isReady(current) ? current : undefined;
      const { detail, workspace } = held && newer ? held : part.details;
      const conversation =
        held?.conversation ??
        conversationFromTranscript({ agentId: this.id, turns: [], throughSeq: 0 });
      return {
        status: 'ready',
        detail,
        workspace,
        workspaceUnavailable: newer && held?.workspaceUnavailable,
        sandboxEvents: held?.sandboxEvents,
        conversation: change?.(conversation, held ? historyOf(held) : 'loading') ?? conversation,
        v2: this.connected?.connection.session,
        v2Items: change ? part.items : held?.v2Items,
        historyLoading: part.history === 'loading',
        historyUnavailable: part.history === 'unavailable',
      };
    });
    // Whoever asked still has the old conversation until the text of the new one is there.
    if (!this.requested || (kept && !change)) return;
    this.requested = false;
    if (kept) this.owner.reconnected();
    this.owner.renewed();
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
        this.beginAnew({ status: 'loading' }, agentReadRetryAt(this.owner.state()));
        return;
      }
      if (error instanceof WorkspaceReadUnavailable)
        this.owner.update((current) =>
          isReady(current) ? { ...current, workspaceUnavailable: true } : current,
        );
      const wait = this.waitAfter(error);
      this.details.holdUntil(Date.now() + wait);
      this.detailsFailed = !this.detailsFailed;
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

  /** Asks how the preparation goes. The conversation is read again only if something changed. */
  private async prepare(signal: AbortSignal): Promise<number | undefined> {
    const state = this.owner.state();
    if (!isReady(state)) return;
    try {
      const connection = this.connected?.connection ?? (await this.join(signal));
      let changed: AgentDetail | undefined;
      // The older stream does not say what becomes of a first message, so it is always loaded.
      if (state.detail.status === 'starting' || !connection.answer) {
        const startedAt = performance.now();
        const detail = await connection.readDetail(signal);
        if (!sameLocation(detail, state.detail))
          throw new Error('Agent projections changed identity.');
        this.preparationFailures = 0;
        const news = !samePreparation(detail, state.detail);
        this.owner.preparationRead(startedAt, this.visit!.epoch, news);
        if (!news) {
          const wait = preparationBackoff(this.unchanged++);
          this.preparation.holdUntil(Date.now() + Math.min(wait, PREPARATION_PAUSE_MS));
          return wait;
        }
        changed = detail;
      }
      await this.loadPrepared(signal, placeOf(state), changed);
      this.preparationFailures = 0;
      this.unchanged = 0;
      this.owner.preparationStep((this.owner.state() as Ready).detail.status);
      if (signal.aborted) return;
      this.preparation.holdUntil(Date.now() + PREPARATION_STEP_MS);
      return PREPARATION_STEP_MS;
    } catch (error) {
      if (signal.aborted || this.identityChanged(error)) return;
      if (error instanceof ApprovalBaselineRequired) this.withdrawReviews();
      this.owner.preparationFailed(error);
      const wait = retrySchedule(error, ++this.preparationFailures, REPAIR_MS).next;
      this.preparation.holdUntil(Date.now() + wait);
      return wait;
    }
  }

  private async loadPrepared(signal: AbortSignal, place: Place, news?: AgentDetail) {
    const read = ++this.reads;
    await this.connected!.connection.load(
      {
        signal,
        place,
        anew: false,
        onChecked: () => {
          // The new step is shown while the conversation is still being read.
          if (news && awaitsFirstMessage(news)) this.showProgress(news);
        },
      },
      (part) => {
        signal.throwIfAborted();
        this.show(part, read);
      },
    );
  }

  /** The rules for approvals changed while they were read, so nothing may be reviewed for now. */
  private withdrawReviews() {
    this.owner.update((current) =>
      isReady(current)
        ? { ...current, conversation: withApprovalProjection(current.conversation, noReviews) }
        : current,
    );
  }

  private showProgress(detail: AgentDetail) {
    this.owner.update((current) =>
      isReady(current) && Date.parse(current.detail.updatedAt) <= Date.parse(detail.updatedAt)
        ? { ...current, detail }
        : current,
    );
  }

  private startStream() {
    const stream = new AbortController();
    this.stream = stream;
    this.soon(() => {
      if (stream.signal.aborted) return;
      this.following!.run(stream.signal).catch((error: unknown) => {
        if (stream.signal.aborted || this.identityChanged(error)) return;
        this.refused = true;
        this.owner.stream('ended', error);
      });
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
    if (about?.news === 'prepared' && this.preparing) this.preparation.request();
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

function isReady(state: AgentResourceState): state is Ready {
  return state.status === 'ready';
}

function historyOf(state: Ready): History {
  return state.historyLoading ? 'loading' : state.historyUnavailable ? 'unavailable' : 'complete';
}

function placeOf({ workspace, detail }: Ready): Place {
  return { workspaceId: workspace.id, sandboxId: detail.sandbox.id };
}
