import { tabStorage } from '../../state/persisted';
import { currentSignIn } from '../../state/signIn';
import type { AgentResourceState } from '../controllerTypes';
import type { Connected, MessageRequests, OpenConversation } from './connection';
import { noInput, type Input, type InputBlock } from './input';
import { InputStore } from './InputStore';
import { AgentMessages, type MessageServers } from './messages';
import { QueueWatch } from './queueWatch';
import type { Access } from './reading';
import { isReady } from './readyState';
import { savedMessages } from './savedMessages';

/** Reading the conversation up to its end must not hold a message for longer. */
const CATCH_UP_MS = 10_000;

/** What only the open page knows. */
export interface WritingPage {
  /** Fails if this person may not write to the Agent now. Asked right before every request. */
  readonly requireAccess: () => Promise<void>;
  /** Puts a text that was not sent back into the message box, if the box is empty. */
  readonly restore: (text: string) => boolean;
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
      showReviews: (commandIds) => this.messages?.showReviews(commandIds),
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
    if (!this.messages) return;
    this.messages.permit(this.epoch !== undefined);
    this.queue.permit(this.epoch);
  }

  /** Why the page can take no message now, if it cannot. */
  block(blocked: InputBlock | undefined) {
    this.blocked = blocked;
    this.showBlock();
  }

  /** Called for every change of the Agent and its conversation. */
  changed() {
    const state = this.owner.state();
    this.showBlock();
    if (!this.messages || !isReady(state)) return;
    this.messages.showConversation(state.conversation);
    this.queue.showConversation(state.conversation);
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
    const place = {
      ...{ storage: tabStorage(), user: account.user, agent: this.agent },
      ...account.record,
    };
    const closed = new AbortController();
    const { signal } = closed;
    const requests = account.messages({ answer: this.owner.answer, signal });
    const store = new InputStore(
      savedMessages(place, account.requireCurrent),
      currentSignIn,
      (text) => this.page?.restore(text) ?? false,
    );
    const { change } = requests;
    const check = () => this.watched(account.check);
    const requireAccess = () => this.requireAccess();
    const servers: MessageServers = {
      input: {
        find: (message) => this.watched(() => requests.find(message)),
        submit: (message, rekeyed) => this.watched(() => requests.submit(message, rekeyed)),
        ...{ check, requireAccess },
      },
      questions: this.questions(requests, signal),
    };
    const messages = new AgentMessages(
      store,
      servers,
      servers,
      () => this.readConversation(signal),
      change && {
        server: { change: (row) => this.watched(() => change(row)), check, requireAccess },
        refresh: this.queue.refresh,
      },
    );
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
    messages.permit(this.epoch !== undefined);
    this.queue.permit(this.epoch);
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

  private async requireAccess() {
    if (!this.page) throw new Error('The page is closed.');
    await this.watched(this.page.requireAccess);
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
      this.owner.identityChanged(error);
      throw error;
    }
  }
}
