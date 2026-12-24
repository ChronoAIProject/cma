import { readKey, specKey, useReadAccount, type Answer } from './cache';
import type { ReadInput, ReadSpec } from './spec';

/**
 * How a command updates what the page has read. Both functions discard answers that
 * are already on their way, because those can describe the state before the command.
 * They do nothing once the account may no longer read.
 */
export function useReadCache() {
  const account = useReadAccount();
  const { authority, cache } = account;
  return {
    /** Show what the command returned. It is not fresh until the read that follows confirms it. */
    accept<Input extends ReadInput, T>(spec: ReadSpec<Input, T>, input: Input, value: T) {
      const queryKey = readKey(account, spec, input);
      if (!authority.canRead() || !cache.getQueryState(queryKey)) return;
      cache.setQueryData<Answer<T>>(queryKey, (answer) =>
        answer && 'refused' in answer ? answer : { value },
      );
      // Because there is a value now, this also cancels a read that is on its way.
      void cache.invalidateQueries({ queryKey, exact: true });
    },
    /** Read again for every input of the spec: now if it is on the page, otherwise when it opens. */
    refresh<Input extends ReadInput, T>(spec: ReadSpec<Input, T>) {
      if (!authority.canRead()) return;
      const queryKey = specKey(account, spec);
      // Invalidating alone would let a first read that is on its way finish.
      void cache.cancelQueries({ queryKey });
      void cache.invalidateQueries({ queryKey });
    },
  };
}
