/** Read lazily so callers can handle a browser that denies tab storage access. */
export function tabStorage(): Storage {
  return window.sessionStorage;
}
