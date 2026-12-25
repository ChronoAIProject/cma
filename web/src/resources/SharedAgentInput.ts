import type { SetStateAction } from 'react';
import {
  IdentityChangedError,
  isIdentityChanged,
  messageDraft,
  MessageTooLongError,
  noInput,
  NOTHING_REPEATED,
  RECORD_UNREADABLE,
  tooLongText,
  whyNotSent,
  type AgentMessages,
  type ConversationState,
  type DraftAttachment,
  type Input,
} from '../agent';
import type { Preparation } from '../agent/usePreparedPress';
import { openSharedAgentMessages, type SharedAgentPage } from './openSharedAgentMessages';

interface Box {
  readonly content: string;
  readonly attachments: readonly DraftAttachment[];
}

export interface SharedAgentInputSnapshot {
  readonly box: Box;
  readonly messages: Input;
  /** Why the last press did nothing. The text is still in the box then. */
  readonly error?: string;
  /** Another account answered. The page has emptied the box then, not the person. */
  readonly foreign?: boolean;
}

const emptyBox: Box = { content: '', attachments: [] };
export const isEmpty = ({ content, attachments }: Box) =>
  content.trim() === '' && !attachments.length;

/**
 * The message box of a shared Agent and the messages that left it. The box is in memory only. The
 * messages are in the tab's record, so a page load shows them again.
 */
export class SharedAgentInput {
  private held: SharedAgentInputSnapshot = { box: emptyBox, messages: noInput };
  private sent?: AgentMessages;
  private opening?: { readonly result: Promise<AgentMessages>; readonly cancel: () => void };
  private facts: {
    readonly visible: boolean;
    readonly mayWrite?: boolean;
    readonly mayAttach?: boolean;
    readonly conversation?: ConversationState;
  } = { visible: false };
  private readonly listeners = new Set<() => void>();

  constructor(
    readonly viewer: Pick<SharedAgentPage, 'web' | 'client' | 'agentId' | 'viewerId'>,
    private access: Pick<SharedAgentPage, 'requireAccess' | 'onAccessDoubt'>,
  ) {}

  readonly snapshot = () => this.held;

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** What the page knows now. */
  update(facts: SharedAgentInput['facts'], access: SharedAgentInput['access']) {
    this.access = access;
    this.facts = facts;
    if (this.sent) this.report(this.sent);
  }

  /** Shows the messages that an earlier page left. If this fails, the next press tries again. */
  connect() {
    this.open().catch(() => undefined);
  }

  close() {
    this.opening?.cancel();
    this.opening = undefined;
    this.sent?.close();
    this.sent = undefined;
  }

  readonly setContent = (value: SetStateAction<string>) => {
    const { box } = this.held;
    this.changeBox({ ...box, content: typeof value === 'function' ? value(box.content) : value });
  };

  readonly setAttachments = (value: SetStateAction<readonly DraftAttachment[]>) => {
    const { box } = this.held;
    const attachments = typeof value === 'function' ? value(box.attachments) : value;
    this.changeBox({ ...box, attachments });
  };

  readonly setMessage = (change: (box: Box) => Box) => this.changeBox(change(this.held.box));

  /** Begins a press. Gives what has to happen before `send`, which is nothing once this is open. */
  readonly begin = (): readonly Preparation[] => {
    this.publish({ error: undefined, foreign: undefined });
    return this.sent ? [] : [this.opened];
  };

  /** If it fails, the page says why, unless the press has ended before that. */
  private readonly opened: Preparation = async (ended) => {
    try {
      await this.open();
      return true;
    } catch (error) {
      if (!ended.aborted) this.sayWhy(error);
      return false;
    }
  };

  /**
   * Tells whether the message was taken. `saved` is called when it is safe in the tab's record and
   * can leave the box. Nothing here may wait: the text could change in the box meanwhile.
   */
  readonly send = (text: string, saved: () => void): boolean => {
    try {
      if (!this.sent?.send(text)) return false;
      saved();
      return true;
    } catch (error) {
      this.sayWhy(error);
      return false;
    }
  };

  /** The text is too long, or the account or the record of the tab is out of reach. */
  private sayWhy(error: unknown) {
    this.publish({ error: this.reason(error) ?? whyNotSent(error) });
  }

  readonly act: AgentMessages['act'] = (id, action) =>
    this.press(
      async () => this.sent?.act(id, action),
      () => NOTHING_REPEATED,
    );

  /** It fails if the account or the record of the tab is out of reach. */
  private async press(start: () => Promise<void>, failed: (error: unknown) => string) {
    this.publish({ error: undefined });
    try {
      await start();
    } catch (error) {
      this.publish({ error: this.reason(error) ?? failed(error) });
    }
  }

  private reason(error: unknown) {
    if (isIdentityChanged(error)) return new IdentityChangedError().message;
    if (error instanceof MessageTooLongError) return tooLongText(this.facts.mayAttach === true);
    return undefined;
  }

  private open() {
    if (this.opening) return this.opening.result;
    const request = new AbortController();
    const result = openSharedAgentMessages(
      {
        ...this.viewer,
        requireAccess: () => this.access.requireAccess(),
        onAccessDoubt: () => this.access.onAccessDoubt(),
        restore: this.restore,
        onRecordUnreadable: () => this.publish({ error: RECORD_UNREADABLE }),
      },
      request.signal,
    ).then((messages) => {
      if (request.signal.aborted) messages.close();
      request.signal.throwIfAborted();
      this.sent = messages;
      const show = () => {
        this.publish({ messages: messages.store.state() });
        if (messages.store.isForeign) this.leaveNothing();
      };
      messages.store.subscribe(show);
      // A text that was back in the box before a page load is not there any more.
      if (isEmpty(this.held.box)) messages.store.report({ type: 'emptied' });
      this.report(messages);
      show();
      return messages;
    });
    const opening = { result, cancel: () => request.abort() };
    this.opening = opening;
    result.catch((error: unknown) => {
      if (this.opening !== opening) return;
      this.opening = undefined;
      if (isIdentityChanged(error)) this.leaveNothing();
    });
    return result;
  }

  /** Another account answers now, so no text of this person stays on the screen. */
  private leaveNothing() {
    this.publish({ box: emptyBox, error: new IdentityChangedError().message, foreign: true });
  }

  private report(messages: AgentMessages) {
    const { visible, mayWrite, conversation } = this.facts;
    messages.block(mayWrite ? undefined : mayWrite === false ? 'read-only' : 'checking-access');
    if (conversation) messages.showConversation(conversation);
    messages.permit(visible);
  }

  private readonly restore = (text: string) => {
    if (!isEmpty(this.held.box)) return false;
    this.changeBox(messageDraft(text));
    return true;
  };

  private changeBox(box: Box) {
    this.publish({ box });
    if (isEmpty(box)) this.sent?.store.report({ type: 'emptied' });
  }

  private publish(change: Partial<SharedAgentInputSnapshot>) {
    this.held = { ...this.held, ...change };
    for (const listener of [...this.listeners]) listener();
  }
}
