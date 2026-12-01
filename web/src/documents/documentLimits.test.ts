import { expect, it } from 'vitest';
import { DocumentError } from '../api/documents';
import { documentLimit } from './documentLimits';

it('recognizes existing document capacity and request size refusals', () => {
  expect(documentLimit(new DocumentError('At capacity', 429, 'document_capacity'))).toBe(
    'capacity',
  );
  expect(documentLimit(new DocumentError('Body too large', 413))).toBe('request-size');
});

it('leaves throttling, invalid input, conflicts and unconfirmed saves to their existing handlers', () => {
  for (const [status, code] of [
    [429, 'rate_limit_exceeded'],
    [400, 'invalid_document_request'],
    [409, 'document_revision_conflict'],
    [503, 'document_capacity'],
  ] as const) {
    expect(documentLimit(new DocumentError('Request failed', status, code))).toBeUndefined();
  }
  expect(documentLimit(new TypeError('Connection lost'))).toBeUndefined();
});
