import { retryDelay, serverDelay, type V2CommandStatus } from '@cma/client';
import type { ConversationState } from '../conversation';
import type { ConversationMessage } from '../model';
import { DueRead } from './dueRead';
import {
  commandOf,
  heldUntil,
  noInput,
  perhapsListed,
  perhapsShown,
  type Delivery,
  type InputEvent,
  type InputMessage,
  type QueueRow,
} from './input';
import { askForEnd, type StatusServer } from './inputDelivery';
import type { InputStore } from './InputStore';

/**
 * A worker of the server writes the end of a message a moment after its turn or its time to wait is
 * over. It can also wait for a person for hours, so the pauses grow.
 */
const FIRST_PAUSE_MS = 5000;
const LONGEST_PAUSE_MS = 60_000;

type SeenConversation = Pick<ConversationState, 'messages' | 'cursor' | 'activeRunId'>;

/** For one that this tab sent, its own status is the authority. */
const isReviewed = (reviewed: ReadonlySet<string>, message: InputMessage) =>
  message.request === undefined && reviewed.has(commandOf(message) ?? '');

/** Whoever pressed waits for the answers. */
interface Press {
  readonly server: StatusServer;
  readonly answered: () => void;
}

/**
 * Finds out what became of the messages that this tab sent.
 *
 * A conversation does not always name the command of a message. The status of a command names its
 * turn, so the message of that turn is the one that this tab sent. Its text proves nothing, because
 * two people can send the same one.
 */
export class SentMessages {
  private readonly rows = new Map<number, ConversationMessage>();
  private readonly turns = new Map<string, string>();
  /** How often a status was read without an end since the last thing that explained why. */
  private readonly asked = new Map<string, number>();
  private last = 0;
  private running?: string;
  /** The messages without an answer that the page still has to look up. */
  private readonly unanswered = new Set<string>();
  /** The next question about them. A named time is the shortest pause, and failures lengthen it. */
  private lookUpAt = 0;
  private failures = 0;
  /** As they were after the server had answered a question. One that is sent again is not here. */
  private readonly heard = new WeakSet<InputMessage>();
  private readonly questions = new DueRead((signal) => this.askAll(signal));
  private readonly presses: Press[] = [];
  /** The commands that need a look by the owner, as far as their list was read. */
  private reviewed: ReadonlySet<string> = new Set();
  /** Those that needed none by their status, since the list of them was asked for. */
  private readonly cleared = new Set<string>();
  /** The accepted messages that were not in the list when it was read last. */
  private unlisted = new Set<string>();
  /** The page reads the list of what waits, and has not done it yet. */
  private awaitsList: boolean;
  /** The list could not be read, so only their status says what became of those that wait. */
  private withoutList = false;

  constructor(
    private readonly store: InputStore,
    /** For the questions that nobody pressed for. A route that names no command has none. */
    private readonly server: StatusServer | undefined,
    /** Asks whether this message arrived. Gives whether it is `heard`, or fails with the error. */
    private readonly lookUp: (id: string) => Promise<boolean>,
    /** Absent if the page reads no list of what waits. */
    private readonly list?: { readonly hold: (until: number) => void },
  ) {
    this.awaitsList = list !== undefined;
  }

  /** The last event of the conversation that this tab has seen. */
  get cursor() {
    return this.last;
  }

  /** Before the first permission nothing is asked. What becomes due without one is asked later. */
  permit(permitted: boolean) {
    this.questions.permit(permitted);
  }

  close() {
    this.permit(false);
    for (const { answered } of this.presses.splice(0)) answered();
  }

  /**
   * Called for every change of the conversation, also for each part of an answer. The live updates
   * and a new reading both come here, and one of them can be behind the other. So a message that was
   * seen once stays, and only the newer one of the two says what is running.
   */
  showConversation({ messages, cursor, activeRunId }: SeenConversation) {
    const newer = cursor >= this.last;
    let changed = false;
    for (const row of messages) {
      const { role, status, sequence } = row;
      if (role !== 'user' || status !== 'complete' || sequence === undefined) continue;
      const known = this.rows.get(sequence);
      if (known === row || (known && !newer)) continue;
      this.rows.set(sequence, row);
      changed = true;
    }
    if (newer) {
      changed ||= activeRunId !== this.running;
      this.last = cursor;
      this.running = activeRunId;
    }
    if (!changed) return;
    this.report();
    // The page asks again after a question without an answer only when there is news: the next list,
    // or here without one. What a status says about one message is no news about another. It comes
    // in the same run as the question, so the two would follow each other without a pause.
    if (!this.list) this.askWhether(this.unheard());
    this.follow();
  }

