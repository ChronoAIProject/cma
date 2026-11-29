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
  private readonly fastFor = new WeakMap<AgentTransportJournal, string>();
  private readonly completedFor = new WeakMap<AgentTransportJournal, string>();
  private pending?: StopReceipt;
  private listener?: () => void;

  constructor(readonly isCurrent: (receipt: StopReceipt) => boolean) {}

  reserveFast(receipt: StopReceipt, now: number) {
    if (this.fastFor.get(receipt.journal) === receipt.commandId || !this.isCurrent(receipt)) return;
    this.fastFor.set(receipt.journal, receipt.commandId);
    return backgrounded() ? undefined : now + 3000;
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
