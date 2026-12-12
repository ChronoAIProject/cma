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

/** A single pending hint for the existing replay loop. */
export class StopObservation {
  private readonly admittedFor = new WeakMap<AgentTransportJournal, string>();
  private readonly completedFor = new WeakMap<AgentTransportJournal, string>();
  private pending?: StopReceipt;
  private listener?: () => void;

  constructor(readonly isCurrent: (receipt: StopReceipt) => boolean) {}

  admitted(receipt: StopReceipt) {
    if (this.admittedFor.get(receipt.journal) === receipt.commandId || !this.isCurrent(receipt))
      return;
    this.admittedFor.set(receipt.journal, receipt.commandId);
    if (backgrounded()) return;
    // Admission can wake a sleeping tail. A healthy stream already observes the turn.
    if (this.listener) {
      this.pending = receipt;
      this.listener();
    }
    return true;
  }

  completed(receipt: StopReceipt) {
    if (this.completedFor.get(receipt.journal) === receipt.commandId || !this.isCurrent(receipt))
      return;
    this.completedFor.set(receipt.journal, receipt.commandId);
    this.pending = receipt;
    this.listener?.();
  }

  takeIfCurrent() {
    const pending = this.pending;
    if (!pending || backgrounded()) return undefined;
    this.pending = undefined;
    return this.isCurrent(pending) ? pending : undefined;
  }

  subscribe(listener: () => void) {
    this.listener = listener;
    return () => {
      if (this.listener === listener) this.listener = undefined;
    };
  }
}
