import { CmaError, raceWithAbortSignal } from '@cma/client';
import type { CmaWebClient } from '../api/client';

export const createAccountMessages = {
  account: 'Your CMA account may have changed.',
  'account-unconfirmed': 'Could not confirm your CMA account. Try again.',
};

export type CreateAccountFailureKind = keyof typeof createAccountMessages;

/** The check comes before the request, so nothing was sent. */
export class CreateAccountError extends CmaError {
  constructor(readonly kind: CreateAccountFailureKind) {
    super(
      kind === 'account' ? 'AccountChanged' : 'AccountUnconfirmed',
      createAccountMessages[kind],
    );
  }
}

export async function checkCreateAccount(
  read: CmaWebClient['readCreateAccount'],
  owner: string | undefined,
  signal?: AbortSignal,
) {
  signal?.throwIfAborted();
  if (!owner) throw new CreateAccountError('account');
  if (!read) throw new CreateAccountError('account-unconfirmed');
  const timeout = AbortSignal.timeout(3000);
  const deadline = signal ? AbortSignal.any([signal, timeout]) : timeout;
  let account: string | undefined;
  try {
    account = await raceWithAbortSignal(deadline, () => read(deadline));
  } catch {
    signal?.throwIfAborted();
    throw new CreateAccountError('account-unconfirmed');
  }
  signal?.throwIfAborted();
  if (deadline.aborted) throw new CreateAccountError('account-unconfirmed');
  if (account !== owner) throw new CreateAccountError('account');
}
