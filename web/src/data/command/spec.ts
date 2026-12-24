import type { CmaWebClient } from '../../api/client';

/** One attempt. The key stays the same for as long as it is unknown what became of the command. */
export interface Attempt {
  readonly key: string;
  /** Aborts when the account that gave the command is no longer the current one. */
  readonly signal: AbortSignal;
}

/**
 * How a person finds out what became of a command whose answer got lost.
 *
 * - `lookup` reads the result and never sends the command. Prefer it wherever the public
 *   interface can show the result.
 * - `repeat` sends the same request with the same key. Use it only if the server honours the key
 *   for this request, so that a repeat cannot do the work twice.
 */
export type Settlement<Input, T> =
  | {
      readonly by: 'lookup';
      /**
       * Returns undefined if there is no result yet. `since` is the time of the command, so that
       * an older resource with the same name is not taken for the result.
       */
      readonly find: (
        client: CmaWebClient,
        target: string,
        input: Input,
        options: { readonly since: number; readonly signal: AbortSignal },
      ) => Promise<T | undefined>;
    }
  | { readonly by: 'repeat' };

export interface CommandSpec<Input, T> {
  readonly name: `${string}.${string}`;
  /** What the command is about, for the name of its button. */
  readonly subject: string;
  /** Completes the sentence "It is not clear whether …". */
  readonly outcome: string;
  /** `target` is the id of the resource that the command acts on. */
  readonly send: (
    client: CmaWebClient,
    target: string,
    input: Input,
    attempt: Attempt,
  ) => Promise<T>;
  readonly settle: Settlement<Input, T>;
  /** What to tell a person for the refusal codes of this endpoint. */
  readonly refusals: Readonly<Record<string, string>>;
  /**
   * The server stores its answer for the key even if it is an error, and repeats it. Then a lookup
   * without a result proves that nothing happened, and only a new key can bring a better answer.
   * This is true of the commands that pass through `rest/idempotency.rs` on the server.
   */
  readonly keepsErrors?: true;
  /** The command starts paid work, so it is not sent while the account may not spend. */
  readonly spends?: true;
}

/** Declares what is special about one command. `useCommand` supplies everything else. */
export function defineCommand<Input, T>(spec: CommandSpec<Input, T>) {
  return spec;
}
