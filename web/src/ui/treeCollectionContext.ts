import { createContext, useContext } from 'react';
import type { TreeCollection } from './Tree';

export const TreeCollectionContext = createContext<TreeCollection | null>(null);

export function useTreeCollection() {
  return useContext(TreeCollectionContext);
}
