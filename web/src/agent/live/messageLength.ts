/** The server takes no longer text (`MAX_AGENT_MESSAGE_BYTES`). It counts bytes, not characters. */
const LONGEST_MESSAGE_BYTES = 256 * 1024;

/** Nothing was saved or sent. */
export class MessageTooLongError extends Error {
  constructor() {
    super('This message is longer than 256 KB.');
    this.name = 'MessageTooLongError';
  }
}

/** No version of this page can read a saved message that is longer. */
export function requireLength(text: string): void {
  if (new TextEncoder().encode(text).length > LONGEST_MESSAGE_BYTES)
    throw new MessageTooLongError();
}

/** What the person can do about it. Not every page takes files. */
export const tooLongText = (mayAttach: boolean) =>
  `This message is longer than 256 KB. Shorten it${mayAttach ? ', or attach it as a file' : ''}.`;