  /**
   * The list was read, or it could not be (`rows` is absent). It says about its messages all that
   * there is to say. One that was just accepted, or left it, has to be asked about. So has one
   * without an answer that may be in it.
   */
  showList(rows?: readonly QueueRow[]) {
    if (rows) {
      this.store.report({ type: 'queue', rows });
      this.askWhether([...perhapsListed(this.store.state()), ...this.unheard()]);
    }
    const { awaitsList } = this;
    this.awaitsList = false;
    this.withoutList = rows === undefined;
    const before = this.unlisted;
    this.unlisted = new Set(
      this.store
        .state()
        .messages.flatMap(({ delivery }) =>
          delivery.phase === 'accepted' && !delivery.waiting && !this.goesWithList(delivery)
            ? [delivery.commandId]
            : [],
        ),
    );
    if ([...this.unlisted].some((commandId) => !before.has(commandId))) this.follow();
    // The first questions have waited for this list.
    else if (awaitsList) this.listStarts();
  }

  /** The request for the list of those that need a look has just left. */
  reviewsLeave() {
    this.cleared.clear();
  }

  /**
   * That list was read. It answers for the messages from elsewhere, until one is no longer in it.
   * A status that came after its request is newer. Gives whether one of them stands on the page,
   * because then only the next list says that the look is over.
   */
  showReviews(commandIds: readonly string[]): boolean {
    const before = this.reviewed;
    this.reviewed = new Set(commandIds.filter((commandId) => !this.cleared.has(commandId)));
    for (const commandId of this.reviewed)
      this.store.report({ type: 'observed', commandId, notice: 'review' });
    const { messages } = this.store.state();
    if (messages.some((row) => isReviewed(before, row) && !isReviewed(this.reviewed, row)))
      this.follow();
    return messages.some((row) => isReviewed(this.reviewed, row));
  }

  /**
   * The list of what waits is asked for now. While it cannot be read, the questions about its
   * messages go out with it and share the account checks.
   */
  listStarts() {
    const { messages } = this.store.state();
    if (messages.some(({ delivery }) => this.goesWithList(delivery))) this.follow();
  }

  /** It may still wait, and the list that would say so cannot be read. */
  private goesWithList(delivery: Delivery) {
    if (!this.withoutList || delivery.phase !== 'accepted' || delivery.started) return false;
    return delivery.waiting !== undefined || !delivery.left;
  }

  /** The server wants no question before this time, whatever it was asked for. */
  hold(until: number) {
    this.questions.holdUntil(until);
    this.store.report({ type: 'status-held', until });
  }

  /** Asks again for every message without an answer, because the last question may have failed. */
  lookUpAll() {
    const { messages } = this.store.state();
    this.askWhether(
      messages.flatMap(({ id, delivery }) => (delivery.phase === 'unconfirmed' ? [id] : [])),
    );
  }

  private askWhether(ids: readonly string[]) {
    for (const id of ids) this.unanswered.add(id);
    if (ids.length > 0) this.questions.request(this.lookUpAt);
  }

  /** Their text is in the conversation. One answer is enough, but there was none. */
  private unheard(): readonly string[] {
    const input = this.store.state();
    const shown = new Set(perhapsShown(noInput, input));
    return input.messages.flatMap((row) =>
      shown.has(row.id) && !this.heard.has(row) ? [row.id] : [],
    );
  }

  /** A press has ended. While a named time runs, it left the question about its message to this. */
  askAfterWait() {
    if (this.mustWait()) this.lookUpAll();
  }

  /**
   * Asks what became of the accepted messages: now, when a turn starts or ends, and again later
   * while the server has no end for one. Where nobody can ask, the conversation has the last word.
   */
  follow() {
    if (this.server) return this.questions.request();
    for (const { delivery } of this.store.state().messages)
      if (delivery.phase === 'accepted' && delivery.started)
        this.store.report({ type: 'ended', commandId: delivery.commandId, outcome: 'ran' });
  }

  /** The same for a person. Ends with the answers. */
  ask(server: StatusServer): Promise<void> {
    return new Promise((answered) => {
      this.presses.push({ server, answered });
      this.questions.request();
    });
  }

  /** First the messages without an answer, because one that arrived has a status to ask for. */
  private async askAll(signal: AbortSignal): Promise<number | undefined> {
    if (this.mustWait()) return 0;
    for (const id of this.unanswered) {
      if (signal.aborted || this.mustWait() || this.lookUpAt > Date.now()) break;
      const owed = await this.askAgain(id);
      // One that was cut off is still owed.
      if (!owed && !signal.aborted) this.unanswered.delete(id);
    }
    if (!this.server) this.follow();
    const presses = this.presses.splice(0);
    const server = presses.at(-1)?.server ?? this.server;
    let next = this.unanswered.size > 0 ? this.lookUpAt : Infinity;
    for (const message of this.store.state().messages) {
      if (!server || signal.aborted || (this.awaitsList && presses.length === 0)) break;
      const { delivery } = message;
      if (delivery.phase !== 'accepted') continue;
      if (isReviewed(this.reviewed, message) && presses.length === 0) continue;
      const withList = this.goesWithList(delivery);
      if (delivery.waiting && !withList) continue;
      // The server has just named a time, and the other questions wait for it too.
      const pressed = presses.length > 0 && delivery.notice !== undefined;
      const again = this.mustWait() ? 0 : await this.askAbout(server, delivery.commandId, pressed);
      if (!withList) next = Math.min(next, again);
    }
    for (const { answered } of presses) answered();
    return Number.isFinite(next) ? next - Date.now() : undefined;
  }

