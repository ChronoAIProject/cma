/** Retained records keep their individual keys, codecs, and error handling. */
export const tabRecords = {
  get(key: string) {
    return sessionStorage.getItem(key);
  },
  write(key: string, value: string) {
    sessionStorage.setItem(key, value);
  },
  clear(key: string) {
    sessionStorage.removeItem(key);
  },
};
