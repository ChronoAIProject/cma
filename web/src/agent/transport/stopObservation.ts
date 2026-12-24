import type { AgentTransportJournal } from './journal';

export interface StopReceipt {
  readonly journal: AgentTransportJournal;
  readonly commandId: string;
  readonly responseId: string;
  readonly turnSequence: number;
}

export function backgrounded() {
  return document.hidden || document.visibilityState === 'hidden';
}

/** Reports each accepted or ended Stop of the running response once. */
export class StopObservation {
  private readonly admittedFor = new WeakMap<AgentTransportJournal, string>();
  private readonly completedFor = new WeakMap<AgentTransportJournal, string>();

  /** `wake`: the stream has news about it, so a lost stream should not wait. */
  constructor(
    readonly isCurrent: (receipt: StopReceipt) => boolean,
    private readonly wake: (ended: boolean) => void,
  ) {}

  admitted(receipt: StopReceipt) {
    if (this.admittedFor.get(receipt.journal) === receipt.commandId || !this.isCurrent(receipt))
      return;
    this.admittedFor.set(receipt.journal, receipt.commandId);
    if (backgrounded()) return;
    this.wake(false);
    return true;
  }

  completed(receipt: StopReceipt) {
    if (this.completedFor.get(receipt.journal) === receipt.commandId || !this.isCurrent(receipt))
      return;
    this.completedFor.set(receipt.journal, receipt.commandId);
    this.wake(true);
  }
}
