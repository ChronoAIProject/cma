import { warmPoolImageParts } from './warmPoolLabels';
import { WarmPoolDetails } from './WarmPoolDetails';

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
    <WarmPoolDetails label={visibleLabel} title="Runtime image" context={context}>
      <code>{image}</code>
    </WarmPoolDetails>
  );
}
