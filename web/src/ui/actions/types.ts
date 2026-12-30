import type { ComponentProps } from 'react';
import type { Button } from '../Button';

export type ActionOutcome =
  | { readonly kind: 'succeeded'; readonly message: string }
  | { readonly kind: 'rejected'; readonly message: string }
  | { readonly kind: 'unknown'; readonly message: string };

export type ActionAvailability =
  { readonly allowed: true } | { readonly allowed: false; readonly reasonId: string };

export type ActionState =
  | { readonly phase: 'idle' }
  | { readonly phase: 'pending'; readonly operation: 'execute' | 'reconcile' }
  | { readonly phase: 'settled'; readonly outcome: ActionOutcome };

export interface AsyncActionOptions {
  readonly execute: () => Promise<ActionOutcome>;
  readonly reconcile?: () => Promise<ActionOutcome>;
  readonly availability: ActionAvailability;
  readonly pendingLabel: string;
  readonly unknownMessage: string;
  readonly reportUnexpectedError: (error: unknown) => void;
}

export interface AsyncActionHandle {
  readonly state: ActionState;
  readonly eventKey: string;
  readonly busy: boolean;
  readonly availability: ActionAvailability;
  readonly pendingLabel: string;
  readonly canRun: boolean;
  readonly canReconcile: boolean;
  readonly run: () => Promise<void>;
  readonly reconcile: () => Promise<void>;
}

export type ActionButtonProps = Omit<
  ComponentProps<typeof Button>,
  'onClick' | 'disabled' | 'held' | 'aria-disabled' | 'aria-busy' | 'type'
> & {
  readonly action: AsyncActionHandle;
  readonly operation?: 'execute' | 'reconcile';
  readonly showPendingLabel?: boolean;
};
