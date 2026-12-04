import { useEffect, useState } from 'react';
import { claimDocumentShareToken, validDocumentShareToken } from '../state/documentShare';

export function documentShareUrl(id: string, token: string): string {
  if (!/^doc_[a-f0-9]{32}$/.test(id) || !validDocumentShareToken(token))
    throw new Error('Invalid document link.');
  return `${window.location.origin}/artifacts/${id}#token=${token}`;
}

export function useDocumentShareToken(id: string, viewer: string) {
  const [share, setShare] = useState<{ token: string | undefined }>();
  useEffect(() => {
    // Only the committed document can claim the handoff before enabling its query.
    let live = true;
    queueMicrotask(() => {
      if (live) setShare({ token: claimDocumentShareToken(id, viewer) });
    });
    return () => {
      live = false;
    };
  }, [id, viewer]);
  return share;
}
