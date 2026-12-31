import { useLayoutEffect, useRef } from 'react';

/** Why a command was refused. A stated wait scrolls into view, since it explains a held button. */
export function RefusalNotice({
  message,
  retryAt,
  className,
}: {
  readonly message: string;
  readonly retryAt?: number;
  readonly className?: string;
}) {
  const notice = useRef<HTMLParagraphElement>(null);
  useLayoutEffect(() => {
    if (retryAt !== undefined) notice.current?.scrollIntoView?.({ block: 'nearest' });
  }, [retryAt]);
  return (
    <p ref={notice} className={className} role="alert">
      {message}
    </p>
  );
}
