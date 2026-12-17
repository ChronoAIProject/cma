import { DocumentError, type DocumentLimitReason } from '../api/documents';

export const MAX_DOCUMENT_BYTES = 1024 * 1024;
export function sourceExceedsLimit(markdown: string): boolean {
  return new TextEncoder().encode(markdown).length > MAX_DOCUMENT_BYTES;
}

export type DocumentLimit = 'capacity' | 'request-size' | 'content-size';

export interface DocumentRefusal {
  readonly limit: DocumentLimit;
  readonly reasons: readonly DocumentLimitReason[];
}

export function documentLimit(cause: unknown): DocumentLimit | undefined {
  if (!(cause instanceof DocumentError)) return;
  if (cause.status === 429 && cause.code === 'document_capacity') return 'capacity';
  if (
    cause.status === 400 &&
    cause.code === 'invalid_document_request' &&
    cause.limitReasons.includes('document_source_bytes')
  )
    return 'content-size';
  if (cause.status === 413) return 'request-size';
}

export function documentRefusal(cause: unknown): DocumentRefusal | undefined {
  if (!(cause instanceof DocumentError)) return;
  const limit = documentLimit(cause);
  if (limit) return { limit, reasons: cause.limitReasons };
}

export function documentWriteRefused(status?: number): boolean {
  return status !== undefined && status >= 400 && status < 500 && status !== 408;
}
