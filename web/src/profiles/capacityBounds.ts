import { useProfileRead } from '../data/profiles/queries';
import type { CapacityBoundsClient } from './client';

export function useCapacityBounds(client?: CapacityBoundsClient) {
  const query = useProfileRead(
    client,
    ['capacity-bounds'],
    client === undefined ? undefined : (signal) => client.readCapacityBounds({ signal }),
  );
  return {
    bounds: query.value,
    loading: client !== undefined && query.loading,
    failed: query.error !== undefined,
    retry: query.reload,
  };
}
