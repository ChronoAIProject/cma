import type { CmaWebClient } from '../../api/client';
import type { EndpointCodes } from './commandAnswer';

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

/** Whose record it is, and about what. Another account must not read it. */
export interface Owner {
  readonly account: string;
  readonly target: string;
}

/**
 * Keeps a command without a known result over a reload of the page. Use it if nothing else would
 * show that the command was given, such as the creation of a resource that has no page yet.
 * `useCommand` calls `settle` and `forget` only while the record still has the key of the command,
 * because another tab may have replaced it with a command of its own.
 */
export interface Keep<Input, T> {
  /** Throws if there is a record that cannot be read, because a command may stand behind it. */
  readonly read: (owner: Owner) => Kept<Input> | undefined;
  /** Throws if the browser cannot store the command. Then the command is not sent. */
  readonly write: (owner: Owner, sent: Kept<Input>) => void;
  /**
   * The question is answered. `value` is missing after a refusal. The page may be gone, so this
   * records what the page needs when it opens again.
   */
  readonly settle: (owner: Owner, sent: Kept<Input>, value?: T) => void;
  /** A person starts again. This removes the record, also one that `read` cannot read. */
  readonly forget: (owner: Owner) => void;
}

/** Reads what became of a command. It never sends the command. */
interface Lookup<Input, T> {
  readonly by: 'lookup';
  /**
   * Returns undefined if there is no result yet. A command that has no value, such as a deletion,
   * confirms its result with `{ value: undefined }`. `since` is the time of the command, so that
   * an older resource with the same name is not taken for the result.
   *
   * Let a 404 or 403 pass. It does not confirm a deletion, because the server gives the same answer
   * to a person who has lost the access. Read a state that says so. If there is none, look in a list
   * that this person can still read. Without either, nobody can tell, and the page then says so.
   */
  readonly find: (
    client: CmaWebClient,
    target: string,
    input: Input,
    options: { readonly since: number; readonly signal: AbortSignal },
  ) => Promise<{ readonly value: T } | undefined>;
}

/**
 * How long the server knows the key, and how a person finds out what became of a command whose
 * answer got lost. Read the first in the code of the endpoint.
 *
 * - `24 hours`: the command passes through `rest/idempotency.rs`. The server stores every answer
 *   for the key, also a refusal and an error, repeats it, and then forgets it. Only a lookup can
 *   tell what an error left behind.
 * - `forever`: the server finds the first command by its key for as long as the resource exists.
 * - `never`: the server ignores the key, so the same request again would be a second command. The
 *   page never offers that.
 *
 * `lookup` reads the result. Prefer it wherever the public interface can show the result. `repeat`
 * sends the same request with the same key.
 */
type Settlement<Input, T> =
  | {
      readonly keyLasts: '24 hours' | 'never';
      readonly settle: Lookup<Input, T>;
      /** After a refusal, a fixed key would only bring the stored refusal back. */
      readonly key?: undefined;
    }
  | {
      readonly keyLasts: 'forever';
      readonly settle: Lookup<Input, T> | { readonly by: 'repeat' };
      /**
       * The key that the input already has, such as the revision of a saved draft. A copy of the
       * page that sends the same draft then cannot do the work a second time. After "Start again"
       * the next command gets a key of its own.
       */
      readonly key?: (input: Input) => string | undefined;
    };

/** `Only` is true if the result exists nowhere else. See `onlyCopy`. */
export type CommandSpec<Input, T, Only extends true | undefined = undefined> = {
  readonly name: `${string}.${string}`;
  /** What the command is about, for the name of its button. */
  readonly subject: string;
  /** Completes the sentence "It is not clear whether …". */
  readonly outcome: string;
  /** Where a person can see it if CMA cannot tell. Completes the sentence "Look at …". */
  readonly shownIn: string;
  /** `target` is the id of the resource that the command acts on. */
  readonly send: (
    client: CmaWebClient,
    target: string,
    input: Input,
    attempt: Attempt,
  ) => Promise<T>;
  /** What the refusal codes of this endpoint prove. */
  readonly codes: EndpointCodes;
  /** What to tell a person for the refusal codes of this endpoint. */
  readonly refusals: Readonly<Record<string, string>>;
  readonly keep?: Keep<Input, T>;
  /** The command starts paid work, so it is not sent while the account may not spend. */
  readonly spends?: true;
  /**
   * Nobody can read the value again, because it contains, for example, a secret that the browser
   * made. Every component then has to say in `onLate` how it shows a value that comes late.
   */
  readonly onlyCopy?: Only;
} & Settlement<Input, T>;

/** Declares what is special about one command. `useCommand` supplies everything else. */
export function defineCommand<Input, T, Only extends true | undefined = undefined>(
  spec: CommandSpec<Input, T, Only>,
): CommandSpec<Input, T, Only> {
  return spec;
}
