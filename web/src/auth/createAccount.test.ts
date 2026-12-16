import { afterEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { checkCreateAccount } from './createAccount';

afterEach(() => vi.restoreAllMocks());

it.each(['deadline', 'cancellation'] as const)(
  'rejects a matching answer delivered after %s',
  async (stop) => {
    const deadline = new AbortController();
    const cancellation = new AbortController();
    const timeout = vi.spyOn(AbortSignal, 'timeout').mockReturnValue(deadline.signal);
    const lateAccount = deferred<string>();
    const read = vi.fn(() => lateAccount.promise);
    const check = checkCreateAccount(read, 'owner', cancellation.signal);
    await Promise.resolve();
    expect(timeout).toHaveBeenCalledExactlyOnceWith(3000);
    expect(read).toHaveBeenCalledOnce();
    const stopped =
      stop === 'deadline'
        ? expect(check).rejects.toMatchObject({
            kind: 'account-unconfirmed',
            message: 'Could not confirm your CMA account. Try again.',
          })
        : expect(check).rejects.toMatchObject({ name: 'AbortError' });
    if (stop === 'deadline') deadline.abort();
    else cancellation.abort();
    await stopped;
    lateAccount.resolve('owner');
    await expect(check).rejects.toThrow();
  },
);
