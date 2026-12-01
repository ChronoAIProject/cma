import { useCallback, useEffect, useRef, useState, type ReactNode, type Ref } from 'react';
import { raceWithAbortSignal } from '../api-client/http';
import { Presence } from '../ui/Presence';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { ActionButton } from '../ui/actions/ActionButton';
import type { ActionOutcome, AsyncActionHandle } from '../ui/actions/types';
import {
  IconChevronLeftOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import { operatorFailure, type OperatorFailure } from './failure';

export interface RecordPage<T> {
  readonly items: readonly T[];
  readonly next?: string | null;
}

export function useRecords<Page extends RecordPage<unknown>>(
  load: (cursor: string | undefined, signal: AbortSignal) => Promise<Page>,
  {
    retainOnError = true,
    describeFailure = operatorFailure,
  }: {
    readonly retainOnError?: boolean;
    readonly describeFailure?: (error: unknown) => OperatorFailure;
  } = {},
) {
  const [pages, setPages] = useState<readonly { cursor: string | undefined; offset: number }[]>([
    { cursor: undefined, offset: 0 },
  ]);
  const active = useRef<AbortController | undefined>(undefined);
  const [state, setState] = useState<{
    page?: Page;
    error?: OperatorFailure;
    loading: boolean;
  }>({ loading: true });
  const { cursor, offset } = pages[pages.length - 1]!;
  const nextCursor = state.page?.next;
  const nextOffset = offset + (state.page?.items.length ?? 0);
  const read = useCallback(
    (pageCursor: string | undefined): Promise<ActionOutcome> => {
      active.current?.abort();
      const controller = new AbortController();
      active.current = controller;
      const interrupted = {
        kind: 'rejected',
        message: 'The records read was interrupted.',
      } satisfies ActionOutcome;
      return raceWithAbortSignal(controller.signal, () => load(pageCursor, controller.signal))
        .then<ActionOutcome, ActionOutcome>(
          (page) => {
            if (controller.signal.aborted) return interrupted;
            setState({ page, loading: false });
            return { kind: 'succeeded', message: 'Records updated.' };
          },
          (error: unknown) => {
            if (controller.signal.aborted) return interrupted;
            const failure = describeFailure(error);
            setState((previous) => ({
              ...(retainOnError ? previous : {}),
              error: failure,
              loading: false,
            }));
            return { kind: 'rejected', message: failure.message };
          },
        )
        .finally(() => {
          if (active.current === controller) active.current = undefined;
        });
    },
    [load, retainOnError, describeFailure],
  );
  useEffect(() => {
    void read(cursor);
    return () => active.current?.abort();
  }, [read, cursor]);
  const refresh = () => {
    setState((previous) => ({ ...previous, error: undefined, loading: true }));
    return read(cursor);
  };
  return {
    ...state,
    refresh,
    pageNumber: pages.length,
    offset,
    previous:
      pages.length > 1
        ? () => {
            setState({ loading: true });
            setPages(pages.slice(0, -1));
          }
        : undefined,
    next:
      nextCursor && !pages.some(({ cursor }) => cursor === nextCursor)
        ? () => {
            setState({ loading: true });
            setPages([...pages, { cursor: nextCursor, offset: nextOffset }]);
          }
        : undefined,
  };
}

export function FailureNotice({ failure }: { readonly failure?: OperatorFailure }) {
  return (
    <Presence>
      {failure === undefined ? null : (
        <Alert tone="error" title={failure.message}>
          {failure.field === undefined &&
          failure.code === undefined &&
          failure.requestId === undefined ? undefined : (
            <>
              {failure.field === undefined ? null : (
                <p>
                  Field: <code>{failure.field}</code>
                </p>
              )}
              {failure.code === undefined ? null : <code>{failure.code}</code>}
              {failure.requestId === undefined ? null : (
                <p>
                  Request <code>{failure.requestId}</code>
                </p>
              )}
            </>
          )}
        </Alert>
      )}
    </Presence>
  );
}

export function RecordControls({
  loading,
  refresh,
  previous,
  next,
  position,
  refreshRef,
}: {
  readonly loading: boolean;
  readonly refresh: AsyncActionHandle;
  readonly previous?: () => void;
  readonly next?: () => void;
  readonly position?: ReactNode;
  readonly refreshRef?: Ref<HTMLButtonElement>;
}) {
  return (
    <div className="operator-actions">
      <ActionButton action={refresh} ref={refreshRef} size="sm" icon={<IconRefreshOutline16 />}>
        Refresh records
      </ActionButton>
      <PageButton
        label="Previous page"
        icon={<IconChevronLeftOutline14 />}
        navigate={loading ? undefined : previous}
      />
      <PageButton
        label="Next page"
        icon={<IconChevronRightOutline14 />}
        navigate={loading ? undefined : next}
      />
      {position}
    </div>
  );
}

function PageButton({
  label,
  icon,
  navigate,
}: {
  readonly label: string;
  readonly icon: ReactNode;
  readonly navigate?: () => void;
}) {
  const unavailable = navigate === undefined;
  return (
    <Button
      size="sm"
      aria-label={label}
      title={label}
      icon={icon}
      // Keep existing focus while skipping unavailable controls in the tab order.
      aria-disabled={unavailable || undefined}
      tabIndex={unavailable ? -1 : undefined}
      onClick={navigate}
    />
  );
}

export function Timestamp({ value }: { readonly value: string }) {
  const date = new Date(value);
  return (
    <time dateTime={value} title={value}>
      {Number.isNaN(date.valueOf())
        ? value
        : date.toLocaleString('en-SG', {
            timeZone: 'Asia/Singapore',
            dateStyle: 'medium',
            timeStyle: 'medium',
          })}
    </time>
  );
}

export function stateWord(value: string): string {
  return value.replaceAll('_', ' ');
}
