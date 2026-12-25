import type { ConversationState } from '../conversation';
import { changeMessage, repeatChange, type ChangeServer } from './changeDelivery';
import {
  commandOf,
  nextKey,
  textOf,
  wasWritten,
  type InputBlock,
  type MessageRequest,
  type QueueRow,
} from './input';
import {
  checkMessage,
  continueMessage,
  sendMessage,
  type InputServer,
  type StatusServer,
} from './inputDelivery';
import { MESSAGE_NOT_SENT } from '../controllerError';
import type { MessageAction } from './InputMessages';
import { NotSavedError, type InputStore } from './InputStore';
import { SentMessages } from './sentMessages';

export const REPEAT_UNSAVED = 'Nothing was sent again, because this browser can’t save it.';
/** Another copy of the message can be on its way, so this must not say that it was not sent. */
export const NOTHING_REPEATED = `${REPEAT_UNSAVED} Your message may already have arrived.`;

/** What a person reads if a press on "Send" led to nothing. Its text is still in the box. */
export const whyNotSent = (error: unknown) =>
  error instanceof NotSavedError ? error.message : MESSAGE_NOT_SENT;

/** The requests of a page. */
export interface MessageServers {
  readonly input: Omit<InputServer, 'refresh'>;
  /** The older protocol has no question for what became of a message. */
  readonly questions?: StatusServer;
}

/** A page that shows what waits, also from elsewhere. */
export interface MessageList {
  readonly server: ChangeServer;
  /** The server has just taken something, so the list is read again soon. */
  readonly refresh: () => void;
  /** For a person. Reads the list, and which messages need a look by the owner. */
  readonly lookAgain: () => void;
  /** The server wants no question before this time. */
  readonly hold: (until: number) => void;
}

export interface MessageChange {
  readonly text?: string;
  /** The one that the person saw, if the list can have a later one by now. */
  readonly revision?: number;
}

/** The messages that this tab sent to one Agent, while its page is open. */
export class AgentMessages {
  private readonly pressed: InputServer;
  private readonly sent: SentMessages;
  private visible = false;

  constructor(
    readonly store: InputStore,
    private readonly forPress: MessageServers,
    forItself: MessageServers,
    readConversation: () => Promise<ConversationState>,
    private readonly list?: MessageList,
  ) {
    const refresh = async () => this.showConversation(await readConversation());
    this.pressed = { ...forPress.input, refresh };
    const byItself = { ...forItself.input, refresh };
    this.sent = new SentMessages(
      store,
      forItself.questions,
      (id) => checkMessage(store, byItself, id),
      list,
    );
    this.sent.follow();
  }

  /**
   * The page asks nothing by itself while nobody can see it. Each time somebody can see it again, it
   * looks for every message without an answer, because the last question may have failed.
   */
  permit(visible: boolean) {
    if (this.visible === visible) return;
    this.visible = visible;
    if (visible) this.sent.lookUpAll();
    this.sent.permit(visible);
  }

  close() {
    this.store.close();
    this.sent.close();
  }

  /**
   * Whether the press was taken. Then the message is in the record of the tab, and its text can
   * leave the place where it was written. Fails if the text is too long or cannot be saved.
   * `accepted` is called once the server has it, also if that takes another press.
   */
  send(
    text: string,
    request: MessageRequest = { kind: 'message' },
    accepted?: (commandId: string) => void,
  ): boolean {
    const id = crypto.randomUUID();
    const sending = sendMessage(this.store, this.pressed, {
      id,
      text,
      request,
      from: { signIn: this.store.signIn(), after: this.sent.cursor },
      box: wasWritten(request),
    });
    if (!sending) return false;
    if (accepted) this.whenAccepted(id, accepted);
    void sending.then(() => this.pressEnded());
    return true;
  }

  private whenAccepted(id: string, accepted: (commandId: string) => void) {
    const stop = this.store.subscribe(() => {
      const { messages } = this.store.state();
      const message = messages.find((row) => row.id === id || row.id === nextKey(id));
      const phase = message?.delivery.phase;
      if (message && phase !== 'accepted' && phase !== 'ended') return;
      stop();
      const commandId = message && commandOf(message);
      if (commandId !== undefined) accepted(commandId);
    });
  }

  /**
   * The same for a message that waits. Without a text it is removed. Gives nothing if the press was
   * not taken, and otherwise ends with the answer.
   */
  change(commandId: string, change: MessageChange = {}): Promise<void> | undefined {
    if (!this.list) return undefined;
    const pressed = { key: crypto.randomUUID(), commandId, ...change };
    return changeMessage(this.store, this.list.server, pressed)?.then(() => this.pressEnded());
  }

  /** Ends with the answer. */
  async repeatChange(key: string) {
    if (!this.list) return;
    await repeatChange(this.store, this.list.server, key, crypto.randomUUID());
    this.pressEnded();
  }

  discardChange(key: string) {
    this.store.report({ type: 'change-discarded', key });
  }

  /** Ends with the answer to what the press has asked. */
  async act(id: string, action: MessageAction) {
    const input = this.store.state();
    const message = input.messages.find((row) => row.id === id);
    if (!message) return;
    if (action === 'discarded') this.store.report({ type: 'discarded', id });
    else if (action === 'returned') {
      if (this.store.restore(textOf(input, message))) this.store.report({ type: 'returned', id });
    } else if (action === 'status') {
      this.list?.lookAgain();
      if (this.forPress.questions) await this.sent.ask(this.forPress.questions);
    } else {
      await continueMessage(this.store, this.pressed, id);
      this.pressEnded();
    }
  }

  block(blocked: InputBlock | undefined) {
    this.store.report({ type: 'availability', blocked });
  }

  showConversation(conversation: ConversationState) {
    this.sent.showConversation(conversation);
  }

  /** Without rows: the list could not be read. */
  showList(rows?: readonly QueueRow[]) {
    this.sent.showList(rows);
  }

  /** The list is asked for now. */
  listStarts() {
    this.sent.listStarts();
  }

  /** The request for the messages that need a look has just left. */
  reviewsLeave() {
    this.sent.reviewsLeave();
  }

  /** The server wants no question before this time. */
  hold(until: number) {
    this.sent.hold(until);
  }

  /** The commands whose message needs a look by the owner. Gives whether to read them again. */
  showReviews(commandIds: readonly string[]) {
    return this.sent.showReviews(commandIds);
  }

  /** A press has ended. What waits now is in the list, and only the rest has to be asked for. */
  private pressEnded() {
    this.sent.askAfterWait();
    if (this.list) this.list.refresh();
    else this.sent.follow();
  }
}
