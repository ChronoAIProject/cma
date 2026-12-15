import { ApiError, ProtocolError, type Cma } from '@cma/client';
import { DocumentError, readDocumentLimitReasons } from '../documents';
import type { DocumentsClient, DocumentView, DocumentPage, DocumentMutation } from '../documents';

async function documentRequest<T>(read: () => Promise<T>): Promise<T> {
  try {
    return await read();
  } catch (cause) {
    if (cause instanceof ApiError)
      throw new DocumentError(
        cause.problemDetail ?? 'This document could not be loaded. Try again.',
        cause.status,
        cause.code,
        readDocumentLimitReasons(cause.extensions.limit_reasons),
      );
    throw cause;
  }
}
function view(value: DocumentView): DocumentView {
  if (
    !/^doc_[a-f0-9]{32}$/.test(value.id) ||
    value.owner_subject.trim().length === 0 ||
    !/^[a-f0-9]{64}$/.test(value.sha256) ||
    value.size_bytes > 1024 * 1024
  )
    throw new ProtocolError('CMA returned invalid document metadata.');
  return value;
}
function page<T, View>(value: DocumentPage<T>, decode: (item: T) => View): DocumentPage<View> {
  if (value.items.length > 50) throw new ProtocolError('CMA returned an invalid document page.');
  return { items: value.items.map(decode), next: value.next };
}
function revocation(value: DocumentView, id: string, expectedRevision: number): DocumentView {
  const result = view(value);
  if (result.id !== id || result.revision !== expectedRevision + 1 || result.access !== 'owner')
    throw new ProtocolError('CMA returned an invalid document revocation receipt.');
  return result;
}
function mutation(value: DocumentMutation): DocumentMutation {
  return { ...value, document: view(value.document) };
}
export function documentsClient(sdk: Cma['documents']): DocumentsClient {
  const browserRequest = <T extends object>(options: T) => ({ ...options, browserRequest: true });
  return {
    quota: (options) => sdk.quota(options),
    async list(options) {
      return page(await documentRequest(() => sdk.list(browserRequest(options ?? {}))), view);
    },
    async create(input, options) {
      return view(await documentRequest(() => sdk.create(input, browserRequest(options))));
    },
    async read(id, options) {
      const result = view(await documentRequest(() => sdk.read(id, browserRequest(options ?? {}))));
      if (result.id !== id) throw new ProtocolError('Document identity mismatch.');
      return result;
    },
    async source(id, options) {
      const result = await documentRequest(() =>
        sdk.source(id, options?.revision, browserRequest(options ?? {})),
      );
      if (
        result.id !== id ||
        (options?.revision !== undefined && result.revision !== options.revision) ||
        new TextEncoder().encode(result.markdown).length > 1024 * 1024
      )
        throw new ProtocolError('CMA returned an invalid document source.');
      return result;
    },
    async update(id, input, options) {
      return view(await documentRequest(() => sdk.update(id, input, browserRequest(options))));
    },
    async delete(id, expected_revision, options) {
      const receipt = await documentRequest(() =>
        sdk.delete(id, { expected_revision }, browserRequest(options)),
      ).catch((cause: unknown) => {
        if (cause instanceof ProtocolError)
          throw new ProtocolError('CMA did not confirm this document deletion.', { cause });
        throw cause;
      });
      if (
        receipt.revision !== expected_revision + 1 ||
        !Number.isFinite(Date.parse(receipt.deleted_at))
      )
        throw new ProtocolError('CMA did not confirm this document deletion.');
      return receipt;
    },
    async revisions(id, options) {
      return page(
        await documentRequest(() => sdk.revisions(id, browserRequest(options ?? {}))),
        (revision) => revision,
      );
    },
    shares: (id, options) => documentRequest(() => sdk.shares(id, browserRequest(options ?? {}))),
    shareRecipients: (id, query, options) => sdk.shareRecipients(id, query, options),
    async grant(id, subject, input, options) {
      return view(
        await documentRequest(() => sdk.grant(id, subject, input, browserRequest(options))),
      );
    },
    async revoke(id, subject, expected_revision, options) {
      return revocation(
        await documentRequest(() =>
          sdk.revoke(id, subject, { expected_revision }, browserRequest(options)),
        ),
        id,
        expected_revision,
      );
    },
    links: (id, options) => documentRequest(() => sdk.links(id, browserRequest(options ?? {}))),
    async createLink(id, input, options) {
      return mutation(
        await documentRequest(() => sdk.createLink(id, input, browserRequest(options))),
      );
    },
    async revokeLink(id, linkId, expected_revision, options) {
      return revocation(
        await documentRequest(() =>
          sdk.revokeLink(id, linkId, { expected_revision }, browserRequest(options)),
        ),
        id,
        expected_revision,
      );
    },
    async comments(id, options) {
      return page(
        await documentRequest(() => sdk.comments(id, browserRequest(options ?? {}))),
        (comment) => comment,
      );
    },
    async comment(id, input, options) {
      return mutation(await documentRequest(() => sdk.comment(id, input, browserRequest(options))));
    },
    async removeComment(id, commentId, expected_revision, options) {
      return view(
        await documentRequest(() =>
          sdk.removeComment(id, commentId, { expected_revision }, browserRequest(options)),
        ),
      );
    },
  };
}
