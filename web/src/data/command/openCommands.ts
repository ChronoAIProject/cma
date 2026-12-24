import type { QueryClient } from '@tanstack/react-query';
import { commandRequest } from '../command';
import type { Answer, Sent, Uncertain } from './attempt';

/** A person ended an open question. The message confirms it. */
export interface Restarted {
  readonly state: 'idle';
  readonly message: string;
}

interface Entry {
  readonly open?: Sent<unknown>;
  /** A person asked what became of the open command, and the answer is on its way. */
  readonly working?: true;
  readonly result?: {
    /**
     * The component that asked was gone when the result arrived. So it belongs to nobody, and
     * every component that names the command shows it. It waits if there is none.
     */
    readonly late: boolean;
    /** The components that show it. The result ends with the last of them. */
    readonly shownBy: Set<string>;
    readonly input: unknown;
    readonly answer: Exclude<Answer<unknown>, Uncertain> | Restarted;
    /**
     * A success needs a sentence, because it was in doubt or because it is late. In every other
     * case the page itself shows what changed.
     */
    readonly news: boolean;
  };
}

/**
 * The commands of one page. A command without a known result outlives the dialog that sent it,
 * so that the question stays visible and nobody sends a second command by accident.
 */
class OpenCommands {
  private readonly entries = new Map<string, Entry>();
  private readonly restored = new Set<string>();
  private readonly listeners = new Set<() => void>();
  private account = commandRequest();
  private authority?: () => boolean;
  private readonly held = new Set<() => void>();
  private readonly abandoned = new Set<string>();

  /** Aborts when the account changes. */
  get signal() {
    return this.account.signal;
  }

  /** `QueryIdentityProvider` says here who may act. Without it, a page has no accounts. */
  admit(authority: () => boolean) {
    this.authority = authority;
    if (authority()) this.release();
  }

  /**
   * False while the account is checked, and while nobody is signed in. Ask at the moment of a
   * press, because the check begins before the page shows it.
   */
  readonly mayAct = () => this.authority?.() ?? true;

  /** Waits until the account that is being checked is confirmed, or until it changes. */
  async confirmed(account: AbortSignal) {
    while (!account.aborted && !this.mayAct())
      await new Promise<void>((resolve) => this.held.add(resolve));
  }

  private release() {
    const held = [...this.held];
    this.held.clear();
    for (const resolve of held) resolve();
  }

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /** `restore` runs once for each command. It returns what the browser kept over a reload. */
  readonly get = (id: string, restore?: () => Entry | undefined) => {
    if (restore && !this.restored.has(id)) {
      this.restored.add(id);
      const kept = this.entries.has(id) ? undefined : restore();
      if (kept) this.entries.set(id, kept);
    }
    return this.entries.get(id);
  };

  set(id: string, entry: Entry | undefined) {
    if (entry) this.entries.set(id, entry);
    else this.entries.delete(id);
    for (const listener of [...this.listeners]) listener();
  }

  /** The component shows the late result from now on. */
  show(id: string, by: string) {
    this.entries.get(id)?.result?.shownBy.add(by);
  }

  /** A person has read the result, or changes what was refused. */
  forgetResult(id: string, by: string) {
    if (this.entries.get(id)?.result?.shownBy.has(by)) this.set(id, undefined);
  }

  /**
   * A closed dialog starts afresh when it opens again, unless a question is still open. If it was
   * the last to show the result, no other component has to hear about this.
   */
  leaveResult(id: string, by: string) {
    const shownBy = this.entries.get(id)?.result?.shownBy;
    if (shownBy?.delete(by) && shownBy.size === 0) this.entries.delete(id);
  }

  /** A person started again, so the next command must not get the key of this one. */
  abandon(id: string, key: string) {
    this.abandoned.add(JSON.stringify([id, key]));
  }

  isAbandoned(id: string, key: string) {
    return this.abandoned.has(JSON.stringify([id, key]));
  }

  /**
   * Open questions stay, and so does a success that nobody has seen. Their ids name the account
   * that they belong to. After a refusal nothing happened, so it can go.
   */
  changeAccount() {
    for (const [id, { result }] of [...this.entries])
      if (result?.late && result.answer.state === 'refused') this.entries.delete(id);
    this.account.controller.abort(new DOMException('The account changed.', 'AbortError'));
    this.account = commandRequest();
    this.release();
  }
}

const pages = new WeakMap<QueryClient, OpenCommands>();

export function openCommands(client: QueryClient): OpenCommands {
  let commands = pages.get(client);
  if (!commands) {
    commands = new OpenCommands();
    pages.set(client, commands);
  }
  return commands;
}
