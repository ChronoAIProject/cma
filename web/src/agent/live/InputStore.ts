import { IdentityChangedError, isIdentityChanged } from '../transport/identity';
import {
  changeInput,
  noInput,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
} from './input';
import type { InputOwner, InputPress } from './inputDelivery';
import type { SavedMessages } from './savedMessages';

/** A press needs the record. The browser's own words are not for a person. */
export class NotSavedError extends Error {
  constructor(cause: unknown) {
    super('Nothing was sent, because this browser can’t save it.', { cause });
    this.name = 'NotSavedError';
  }
}

/** The input state of one open conversation. The record of the tab has every change of it. */
export class InputStore implements InputOwner {
  private input: Input;
  private open = true;
  private otherAccount = false;
  private readonly listeners = new Set<() => void>();

  constructor(
    private readonly records: SavedMessages,
    readonly signIn: InputOwner['signIn'],
    readonly restore: InputOwner['restore'],
    /** The browser could not save what has just happened. */
    private readonly unsaved: () => void = () => {},
  ) {
    this.input = restoredInput(records.read());
  }

  readonly state = () => this.input;

  /** Another account has answered. From then on nothing is shown or taken here. */
  get isForeign() {
    return this.otherAccount;
  }

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /**
   * If the browser cannot save, nothing changes. An unsaved message is never sent. A question that
   * the page asks by itself sends nothing, so it needs no record.
   */
  readonly request = (press: InputPress) => {
    if (this.otherAccount) throw new IdentityChangedError();
    const next = this.after(press);
    if (next === this.input) return false;
    try {
      this.records.write(savedInput(next));
    } catch (error) {
      if (isIdentityChanged(error)) this.accountChanged();
      if (this.otherAccount) throw error;
      if (press.type !== 'asked' || !press.automatic) throw new NotSavedError(error);
    }
    this.publish(next);
    return true;
  };

  /** What happened stays true if the browser cannot save it. A reload then asks the server. */
  readonly report = (event: InputEvent) => {
    const next = this.after(event);
    if (next === this.input) return;
    try {
      this.records.write(savedInput(next));
    } catch (error) {
      if (isIdentityChanged(error)) return this.accountChanged();
      // The record still names the request, so nothing goes out a second time.
      this.unsaved();
    }
    this.publish(next);
  };

  /** The next page of this tab may own the record now. An answer that is late changes nothing. */
  close() {
    this.open = false;
  }

  readonly accountChanged = () => {
    this.otherAccount = true;
    this.close();
    this.publish(noInput);
  };

  private after(event: InputEvent) {
    return this.open ? changeInput(this.input, event, Date.now()) : this.input;
  }

  private publish(next: Input) {
    this.input = next;
    for (const listener of [...this.listeners])
      try {
        listener();
      } catch (error) {
        console.error('A listener of the messages failed.', error);
      }
  }
}
