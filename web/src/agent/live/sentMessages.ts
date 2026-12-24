import type { V2CommandStatus } from '@cma/client';
import type { ConversationState } from '../conversation';
import type { ConversationMessage } from '../model';
import { commandOf, perhapsShown, type InputEvent } from './input';
import { askForEnd, type StatusServer } from './inputDelivery';
import type { InputStore } from './InputStore';

/**
 * A worker of the server writes the end of a message a moment after its turn or its time to wait is
 * over. It can also wait for a person for hours, so the pauses grow.
 */
const FIRST_PAUSE_MS = 5000;
const LONGEST_PAUSE_MS = 60_000;

type End = Extract<InputEvent, { type: 'ended' }>['outcome'];
type SeenConversation = Pick<ConversationState, 'messages' | 'cursor' | 'activeRunId'>;

interface SentMessagesPage {
  /** The conversation has a message that can be this one, which has no answer yet. */
  readonly onPerhapsShown: (id: string) => void;
  /** What an end means on this page. Without it, the end is the one that the server gave. */
  readonly endOf?: (end: End, status: V2CommandStatus) => End;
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
  private again?: StatusServer;
  private asking?: Promise<void>;
  private next?: ReturnType<typeof setTimeout>;
  private open = true;

  constructor(
    private readonly store: InputStore,
    /** For the questions that nobody asked for. A route that names no command has none. */
    private readonly questions: StatusServer | undefined,
    private readonly page: SentMessagesPage,
  ) {}

  /** The last event of the conversation that this tab has seen. */
  get cursor() {
    return this.last;
  }

  close() {
    this.open = false;
    clearTimeout(this.next);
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
    void this.follow();
  }

  /**
   * Asks what became of the accepted messages: now, when a turn starts or ends, and again later
   * while the server has no end for one. Ends when everything is asked.
   */
  follow(questions = this.questions): Promise<void> {
    if (!questions) return Promise.resolve();
    // The question of a person counts more than one that nobody asked for.
    if (!this.again || questions !== this.questions) this.again = questions;
    return (this.asking ??= Promise.resolve().then(() => this.askAll()));
  }

  private async askAll() {
    let next = Infinity;
    while (this.again && this.open) {
      const questions = this.again;
      this.again = undefined;
      next = Infinity;
      for (const { delivery } of this.store.state().messages)
        if (this.open && delivery.phase === 'accepted')
          next = Math.min(next, await this.ask(questions, delivery.commandId));
    }
    this.asking = undefined;
    clearTimeout(this.next);
    if (this.open && Number.isFinite(next))
      this.next = setTimeout(() => void this.follow(), next - Date.now());
  }

  /** Gives the time at which to ask again. A change of the conversation asks before that. */
  private async ask(questions: StatusServer, commandId: string): Promise<number> {
    const { store } = this;
    let known: V2CommandStatus | undefined;
    const status = async () => {
      known = await questions.status(commandId);
      if (this.open) this.learnTurn(known);
      return known;
    };
    const report: InputStore['report'] = (event) => {
      const { endOf } = this.page;
      if (event.type === 'ended' && known && endOf)
        store.report({ ...event, outcome: endOf(event.outcome, known) });
      else store.report(event);
    };
    const { accountChanged } = store;
    await askForEnd({ report, accountChanged }, { ...questions, status }, commandId);
    const message = store.state().messages.find((row) => commandOf(row) === commandId);
    const ended = message?.delivery.phase !== 'accepted';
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
        .map(([sequence, { content, commandId, runId = '' }]) => ({
          sequence,
          text: content,
          commandId: commandId ?? this.turns.get(runId),
        })),
    });
    for (const id of perhapsShown(before, this.store.state())) this.page.onPerhapsShown(id);
  }
}
