import { useMutation } from '@tanstack/react-query';
import { useContext, useLayoutEffect, useRef } from 'react';
import type { Channel } from '../../../services/channelTypes';
import { segment, serviceRequest, type ServiceSession } from '../../../services/client';
import { QueryIdentityReady } from '../../queryIdentity';

type Target = Pick<Channel, 'channel_id' | 'version'>;

export function useDeleteChannel(session: ServiceSession) {
  const ready = useContext(QueryIdentityReady);
  const scope = JSON.stringify([session.subject, [...session.permissions].sort()]);
  const current = useRef<{ scope: string; pending: boolean } | undefined>(undefined);
  useLayoutEffect(() => {
    current.current = ready ? { scope, pending: false } : undefined;
    return () => {
      current.current = undefined;
    };
  }, [ready, scope]);
  const { mutateAsync, isPending } = useMutation({
    mutationFn: ({ channel_id, version }: Target) =>
      serviceRequest<void>(
        'event-gateway',
        `/v1/channels/${segment(channel_id)}?expected_version=${version}`,
        { method: 'DELETE' },
      ),
    // A timeout leaves the outcome uncertain. A retry requires operator intent.
    networkMode: 'always',
    retry: false,
    gcTime: 0,
  });

  return {
    busy: isPending,
    async run(target: Target, confirmed: () => void, refused: (error: unknown) => void) {
      const authority = current.current;
      if (!authority || authority.scope !== scope || authority.pending) return;
      authority.pending = true;
      try {
        await mutateAsync(target);
      } catch (error) {
        if (current.current === authority) refused(error);
        return;
      } finally {
        authority.pending = false;
      }
      if (current.current === authority) confirmed();
    },
  };
}
