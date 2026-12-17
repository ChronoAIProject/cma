import { vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';

export function deferCreateAccount() {
  const answer = deferred<string>();
  const deadline = new AbortController();
  const original = AbortSignal.timeout.bind(AbortSignal);
  const timeout = vi
    .spyOn(AbortSignal, 'timeout')
    .mockImplementation((milliseconds) =>
      milliseconds === 3000 ? deadline.signal : original(milliseconds),
    );
  return {
    result: answer.promise,
    expire: () => deadline.abort(),
    resolve: (owner: string) => {
      answer.resolve(owner);
      timeout.mockRestore();
    },
  };
}
