import { raceWithAbortSignal } from '@cma/client';
import type { CmaWebClient } from '../api/client';

export const createAccountMessage = 'Your CMA account may have changed.';

export class CreateAccountError extends Error {
  constructor() {
    super(createAccountMessage);
  }
}

export async function checkCreateAccount(
  read: CmaWebClient['readCreateAccount'],
  owner: string | undefined,
  signal?: AbortSignal,
) {
  signal?.throwIfAborted();
  if (!read || !owner) throw new CreateAccountError();
  const timeout = AbortSignal.timeout(3000);
  const deadline = signal ? AbortSignal.any([signal, timeout]) : timeout;
  const account = await raceWithAbortSignal(deadline, () => read(deadline)).catch(() => undefined);
  signal?.throwIfAborted();
  if (deadline.aborted || account !== owner) throw new CreateAccountError();
}
