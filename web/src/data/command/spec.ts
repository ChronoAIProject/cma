import type { CmaWebClient } from '../../api/client';

/** One attempt. The key stays the same for as long as it is unknown what became of the command. */
export interface Attempt {
  readonly key: string;
  /** Aborts when the account that gave the command is no longer the current one. */
  readonly signal: AbortSignal;
}

/** A command that was given and has no known result. */
export interface Kept<Input> {
  readonly input: Input;
  readonly key: string;
  readonly sentAt: number;
}

/**
 * Keeps a command without a known result over a reload of the page. Use it if nothing else would
 * show that the command was given, such as the creation of a resource that has no page yet.
 */
export interface Keep<Input, T> {
  readonly read: (target: string) => Kept<Input> | undefined;
  /** Throws if the browser cannot store the command. Then the command is not sent. */
  readonly write: (target: string, sent: Kept<Input>) => void;
  /**
   * The question is answered. `value` is missing after a refusal. The page may be gone, so this
   * records what the page needs when it opens again.
   */
  readonly settle: (target: string, sent: Kept<Input>, value?: T) => void;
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
  readonly keep?: Keep<Input, T>;
  /**
   * The key that the input already has, such as the revision of a saved draft. A copy of the page
   * that sends the same draft then cannot do the work a second time.
   */
  readonly key?: (input: Input) => string | undefined;
  /** The command starts paid work, so it is not sent while the account may not spend. */
  readonly spends?: true;
}

/** Declares what is special about one command. `useCommand` supplies everything else. */
export function defineCommand<Input, T>(spec: CommandSpec<Input, T>) {
  return spec;
}
