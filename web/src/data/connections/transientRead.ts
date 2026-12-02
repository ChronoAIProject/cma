import { focusManager, useQueryClient } from '@tanstack/react-query';
import { useResourceQueryClient } from '../resourceQuery';

export function useConnectionReadClient() {
  return useQueryClient(useResourceQueryClient());
}

export function invalidatePreparedReadOnVisibility(invalidate: () => void) {
  return focusManager.subscribe(invalidate);
}
