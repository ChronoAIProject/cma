import { createContext, useContext } from 'react';

export const PresenceExitingContext = createContext(false);

/** True in a component that was closed and is still on the page for its exit animation. */
export const usePresenceExiting = () => useContext(PresenceExitingContext);
