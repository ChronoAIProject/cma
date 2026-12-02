import type { Ref, RefCallback } from 'react';
import type { DocumentLink, DocumentPermission } from '../api/documents';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { defineVocabulary } from '../vocabulary/catalog';

export const documentSharePermission = defineVocabulary<DocumentPermission>(
  { read: 'Can view', comment: 'Can comment' },
  'Permission unavailable',
);

const copyFailure = 'Copy the link from the field. Clipboard access is unavailable.';

function CopyShareLink({
  url,
  buttonRef,
  onCopied,
  onCopyError,
}: {
  readonly url: string;
  readonly buttonRef: Ref<HTMLButtonElement>;
  readonly onCopied: (message: string) => void;
  readonly onCopyError: (message: string) => void;
}) {
  const copy = useAsyncAction({
    availability: { allowed: true },
    pendingLabel: 'Copying link…',
    unknownMessage: copyFailure,
    reportUnexpectedError: () => onCopyError(copyFailure),
    execute: async () => {
      try {
        await navigator.clipboard.writeText(url);
        onCopied('Link copied.');
        return { kind: 'succeeded', message: 'Link copied.' };
      } catch {
        onCopyError(copyFailure);
        return { kind: 'rejected', message: copyFailure };
      }
    },
  });
  return (
    <>
      <Input readOnly aria-label="Document share link" value={url} />
      <ActionButton ref={buttonRef} size="sm" action={copy}>
        Copy link
      </ActionButton>
    </>
  );
}

export function DocumentShareLink({
  link,
  url,
  locked,
  rowRef,
  copyRef,
  onCopied,
  onCopyError,
  onRevoke,
}: {
  readonly link: DocumentLink;
  readonly url: string | undefined;
  readonly locked: boolean;
  readonly rowRef: Ref<HTMLLIElement>;
  readonly copyRef: RefCallback<HTMLButtonElement>;
  readonly onCopied: (message: string) => void;
  readonly onCopyError: (message: string) => void;
  readonly onRevoke: () => void;
}) {
  return (
    <li ref={rowRef} className="document-sharing__link">
      <span>
        {documentSharePermission.fromWire(link.permission)} ·{' '}
        {new Date(link.created_at).toLocaleDateString()}
      </span>
      {url ? (
        <CopyShareLink
          url={url}
          buttonRef={copyRef}
          onCopied={onCopied}
          onCopyError={onCopyError}
        />
      ) : (
        <small>The original link is available only when created.</small>
      )}
      <Button size="sm" aria-disabled={locked || undefined} onClick={onRevoke}>
        Revoke
      </Button>
    </li>
  );
}
