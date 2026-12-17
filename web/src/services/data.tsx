import type { Ref } from 'react';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { SkeletonRows } from '../ui/Skeleton';
export function PageStatus({
  busy = false,
  showSkeleton = true,
  error,
  errorRevision,
  retry,
  retryRef,
}: {
  readonly busy?: boolean;
  readonly showSkeleton?: boolean;
  readonly error?: string;
  readonly errorRevision?: number;
  readonly retry: () => void;
  readonly retryRef?: Ref<HTMLButtonElement>;
}) {
  return (
    <>
      {busy && showSkeleton ? <SkeletonRows label="Loading" /> : null}
      {error ? (
        <Alert
          tone="error"
          live={false}
          actions={
            <Button
              variant="outline"
              size="sm"
              ref={retryRef}
              aria-disabled={busy || undefined}
              onClick={() => {
                if (!busy) retry();
              }}
            >
              Try again
            </Button>
          }
        >
          <AsyncStatus as="span" live="assertive">
            <span key={errorRevision}>{error}</span>
          </AsyncStatus>
        </Alert>
      ) : null}
    </>
  );
}
