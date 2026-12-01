import { DocumentError } from '../api/documents';

export const MAX_DOCUMENT_BYTES = 1024 * 1024;
export type DocumentLimit = 'capacity' | 'request-size';

export function documentLimit(cause: unknown): DocumentLimit | undefined {
  if (!(cause instanceof DocumentError)) return;
  if (cause.status === 429 && cause.code === 'document_capacity') return 'capacity';
  if (cause.status === 413) return 'request-size';
}
