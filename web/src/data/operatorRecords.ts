import { useState } from 'react';
import type { OperatorFailure } from '../operator/failure';
import type { ActionOutcome } from '../ui/actions/types';
import { useDomainQuery } from './readScope';

interface RecordPage<T> {
  readonly items: readonly T[];
  readonly next?: string | null;
}

export function useOperatorRecords<Page extends RecordPage<unknown>>(
  client: object,
  key: readonly unknown[],
  load: (cursor: string | undefined, signal: AbortSignal) => Promise<Page>,
  describeFailure: (error: unknown) => OperatorFailure,
) {
  const [pages, setPages] = useState<readonly { cursor?: string; offset: number }[]>([
    { offset: 0 },
  ]);
  const { cursor, offset } = pages[pages.length - 1]!;
  const query = useDomainQuery(
    'operator',
    client,
    [...key, cursor ?? null],
    (signal) => load(cursor, signal),
    { retry: false, gcTime: 0 },
  );
  const failure = query.error === null ? undefined : describeFailure(query.error);
  const page = failure === undefined ? query.data : undefined;
  const next = page?.next;
  return {
    page,
    error: query.isFetching ? undefined : failure,
    loading: query.isFetching || query.isPending,
    pageNumber: pages.length,
    offset,
    previous: pages.length > 1 ? () => setPages(pages.slice(0, -1)) : undefined,
    next:
      next && !pages.some(({ cursor }) => cursor === next)
        ? () => setPages([...pages, { cursor: next, offset: offset + (page?.items.length ?? 0) }])
        : undefined,
    refresh: async (): Promise<ActionOutcome> => {
      if (!query.authority.canRead())
        return { kind: 'rejected', message: 'Identity verification paused.' };
      const result = await query.refetch();
      if (result.isSuccess) return { kind: 'succeeded', message: 'Records updated.' };
      return {
        kind: 'rejected',
        message:
          result.error === null
            ? 'The records read was interrupted.'
            : describeFailure(result.error).message,
      };
    },
  };
}
