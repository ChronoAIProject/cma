import { useEffect, useState } from 'react';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { useConnectionRetry } from './connectionRetry';

export function ConnectionRetryNotice({
  retryFloor,
}: {
  readonly retryFloor: ReturnType<typeof useConnectionRetry>;
}) {
  const [seconds, setSeconds] = useState(() => Math.ceil(retryFloor.remaining() / 1000));
  useEffect(() => {
    if (seconds === 0) return;
    const timer = setTimeout(
      () => setSeconds(Math.ceil(retryFloor.remaining() / 1000)),
      Math.min(1000, retryFloor.remaining()),
    );
    return () => clearTimeout(timer);
  }, [retryFloor, seconds]);
  if (seconds === 0) return null;
  return (
    <Alert tone="info" live={false}>
      <AsyncStatus as="p" live="polite">
        Connection verification is temporarily unavailable.{' '}
        <span aria-live="off">
          Retrying in {seconds} {seconds === 1 ? 'second' : 'seconds'}…
        </span>
      </AsyncStatus>
    </Alert>
  );
}
