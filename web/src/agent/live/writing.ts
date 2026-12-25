import { currentSignIn } from '../../state/signIn';
import { stoppedMessage } from '../controllerError';
import type { AgentResourceState } from '../controllerTypes';
import type { Connected, MessageRequests, OpenConversation } from './connection';
import { hasStarted, noInput, type Input, type InputBlock } from './input';
import { InputStore } from './InputStore';
import { AgentMessages, type MessageServers } from './messages';
import { QueueWatch } from './queueWatch';
import type { Access } from './reading';
import { historyOf, isReady } from './readyState';
import { savedMessages } from './savedMessages';

/** Reading the conversation up to its end must not hold a message for longer. */
const CATCH_UP_MS = 10_000;

/** What only the open page knows. */
export interface WritingPage {
  /** Fails if this person may not write to the Agent now. Asked right before every request. */
  readonly requireAccess: (signal: AbortSignal) => Promise<void>;
  /** Puts a text that was not sent back into the message box, if the box is empty. */
  readonly restore: (text: string) => boolean;
  /** A request failed. What the message says about it is not the page's concern. */
  readonly onError?: (error: unknown) => void;
  /** The page has opened without the messages that the tab had saved. */
  readonly onRecordUnreadable: () => void;
  /** The browser could not save what has just happened to a message. */
  readonly onRecordUnsaved: () => void;
}

export interface WritingOwner extends Pick<OpenConversation, 'answer'> {
  readonly state: () => AgentResourceState;
  readonly catchUp: (signal: AbortSignal) => Promise<void>;
  /** Whether a Stop is on its way. A message must not overtake it. */
  readonly stopping: () => boolean;
  /** The messages have changed, or whether their list can be read. */
  readonly changed: () => void;
  /** Ends everything if another account has answered. */
  readonly identityChanged: (error: unknown) => boolean;
}

interface Opened {
  readonly messages: AgentMessages;
  readonly interruption: MessageRequests['interruption'];
  readonly close: () => void;
}

const unopened: Input = { ...noInput, blocked: 'loading' };

/**
 * The messages of the open conversation and the list of those that wait. They need a page where a
 * person can write, and the account that has opened the conversation. The record of the tab brings
 * them back on the next visit.
 */
export class Writing {
  private connected?: Connected;
  private page?: WritingPage;
  private opened?: Opened;
  private blocked?: InputBlock;
  /** The page's number for the account, while somebody can see the page. */
  private epoch?: number;
  private readonly queue: QueueWatch;

  constructor(
    private readonly agent: string,
    private readonly owner: WritingOwner,
  ) {
    this.queue = new QueueWatch({
      queue: () => this.connected?.connection.queue,
      showList: (rows) => this.messages?.showList(rows),
      listStarts: () => this.messages?.listStarts(),
      held: (until) => this.messages?.hold(until),
      reviewsLeave: () => this.messages?.reviewsLeave(),
      showReviews: (commandIds) => this.messages?.showReviews(commandIds) ?? false,
      worksForUs: () => hasStarted(this.input),
      changed: owner.changed,
      identityChanged: owner.identityChanged,
    });
  }

  get messages() {
    return this.opened?.messages;
  }

  get input(): Input {
    return this.messages?.store.state() ?? unopened;
  }

  /** The list on the screen may be out of date, because the last reading failed. */
  get listUnreadable() {
    return this.queue.unreadable;
  }

  /** Absent if the page is not open or the runtime cannot be asked. */
  get interruption() {
    return this.opened?.interruption;
  }

  /** A page has opened. Gives what closes it. */
  open(page: WritingPage) {
    this.page = page;
    this.start();
    return () => {
      if (this.page !== page) return;
      this.page = undefined;
      this.end();
    };
  }

  /** The conversation is connected, or another account has ended the connection. */
  connect(connected: Connected | undefined) {
    this.end();
    this.connected = connected;
    this.start();
  }

  /** Nothing is asked for while nobody can see the page or its access is not confirmed. */
  permit(access: Access | undefined) {
    this.epoch = access && !access.hidden && !access.checking ? access.epoch : undefined;
    this.watch();
  }

