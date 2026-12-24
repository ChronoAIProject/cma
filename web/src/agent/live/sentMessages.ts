import { serverDelay, type V2CommandStatus } from '@cma/client';
import type { ConversationState } from '../conversation';
import type { ConversationMessage } from '../model';
import { DueRead } from './dueRead';
import { commandOf, perhapsShown, type InputEvent, type QueueRow } from './input';
import { askForEnd, type StatusServer } from './inputDelivery';
import type { InputStore } from './InputStore';

/**
 * A worker of the server writes the end of a message a moment after its turn or its time to wait is
 * over. It can also wait for a person for hours, so the pauses grow.
 */
const FIRST_PAUSE_MS = 5000;
const LONGEST_PAUSE_MS = 60_000;

type SeenConversation = Pick<ConversationState, 'messages' | 'cursor' | 'activeRunId'>;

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
  private readonly questions = new DueRead((signal) => this.askAll(signal));
  private readonly presses: Press[] = [];
  /** The accepted messages that were not in the list when it was read last. */
  private unlisted = new Set<string>();

  constructor(
    private readonly store: InputStore,
    /** For the questions that nobody pressed for. A route that names no command has none. */
    private readonly server: StatusServer | undefined,
    /** Asks whether this message arrived. It fails if the tab cannot save the question. */
    private readonly lookUp: (id: string) => Promise<void>,
    /** Whether the page reads the list of what waits, and has not done it yet. */
    private awaitsList = false,
  ) {}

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
    this.follow();
  }

  /**
   * The list was read, or it could not be (`rows` is absent). It says about its messages all that
   * there is to say. One that was just accepted, or left it, has to be asked about.
   */
  showList(rows?: readonly QueueRow[]) {
    if (rows) this.store.report({ type: 'queue', rows });
    this.awaitsList = false;
    const before = this.unlisted;
    this.unlisted = new Set(
      this.store
        .state()
        .messages.flatMap(({ delivery }) =>
          delivery.phase === 'accepted' && !delivery.waiting ? [delivery.commandId] : [],
        ),
    );
    if ([...this.unlisted].some((commandId) => !before.has(commandId))) this.follow();
  }

  /** Asks again for every message without an answer, because the last question may have failed. */
  lookUpAll() {
    for (const { id, delivery } of this.store.state().messages)
      if (delivery.phase === 'unconfirmed') this.unanswered.add(id);
    if (this.unanswered.size > 0) this.questions.request();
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
      if (signal.aborted || this.mustWait()) break;
      await this.lookUp(id).catch(() => undefined);
      // One that was cut off, or has to wait, is still owed.
      if (!signal.aborted && !this.mustWait()) this.unanswered.delete(id);
    }
    if (!this.server) this.follow();
    const presses = this.presses.splice(0);
    const server = presses.at(-1)?.server ?? this.server;
    let next = this.unanswered.size > 0 ? Date.now() : Infinity;
    for (const { delivery } of this.store.state().messages) {
      if (!server || signal.aborted || (this.awaitsList && presses.length === 0)) break;
      if (delivery.phase !== 'accepted' || delivery.waiting) continue;
      // The server has just named a time, and the other questions wait for it too.
      const again = this.mustWait() ? 0 : await this.askAbout(server, delivery.commandId);
      next = Math.min(next, again);
    }
    for (const { answered } of presses) answered();
    return Number.isFinite(next) ? next - Date.now() : undefined;
  }

  /** A time that the server named for sending holds the questions too. */
  private mustWait() {
    this.questions.holdUntil(this.store.state().retryAt ?? 0);
    return this.questions.held;
  }

  /** Gives the time at which to ask again. A change of the conversation asks before that. */
  private async askAbout(server: StatusServer, commandId: string): Promise<number> {
    const { store } = this;
    const withCommand = () => store.state().messages.find((row) => commandOf(row) === commandId);
    const { request } = withCommand() ?? {};
    let known: V2CommandStatus | undefined;
    const timed: StatusServer = {
      check: () => this.timed(() => server.check()),
      readable: () => this.timed(() => server.readable()),
      status: async () => {
        known = await this.timed(() => server.status(commandId));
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
    await askForEnd({ report, accountChanged: store.accountChanged }, timed, commandId);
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
        this.questions.holdUntil(until);
        this.store.report({ type: 'status-held', until });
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
    for (const id of perhapsShown(before, this.store.state())) {
      this.unanswered.add(id);
      this.questions.request();
    }
  }
}