  /** Gives whether the server wants the same question later. Any other failure waits for news. */
  private async askAgain(id: string): Promise<boolean> {
    try {
      if (!(await this.timed(() => this.lookUp(id)))) return false;
    } catch (error) {
      this.failures += 1;
      if (serverDelay(error) === undefined) return false;
      this.lookUpAt = Date.now() + retryDelay(error, this.failures, 'read');
      return true;
    }
    this.failures = 0;
    // Taken after the answer has written its `others`. The object before it would never be found
    // again, and the page would ask with every list.
    const message = this.store.state().messages.find((row) => row.id === id);
    if (message) this.heard.add(message);
    return false;
  }

  private mustWait() {
    this.questions.holdUntil(heldUntil(this.store.state()));
    return this.questions.held;
  }

  /** Gives the time at which to ask again. A change of the conversation asks before that. */
  private async askAbout(
    server: StatusServer,
    commandId: string,
    pressed: boolean,
  ): Promise<number> {
    const { store } = this;
    const withCommand = () => store.state().messages.find((row) => commandOf(row) === commandId);
    const { request } = withCommand() ?? {};
    let known: V2CommandStatus | undefined;
    const timed: StatusServer = {
      check: () => this.timed(() => server.check()),
      readable: () => this.timed(() => server.readable()),
      status: async () => {
        known = await this.timed(() => server.status(commandId));
        if (known.review_required) this.cleared.delete(commandId);
        else this.cleared.add(commandId);
        // The turn belongs to the message that started it, not to one that came into it.
        if (request?.kind !== 'steer') this.learnTurn(known);
        return known;
      },
    };
    const report = (event: InputEvent) => {
      // It would stand nowhere until the conversation has come so far.
      if (event.type === 'ended' && event.outcome === 'ran' && this.isBehind(known)) return;
      store.report(event);
    };
    await askForEnd({ report, accountChanged: store.accountChanged }, timed, commandId, pressed);
    const ended = withCommand()?.delivery.phase !== 'accepted';
    const turn = known?.turn_sequence ?? undefined;
    if (ended || (turn !== undefined && String(turn) === this.running)) {
      this.asked.delete(commandId);
      return Infinity;
    }
    const expiry = known && turn === undefined ? Date.parse(known.queue_deadline) : 0;
    if (expiry > Date.now()) {
      this.asked.delete(commandId);
      return expiry + FIRST_PAUSE_MS;
    }
    const count = this.asked.get(commandId) ?? 0;
    this.asked.set(commandId, count + 1);
    return Date.now() + Math.min(FIRST_PAUSE_MS * 2 ** count, LONGEST_PAUSE_MS);
  }

  /** Whether the turn of the command is further than the conversation that the page shows. */
  private isBehind(status: V2CommandStatus | undefined) {
    if (status?.turn_sequence == null) return false;
    // The message comes right after the start of its turn.
    return this.last < Math.max(status.turn_sequence + 1, status.observed_cursor ?? 0);
  }

  /**
   * If the server names a time in any answer on the way to a status, all questions wait for it, and
   * so does the button of a person.
   */
  private async timed<T>(request: () => Promise<T>): Promise<T> {
    try {
      return await request();
    } catch (error) {
      const delay = serverDelay(error);
      if (delay !== undefined) {
        const until = Date.now() + delay;
        this.hold(until);
        this.list?.hold(until);
      }
      throw error;
    }
  }

  private learnTurn({ receipt, turn_sequence: turn }: V2CommandStatus) {
    if (turn === null) return;
    this.turns.set(String(turn), receipt.command_id);
    this.report();
  }

  private report() {
    const before = this.store.state();
    this.store.report({
      type: 'conversation',
      messages: [...this.rows.entries()]
        .sort(([one], [other]) => one - other)
        .map(([sequence, { content, commandId, runId }]) => ({
          sequence,
          text: content,
          // Without a question for it, a message is known by the turn that it has started.
          commandId: commandId ?? (this.server ? this.turns.get(runId ?? '') : runId),
        })),
    });
    this.askWhether(perhapsShown(before, this.store.state()));
  }
}
