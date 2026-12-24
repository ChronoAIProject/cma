import { createContext } from 'react';

/**
 * A check of the connections names the account that the server answers for. This is what ends the
 * page if that is not the account of the page. Without it a check only says so in its own place.
 * Once the sign-in ends every page of the app itself, only what is given here has to ask for that.
 */
export const OtherAccount = createContext<(() => void) | undefined>(undefined);
