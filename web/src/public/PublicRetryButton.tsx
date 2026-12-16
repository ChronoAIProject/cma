import { Button } from '../ui/Button';
import { publicCopy } from '../vocabulary/needs';
import styles from './PublicRetryButton.module.css';

export function PublicRetryButton({
  disabled,
  previewUnavailable,
  onRetryPreview,
  onRetryLaunch,
}: {
  readonly disabled: boolean;
  readonly previewUnavailable: boolean;
  readonly onRetryPreview: () => void;
  readonly onRetryLaunch: () => void;
}) {
  return (
    <Button
      variant="outline"
      size="sm"
      placement={previewUnavailable ? styles.previewRetryPlacement : undefined}
      disabled={disabled}
      onClick={previewUnavailable ? onRetryPreview : onRetryLaunch}
    >
      {publicCopy.retry}
    </Button>
  );
}
