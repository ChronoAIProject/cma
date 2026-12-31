import { useMemo } from 'react';
import { inputKey, specKey, useReadAccount, type Named } from './account';
import { now } from './clock';
import type { Answer } from './request';
import type { Declared, DeclaredRead, ReadInput } from './spec';

/**
 * How a command updates what the page has read. Both functions discard answers that
 * are already on their way, because those can describe the state before the command.
 *
 * A command can end after the sign-in was checked again, so they do not depend on the
 * session. They only reach what the account that started the command has read.
 */
export function useReadCache() {
  const { cache, key } = useReadAccount();
  return useMemo(
    () => ({
      /** Show what the command returned. It is not fresh until the read that follows confirms it. */
      accept<Input extends ReadInput, T>(spec: DeclaredRead<Input, T>, input: Input, value: T) {
        const read = { queryKey: inputKey(key, spec, input) };
        const at = now();
        cache.setQueriesData<Answer<T>>(read, { value, at, arrived: at });
        // Because there is a value now, this also cancels a read that is on its way.
        void cache.invalidateQueries(read);
      },
      /** Read again for every input of the spec: now if it is on the page, otherwise when it opens. */
      refresh(spec: Named & Declared) {
        const reads = { queryKey: specKey(key, spec) };
        // Invalidating alone would let a first read that is on its way finish.
        void cache.cancelQueries(reads);
        void cache.invalidateQueries(reads);
      },
    }),
    [cache, key],
  );
}
