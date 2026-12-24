import { retrySentence } from '../../vocabulary/limits';
import type { StopRefusal } from '../live/stop';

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
  /** The saved request was replaced, or there is none any more. Nothing is left to do. */
  | { readonly kind: 'over' }
  /** The server would not stop this reply. Nothing was sent, and nothing stays saved. */
  | { readonly kind: 'refused'; readonly reason: StopRefusal }
  /** The server is busy. Nothing may be sent before `retryAt`. */
  | { readonly kind: 'waiting'; readonly retryAt: number }
  /** No acceptance is known. The request stays saved for the next press. */
  | { readonly kind: 'unconfirmed' };

/** For a place that has no Stop panel of its own. */
export function stopUnconfirmedNotice(retryAt: number | undefined): string {
  return retryAt !== undefined && retryAt > Date.now()
    ? `The server is busy, so the reply was not stopped. ${retrySentence(retryAt)}`
    : 'We couldn’t confirm the reply stopped. Please try again.';
}
