import { changeInput, restoredInput, savedInput, type Input, type InputEvent } from './input';
import type { InputOwner, InputPress } from './inputDelivery';
import type { SavedMessages } from './savedMessages';

/** The input state of one open conversation. The record of the tab has every change of it. */
export class InputStore implements InputOwner {
  private input: Input;
  private open = true;
  private readonly listeners = new Set<() => void>();

  constructor(
    private readonly records: SavedMessages,
    readonly signIn: InputOwner['signIn'],
    readonly restore: InputOwner['restore'],
  ) {
    this.input = restoredInput(records.read());
  }

  readonly state = () => this.input;

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** If the browser cannot save, nothing changes. An unsaved message is never sent. */
  readonly request = (press: InputPress) => {
    const next = this.after(press);
    if (next === this.input) return false;
    this.records.write(savedInput(next));
    this.publish(next);
    return true;
  };

  /** What happened stays true if the browser cannot save it. A reload then asks the server. */
  readonly report = (event: InputEvent) => {
    const next = this.after(event);
    if (next === this.input) return;
    try {
      this.records.write(savedInput(next));
    } catch {
      // The record still names the request, so nothing goes out a second time.
    }
    this.publish(next);
  };

  /** The next page of this tab may own the record now. An answer that is late changes nothing. */
  close() {
    this.open = false;
  }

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
