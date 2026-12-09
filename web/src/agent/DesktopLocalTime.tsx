import { useDesktopClock } from '../data/desktopClock';

export function DesktopLocalTime() {
  const now = useDesktopClock();
  // Resolve the device timezone again on refresh so an open panel follows changes.
  const formatter = new Intl.DateTimeFormat(undefined, {
    weekday: 'short',
    hour: '2-digit',
    minute: '2-digit',
  });
  return (
    <p title="Your device’s local time. The desktop clock follows the sandbox timezone.">
      Local time · {formatter.resolvedOptions().timeZone} ·{' '}
      <time dateTime={new Date(now).toISOString()}>{formatter.format(now)}</time>
    </p>
  );
}
