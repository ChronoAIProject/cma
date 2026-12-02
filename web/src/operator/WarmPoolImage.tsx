import { warmPoolImageParts } from './warmPoolLabels';

export function WarmPoolImage({
  image,
  version,
  context,
}: {
  readonly image: string;
  readonly version: string | undefined;
  readonly context?: string | undefined;
}) {
  const { visibleLabel } = warmPoolImageParts(image, version);
  return (
    <details className="warm-pool-config">
      <summary aria-label={context ? `${visibleLabel} — ${context}` : undefined}>
        {visibleLabel}
      </summary>
      <code className="warm-pool-reference">{image}</code>
    </details>
  );
}
