import type { ReactNode } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconDownloadOutline16 } from '../ui/icons';
import type { DocumentLimit } from './documentLimits';

const createHelp = {
  capacity:
    'Your account has reached a document count or storage limit. Delete a document you no longer need, then retry when space is available.',
  'request-size':
    'The creation request is too large. Try creating the document with a shorter title.',
};

const saveHelp = {
  capacity:
    'A document storage or version limit was reached. If your account is out of space, delete a document you no longer need, then retry when space is available. If this document has reached its version limit, use your draft in a new document.',
  'request-size':
    'The save request is too large. Shorten the content or remove embedded images, then save again.',
  'content-size':
    'The document exceeds 1 MiB. Shorten the content or remove embedded images, then save again.',
};

export function DocumentLimitNotice({
  creating,
  limit,
  onDownload,
  children,
}: (
  | { readonly creating: true; readonly limit: DocumentLimit }
  | { readonly creating?: false; readonly limit: DocumentLimit | 'content-size' }
) & {
  readonly onDownload: () => void;
  readonly children?: ReactNode;
}) {
  return (
    <Alert
      tone="warning"
      title={creating ? 'Document couldn’t be created' : 'Draft couldn’t be saved'}
      actions={
        <Button size="sm" icon={<IconDownloadOutline16 />} onClick={onDownload}>
          Download draft
        </Button>
      }
    >
      <p>{creating ? createHelp[limit] : saveHelp[limit]}</p>
      <p>{creating ? 'Your draft title is kept.' : 'Your draft is still open.'}</p>
      {children}
    </Alert>
  );
}
