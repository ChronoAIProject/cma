import type { ReactNode } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconDownloadOutline16 } from '../ui/icons';
import type { DocumentLimit } from './documentLimits';
import type { DocumentLimitReason } from '../api/documents';

const createHelp = {
  capacity:
    'Your account has reached a document count or storage limit. Download your draft title to keep a copy.',
  'request-size':
    'The creation request is too large. Try creating the document with a shorter title.',
  'content-size': 'The document content is too large.',
};

const saveHelp = {
  capacity:
    'A document storage or version limit was reached. Download a copy of your draft to keep working with it.',
  'request-size':
    'The save request is too large. Shorten the content or remove embedded images, then save again.',
  'content-size':
    'The document exceeds 1 MiB. Shorten the content or remove embedded images, then save again.',
};

const reasonLabels: Readonly<Record<DocumentLimitReason, string>> = {
  document_count: 'document count',
  retained_bytes: 'retained document storage',
  retained_objects: 'stored document versions and objects',
  document_source_bytes: 'document content size',
  other: 'another document limit',
};

export function DocumentLimitNotice({
  creating,
  limit,
  onDownload,
  children,
  reasons,
}: {
  readonly creating?: boolean;
  readonly limit: DocumentLimit;
  readonly onDownload: () => void;
  readonly children?: ReactNode;
  readonly reasons?: readonly DocumentLimitReason[];
}) {
  const exceeded = limit === 'capacity' && reasons?.map((reason) => reasonLabels[reason]);
  return (
    <Alert
      tone="warning"
      title={creating ? 'Document couldn’t be created' : 'Draft couldn’t be saved'}
      actions={
        <Button variant="outline" size="sm" icon={<IconDownloadOutline16 />} onClick={onDownload}>
          Download draft
        </Button>
      }
    >
      <p>
        {exceeded && exceeded.length > 0
          ? `Limits reached: ${exceeded.join(', ')}.`
          : creating
            ? createHelp[limit]
            : saveHelp[limit]}
      </p>
      <p>{creating ? 'Your draft title is kept.' : 'Your draft is still open.'}</p>
      {children}
    </Alert>
  );
}
