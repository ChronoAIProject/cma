import { validDocumentShareToken } from '../state/documents';

export { readDocumentShareToken, retainDocumentShareToken } from '../state/documents';

export function documentShareUrl(id: string, token: string): string {
  if (!/^doc_[a-f0-9]{32}$/.test(id) || !validDocumentShareToken(token))
    throw new Error('Invalid document link.');
  return `${window.location.origin}/artifacts/${id}#token=${token}`;
}
