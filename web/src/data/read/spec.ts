import type { CmaWebClient } from '../../api/client';

/**
 * Each kind of resource, with the resources around it. If one of those is refused, the server is
 * asked again about this one, because it can grant them separately: an Agent can be shared without
 * its Sandbox. If a resource around it is not known, `undefined` has to say so.
 */
interface Resources {
  readonly bot: { readonly bot: string };
  readonly document: { readonly document: string };
  readonly sandbox: { readonly sandbox: string };
  readonly workspace: { readonly workspace: string; readonly sandbox: string | undefined };
  readonly agent: {
    readonly agent: string;
    readonly workspace: string | undefined;
    readonly sandbox: string | undefined;
  };
}
export type Resource = Resources[keyof Resources];

/**
 * The only read that can be `about` a resource of each kind: the endpoint that everybody with
 * access to it may call. Whatever fewer people may see is a part of the resource. With two such
 * reads, the refusal of one would hide what the other one still shows.
 */
interface ShownBy {
  readonly bot: 'bot.detail';
  readonly document: 'document.detail';
  readonly sandbox: 'sandbox.detail';
  readonly workspace: 'workspace.detail';
  readonly agent: 'agent.detail';
}
type ShownIn<Name> = {
  [Kind in keyof Resources]: Name extends ShownBy[Kind] ? Resources[Kind] : never;
}[keyof Resources];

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
export interface ShowsResource<Input, Shown = Resource> {
  readonly about: (input: Input) => Shown | undefined;
  readonly partOf?: undefined;
}

type Belonging<Name, Input> = { readonly name: Name } & (
  | ShowsResource<Input, ShownIn<Name>>
  | PartOf<Input>
);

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

interface ReadRules<Input extends ReadInput, T> {
  /** Identifies the read in the query devtools. */
  readonly name: `${string}.${string}`;
  readonly read: (client: CmaWebClient, input: Input, signal: AbortSignal) => Promise<T>;
  /** Milliseconds for which an answer is recent enough to act on. */
  readonly freshFor: number;
  /**
   * Milliseconds until the next automatic read. The value is missing if there is none, and the
   * error if the latest attempt succeeded. While the read is refused, the pauses get longer.
   */
  readonly every?: (value: T | undefined, error: Error | null) => number | false;
  /**
   * The value without the resources that are refused. If the value can never name one,
   * a sentence that says why.
   */
  readonly without?: ((value: T, isRefused: IsRefused) => T) | string;
  /** Report the first failure instead of retrying it. */
  readonly retry?: false;
}

export type ReadSpec<Input extends ReadInput, T> = ReadRules<Input, T> &
  (ShowsResource<Input> | PartOf<Input>);

/**
 * Whether the value is a list, or an object with a list of objects in it. This does not find lists
 * further inside, lists of ids in an object, or records. Such a read has to declare `without` too.
 */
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

/**
 * Only `defineRead` and `definePages` give this. A copy loses it, because every new spec asks the
 * server again.
 */
export declare class Declared {
  private readonly declared: true;
}
export type DeclaredRead<Input extends ReadInput, T> = ReadSpec<Input, T> & Declared;

/** Declares what is special about one endpoint. `useRead` supplies everything else. */
export function defineRead<Name extends string, Input extends ReadInput, T>(
  spec: ReadRules<Input, T> & Belonging<Name, Input> & AnswersForRows<T>,
): DeclaredRead<Input, T> {
  return spec as typeof spec & Declared;
}
