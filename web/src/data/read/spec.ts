import type { CmaWebClient } from '../../api/client';

/** The one resource a read is about. */
export interface About {
  readonly bot: string;
}

/** Inputs are part of the cache key, so they may hold only what JSON can tell apart. */
export type ReadInput =
  | string
  | number
  | boolean
  | null
  | undefined
  | readonly ReadInput[]
  | { readonly [name: string]: ReadInput };

export interface ReadSpec<Input extends ReadInput, T> {
  /** Identifies the read in the query devtools. */
  readonly name: `${string}.${string}`;
  readonly read: (client: CmaWebClient, input: Input, signal: AbortSignal) => Promise<T>;
  /** Milliseconds for which an answer is recent enough to act on. */
  readonly freshFor: number;
  /** Milliseconds until the next automatic read. The value is missing after a refusal or failure. */
  readonly every?: (value: T | undefined) => number | false;
  /** Set this only if a refusal of the read means that the resource itself is refused. */
  readonly about?: (input: Input) => About;
  /** A list without a resource that another read found to be refused. */
  readonly without?: (value: T, refused: About) => T;
  /** Report the first failure instead of retrying it. */
  readonly retry?: false;
}

/** Declares what is special about one endpoint. `useRead` supplies everything else. */
export function defineRead<Input extends ReadInput, T>(spec: ReadSpec<Input, T>) {
  return spec;
}