  /**
   * Each question costs an account check, and the first text of the conversation would have to wait
   * for it. So nothing is asked before the text is there or the load has ended without one.
   */
  private watch() {
    const state = this.owner.state();
    if (!this.messages) return;
    const shown = isReady(state) ? state.conversation : undefined;
    const loaded =
      isReady(state) && (historyOf(state) !== 'loading' || state.conversation.messages.length > 0);
    const epoch = loaded ? this.epoch : undefined;
    if (shown) this.messages.showConversation(shown);
    // Until its place in the stream is known, a text does not say what runs.
    if (loaded && (historyOf(state) !== 'loading' || state.conversation.agentCursor !== undefined))
      this.queue.showConversation(state.conversation);
    this.messages.permit(epoch !== undefined);
    this.queue.permit(epoch);
  }

  /** Why the page can take no message now, if it cannot. */
  block(blocked: InputBlock | undefined) {
    this.blocked = blocked;
    this.showBlock();
  }

  /** Called for every change of the Agent and its conversation. */
  changed() {
    this.showBlock();
    this.watch();
  }

  /** For a person. */
  readonly readListAgain = () => this.queue.lookAgain();

  /** Events may have been missed. */
  readonly refreshList = () => this.queue.refresh();

  /** Called when only Stop has changed. */
  showBlock() {
    const state = this.owner.state();
    // What is known of a restarted Agent is out of date until it was read again.
    const known = isReady(state) && !state.restarting;
    const blocked = this.blocked ?? (this.owner.stopping() ? 'stopping' : undefined);
    this.messages?.block(known ? blocked : 'loading');
  }

  private start() {
    const { account, connection } = this.connected ?? {};
    if (this.opened || !this.page || !account || !connection) return;
    const place = { user: account.user, agent: this.agent, ...account.record };
    const closed = new AbortController();
    const { signal } = closed;
    const requests = account.messages({ answer: this.owner.answer, signal });
    const store = new InputStore(
      savedMessages(place, account.requireCurrent, () => this.page?.onRecordUnreadable()),
      currentSignIn,
      (text) => this.page?.restore(text) ?? false,
      () => this.page?.onRecordUnsaved(),
    );
    const { change } = requests;
    const check = () => this.watched(account.check);
    const servers: MessageServers = {
      input: {
        find: (message) => this.watched(() => requests.find(message)),
        submit: (message, rekeyed) => this.watched(() => requests.submit(message, rekeyed)),
        check,
        requireAccess: () => this.requireAccess(signal),
        stopped: () => stoppedMessage(this.owner.state()),
      },
      questions: this.questions(requests, signal),
    };
    const messages = new AgentMessages(
      store,
      servers,
      servers,
      () => this.readConversation(signal),
      change && {
        // It costs nothing and starts nothing, so whoever may no longer send can still do it.
        server: { change: (row) => this.watched(() => change(row)), check },
        refresh: this.queue.refresh,
        lookAgain: this.queue.lookAgain,
        hold: this.queue.hold,
      },
    );
    // The page before this one can have learned it.
    if (this.queue.heldUntil > Date.now()) messages.hold(this.queue.heldUntil);
    const stopListening = store.subscribe(this.owner.changed);
    this.opened = {
      messages,
      interruption:
        requests.interruption && ((target) => this.watched(() => requests.interruption!(target))),
      close() {
        stopListening();
        closed.abort();
        messages.close();
      },
    };
    this.changed();
    this.owner.changed();
  }

  private questions({ questions }: MessageRequests, signal: AbortSignal) {
    return (
      questions && {
        check: () => this.watched(questions.check),
        status: (commandId: string) => this.watched(() => questions.status(commandId)),
        readable: async () => {
          await this.connected!.connection.readDetail(signal);
          return true;
        },
      }
    );
  }

  private end() {
    if (!this.opened) return;
    this.opened.close();
    this.opened = undefined;
    this.queue.close();
    this.owner.changed();
  }

  private async requireAccess(signal: AbortSignal) {
    const { page } = this;
    if (!page) throw new Error('The page is closed.');
    await this.watched(() => page.requireAccess(signal));
  }

  private async readConversation(signal: AbortSignal) {
    await this.owner.catchUp(AbortSignal.any([signal, AbortSignal.timeout(CATCH_UP_MS)]));
    const state = this.owner.state();
    if (!isReady(state)) throw new Error('The conversation cannot be read now.');
    return state.conversation;
  }

  /** Another account ends the whole page, not only the request that has noticed it. */
  private async watched<T>(request: () => Promise<T>): Promise<T> {
    try {
      return await request();
    } catch (error) {
      if (!this.owner.identityChanged(error)) this.page?.onError?.(error);
      throw error;
    }
  }
}
