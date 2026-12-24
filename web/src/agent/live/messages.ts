import type { ConversationState } from '../conversation';
import { textOf, type InputBlock } from './input';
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

/** The messages that this tab sent to one Agent, while its page is open. */
export class AgentMessages {
  private readonly pressed: InputServer;
  private readonly byItself: InputServer;
  private readonly sent: SentMessages;
  private visible = false;

  constructor(
    readonly store: InputStore,
    private readonly forPress: MessageServers,
    forItself: MessageServers,
    readConversation: () => Promise<ConversationState>,
  ) {
    const refresh = async () => this.showConversation(await readConversation());
    this.pressed = { ...forPress.input, refresh };
    this.byItself = { ...forItself.input, refresh };
    this.sent = new SentMessages(store, forItself.questions, (id) => this.check(id));
    this.sent.follow();
  }

  /**
   * The page asks nothing by itself while nobody can see it. Each time somebody can see it again, it
   * looks for every message without an answer, because the last question may have failed.
   */
  permit(visible: boolean) {
    this.sent.permit(visible);
    if (this.visible === visible) return;
    this.visible = visible;
    for (const { id } of this.store.state().messages) this.check(id);
  }

  close() {
    this.visible = false;
    this.store.close();
    this.sent.close();
  }

  /** `saved` is called once the message is in the record of the tab and can leave the box. */
  async send(text: string, saved: () => void) {
    const sending = sendMessage(this.store, this.pressed, {
      id: crypto.randomUUID(),
      text,
      request: { kind: 'message' },
      from: { signIn: this.store.signIn(), after: this.sent.cursor },
      box: true,
    });
    if (!sending) return;
    saved();
    void sending.then(() => this.sent.follow());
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
      this.sent.follow();
    }
  }

  block(blocked: InputBlock | undefined) {
    this.store.report({ type: 'availability', blocked });
  }

  showConversation(conversation: ConversationState) {
    this.sent.showConversation(conversation);
  }

  /** Nobody pressed anything. If the tab cannot save the question, the message stays as it is. */
  private check(id: string) {
    if (!this.visible) return;
    checkMessage(this.store, this.byItself, id).then(
      () => this.sent.follow(),
      () => undefined,
    );
  }
}
