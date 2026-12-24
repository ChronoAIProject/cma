import type { CmaWebClient } from '../../api/client';

/**
 * One resource, and the resources around it. If one of those is refused, the server is asked again
 * about this one, because it can grant them separately: an Agent can be shared without its Sandbox.
 * If a resource around it is not known, `undefined` has to say so.
 */
export type Resource =
  | { readonly bot: string }
  | { readonly document: string }
  | { readonly sandbox: string }
  | { readonly workspace: string; readonly sandbox: string | undefined }
  | {
      readonly agent: string;
      readonly workspace: string | undefined;
      readonly sandbox: string | undefined;
    };

/** The value is only a part of a resource, so its refusal concerns nothing but this read. */
export interface PartOf<Input> {
  /** The value disappears when the resource is refused. If it belongs to none, a sentence says why. */
  readonly partOf: ((input: Input) => Resource | undefined) | string;
  readonly about?: undefined;
}

/**
 * The read shows the resource itself. Its refusal also hides the parts of the resource and takes
 * it out of lists.
 * An input that must not count for others, such as a share link, returns `undefined`.
 */
export interface ShowsResource<Input> {
  readonly about: (input: Input) => Resource | undefined;
  readonly partOf?: undefined;
}

/** Whether the resource was refused and not found again since then. */
export type IsRefused = (resource: Resource) => boolean;

/** Inputs are part of the cache key, so they may hold only what JSON can tell apart. */
export type ReadInput =
  | string
  | number
  | boolean
  | null
  | readonly ReadInput[]
  | { readonly [name: string]: ReadInput | undefined };

/** The input of a read that has nothing to ask for yet. */
export const skip = Symbol('skip');
export type Skip = typeof skip;

/**
 * How long an answer is recent enough to act on. Milliseconds, or as long as a page shows
 * it: then only opening the read, the user or a command asks again.
 */
export type FreshFor = number | 'while open';

/** For a value that says what the account may see or do. */
export interface Expiry<T> {
  /** Milliseconds after its request began. */
  readonly after: number;
  /** The server can state an earlier time in its answer. */
  readonly at?: (value: T) => string | null | undefined;
}

interface ReadRules<Input extends ReadInput, T> {
  /** Identifies the read in the query devtools. */
  readonly name: `${string}.${string}`;
  readonly read: (client: CmaWebClient, input: Input, signal: AbortSignal) => Promise<T>;
  readonly freshFor: FreshFor;
  /**
   * Milliseconds until the next automatic read. The value is missing if there never was one,
   * and the error if the latest attempt succeeded. A refused read is not polled.
   */
  readonly every?: (value: T | undefined, error: Error | null) => number | false;
  /** Set to false to not read again when the user returns to the tab or the connection returns. */
  readonly onReturn?: false;
  /**
   * The value without the resources that are refused. If the value can never name one,
   * a sentence that says why.
   */
  readonly without?: ((value: T, isRefused: IsRefused) => T) | string;
  /** Hide the value unless the server confirms it in time, and forget it when its page closes. */
  readonly expires?: Expiry<T>;
  /** Report the first failure instead of retrying it. */
  readonly retry?: false;
}

export type ReadSpec<Input extends ReadInput, T> = ReadRules<Input, T> &
  (ShowsResource<Input> | PartOf<Input>);

type HasRows<T> = T extends readonly unknown[]
  ? true
  : T extends object
    ? T[keyof T] extends infer Property
      ? Property extends readonly object[]
        ? true
        : never
      : never
    : never;

/** Rows can name a resource that this account may no longer see, so a list has to answer for them. */
type AnswersForRows<T> = true extends HasRows<T> ? { readonly without: unknown } : unknown;

/** Declares what is special about one endpoint. `useRead` supplies everything else. */
export function defineRead<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T> & AnswersForRows<T>,
): ReadSpec<Input, T> & AnswersForRows<T> {
  return spec;
}
