import { createContext, useContext, useId, useRef } from 'react';

export const ConfigurationDepth = createContext(0);
export const OpenProducerConfiguration = createContext<(() => void) | undefined>(undefined);

export function useConfigurationSection(navigation?: boolean) {
  const id = useId();
  const ref = useRef<HTMLFieldSetElement>(null);
  const depth = useContext(ConfigurationDepth);
  const navigable = navigation ?? depth === 0;
  return { id, ref, depth: navigation === false ? depth : depth + 1, navigable };
}
