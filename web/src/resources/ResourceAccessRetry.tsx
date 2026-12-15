import type { ReactNode } from 'react';
import { useReadLease } from '../data/authorizedObservation';
import { Button } from '../ui/Button';

export function ResourceAccessRetry({
  pending,
  retryAt,
  onRetry,
  children,
}: {
  readonly pending: boolean;
  readonly retryAt?: number;
  readonly onRetry: () => void;
  readonly children: ReactNode;
}) {
  const coolingDown = useReadLease(retryAt ?? 0);
  return (
    <Button
      variant="outline"
      size="sm"
      aria-busy={pending || undefined}
      aria-disabled={pending || coolingDown || undefined}
      onClick={() => {
        if (!pending && !coolingDown) onRetry();
      }}
    >
      {children}
    </Button>
  );
}
