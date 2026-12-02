import { useEffect, useState } from 'react';

export function SandboxReadStatus({
  message,
  visuallyHidden = false,
}: {
  readonly message?: string;
  readonly visuallyHidden?: boolean;
}) {
  const [mounted, setMounted] = useState(false);
  useEffect(() => {
    // Register an empty live region before the first message is published.
    const frame = requestAnimationFrame(() => setMounted(true));
    return () => cancelAnimationFrame(frame);
  }, []);
  return (
    <p
      className={visuallyHidden || !message ? 'sr-only' : undefined}
      role="status"
      aria-live="polite"
      aria-atomic="true"
    >
      {mounted ? message : undefined}
    </p>
  );
}
