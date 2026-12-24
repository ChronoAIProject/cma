import { retrySentence } from '../../vocabulary/limits';

/** The part of a server receipt that identifies the accepted request. */
export interface AcceptedControl {
  readonly receipt: { readonly command_id: string };
}

/**
 * What one step on a saved Stop learned. Failures are thrown, so a caller never
 * has to read a missing value as success.
 */
export type StopOutcome =
  /** The server has the request. The reply ends later, through its own events. */
  | { readonly kind: 'accepted'; readonly control: AcceptedControl }
  /** The reply already ended, or the saved request was replaced. Nothing is left to stop. */
  | { readonly kind: 'over' }
  /** The server is busy. Nothing may be sent before `retryAt`. */
  | { readonly kind: 'waiting'; readonly retryAt: number }
  /** No acceptance is known. The request stays saved for the next press. */
  | { readonly kind: 'unconfirmed' };

/** A Stop through the older transport is accepted without a receipt. */
export type StopRequestOutcome =
  Exclude<StopOutcome, { kind: 'accepted' }> | { readonly kind: 'accepted' };

/** What a press on a saved Stop does. `check` never submits. */
export type StopAction = 'check' | 'send';

/** The button's label, its wait and the request it makes all come from this value. */
export interface StopStep {
  readonly action: StopAction;
  readonly retryAt?: number;
}

/** Text for an action whose saved Stop has no panel of its own on this page. */
export function stopOutcomeNotice(outcome: StopRequestOutcome): string | undefined {
  switch (outcome.kind) {
    case 'accepted':
    case 'over':
      return undefined;
    case 'waiting':
      return `The server is busy, so the reply was not stopped. ${retrySentence(outcome.retryAt)}`;
    case 'unconfirmed':
      return 'We couldn’t confirm the reply stopped. Please try again.';
    default:
      return outcome satisfies never;
  }
}
