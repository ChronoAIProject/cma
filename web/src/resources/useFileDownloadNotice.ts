import { useCallback, useState } from 'react';

type DownloadState =
  | { readonly kind: 'idle' }
  | { readonly kind: 'active'; readonly attempt: object }
  | { readonly kind: 'interrupted' };

export function useFileDownloadNotice(scope: object, accessLost: boolean) {
  const [downloadNotice, setDownloadNotice] = useState<{
    scope: object;
    state: DownloadState;
  }>({ scope, state: { kind: 'idle' } });
  if (downloadNotice.scope !== scope || (accessLost && downloadNotice.state.kind !== 'idle'))
    setDownloadNotice({ scope, state: { kind: 'idle' } });
  const beginDownload = useCallback(() => {
    const attempt = {};
    setDownloadNotice((current) =>
      current.scope === scope ? { scope, state: { kind: 'active', attempt } } : current,
    );
    return () => {
      setDownloadNotice((current) =>
        current.scope === scope &&
        current.state.kind === 'active' &&
        current.state.attempt === attempt
          ? { scope, state: { kind: 'interrupted' } }
          : current,
      );
    };
  }, [scope]);
  const clear = useCallback(() => {
    setDownloadNotice((current) =>
      current.scope === scope ? { scope, state: { kind: 'idle' } } : current,
    );
  }, [scope]);
  const notice =
    downloadNotice.scope === scope && downloadNotice.state.kind === 'interrupted'
      ? {
          dismiss: () =>
            setDownloadNotice((current) =>
              current === downloadNotice ? { scope, state: { kind: 'idle' } } : current,
            ),
        }
      : undefined;
  return { notice, beginDownload, clear };
}
