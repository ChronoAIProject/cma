import { ApiError } from '@cma/client';
import { hashKey, infiniteQueryOptions, skipToken } from '@tanstack/react-query';
import type { CmaWebClient } from '../../api/client';
import { readKey, specKey, type ReadAccount } from './account';
import { metaOf, type OpenReadOf } from './refusals';
import { requestAnswer } from './request';
import type { PartOf, ReadInput, Resource } from './spec';

/** What a page has to say about the list. A read can add what else the server told it. */
export interface Page<Item> {
  readonly items: readonly Item[];
  /** Where the next page starts. It is missing on the last page. */
  readonly next?: string;
}

export type ItemOf<P extends Page<unknown>> = P['items'][number];

/** A list stays fresh while a page shows it, so only the user or a command reads it again. */
export interface PagesSpec<Input extends ReadInput, P extends Page<unknown>> extends PartOf<Input> {
  /** Identifies the read in the query devtools. */
  readonly name: `${string}.${string}`;
  readonly read: (
    client: CmaWebClient,
    input: Input,
    cursor: string | undefined,
    signal: AbortSignal,
  ) => Promise<P>;
  /** An item that moved to another page between two requests is still one item. */
  readonly id: (item: ItemOf<P>) => string;
  /**
   * The resource that an item stands for. The item is not shown while that resource is refused.
   * If no item can ever stand for one, a sentence that says why.
   */
  readonly itemAbout: ((item: ItemOf<P>) => Resource) | string;
  /** Report the first failure instead of retrying it. */
  readonly retry?: false;
}

/** Declares a list that the server returns in pages. `useReadPages` supplies everything else. */
export function definePages<Input extends ReadInput, P extends Page<unknown>>(
  spec: PagesSpec<Input, P>,
) {
  return spec;
}

/** The server no longer knows where the next page starts. The loaded pages are still right. */
export class PageExpired extends Error {
  constructor(cause: ApiError) {
    super('The place in the list has expired.', { cause });
    this.name = 'PageExpired';
  }
}

/** Translates a spec for TanStack Query. Without an input there is nothing to ask for yet. */
export function pagesOptions<Input extends ReadInput, P extends Page<unknown>>(
  account: ReadAccount,
  spec: PagesSpec<Input, P>,
  input: Input | undefined,
) {
  const { client, authority, key } = account;
  const { itemAbout, partOf } = spec;
  const queryKey =
    input === undefined ? [...specKey(key, spec), 'skipped'] : readKey(account, spec, input);
  const read: OpenReadOf<P> = {
    queryHash: hashKey(queryKey),
    endpoint: hashKey(specKey(key, spec)),
    resource: input !== undefined && typeof partOf === 'function' ? partOf(input) : undefined,
    covers: false,
    rows:
      typeof itemAbout === 'function'
        ? (page, isRefused) => page.items.forEach((item) => isRefused(itemAbout(item)))
        : undefined,
    // Its refusal covers nothing else, so no other page has to keep it open.
    watch: () => () => undefined,
  };

  const ask = async ({
    signal,
    pageParam: cursors,
  }: {
    readonly signal: AbortSignal;
    readonly pageParam: readonly string[];
  }) => {
    const cursor = cursors.at(-1);
    const send = async (active: AbortSignal) => {
      const page = await spec.read(client, input as Input, cursor, active).catch((error) => {
        if (cursor !== undefined && error instanceof ApiError && error.status === 410)
          throw new PageExpired(error);
        throw error;
      });
      if (page.next !== undefined && cursors.includes(page.next))
        throw new Error('The next page of the list does not advance.');
      return page;
    };
    return requestAnswer(account, read, send, signal);
  };

  const options = infiniteQueryOptions({
    queryKey,
    queryFn: input === undefined ? skipToken : ask,
    // The cursors up to and including the one of the page, to notice a server that repeats itself.
    initialPageParam: [] as readonly string[],
    getNextPageParam: ({ value: { next } }, _pages, cursors) =>
      next === undefined ? undefined : [...cursors, next],
    enabled: authority.ready,
    meta: metaOf(read),
    staleTime: Infinity,
    // Opened again, a list starts with one page.
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    ...(spec.retry === false && { retry: false }),
  });
  return { options, read };
}
