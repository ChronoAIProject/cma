import type { ConversationState } from '../conversation';
import { changeMessage, repeatChange, type ChangeServer } from './changeDelivery';
import { textOf, type InputBlock, type MessageRequest, type QueueRow } from './input';
import {
  checkMessage,
  continueMessage,
  sendMessage,
  type InputServer,
  type StatusServer,
} from './inputDelivery';
import type { MessageAction } from './InputMessages';
import type { InputStore } from './InputStore';
import { SentMessages } from './sentMessages';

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
      list !== undefined,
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
   */
  send(text: string, request: MessageRequest = { kind: 'message' }): boolean {
    const sending = sendMessage(this.store, this.pressed, {
      id: crypto.randomUUID(),
      text,
      request,
      from: { signIn: this.store.signIn(), after: this.sent.cursor },
      // A suggested answer is pressed, not written.
      box: request.kind !== 'answer',
    });
    void sending?.then(() => this.accepted());
    return sending !== undefined;
  }

  /** The same for a message that waits. Without a text it is removed. */
  change(commandId: string, text?: string): boolean {
    if (!this.list) return false;
    const key = crypto.randomUUID();
    const changing = changeMessage(this.store, this.list.server, { key, commandId, text });
    void changing?.then(() => this.accepted());
    return changing !== undefined;
  }

  /** Ends with the answer. */
  async repeatChange(key: string) {
    if (!this.list) return;
    await repeatChange(this.store, this.list.server, key);
    this.accepted();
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
      if (this.forPress.questions) await this.sent.ask(this.forPress.questions);
    } else {
      await continueMessage(this.store, this.pressed, id);
      this.accepted();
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

  /** The commands whose message needs a look by the owner. */
  showReviews(commandIds: readonly string[]) {
    for (const commandId of commandIds)
      this.store.report({ type: 'observed', commandId, notice: 'review' });
  }

  /** What waits now is in the list, and only the rest has to be asked for. */
  private accepted() {
    if (this.list) this.list.refresh();
    else this.sent.follow();
  }
}
