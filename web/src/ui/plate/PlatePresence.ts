import { createContext, useContext } from 'react';

/** A retained Modal keeps its descendants mounted through the exit. */
export const PlateExiting = createContext(false);

export function usePlateExiting() {
  return useContext(PlateExiting);
}
