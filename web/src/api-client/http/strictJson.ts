import { ProtocolError } from '../errors.js';

/** Scan object member names after JSON.parse has validated the document grammar. */
export function rejectDuplicateJsonKeys(body: string): void {
  const objects: Set<string>[] = [];
  for (const token of body.matchAll(/"(?:[^"\\]|\\[\s\S])*"(\s*:)?|[{}]/g)) {
    if (token[0] === '{') objects.push(new Set());
    else if (token[0] === '}') objects.pop();
    else if (token[1] !== undefined) {
      const key = JSON.parse(token[0].slice(0, -token[1].length)) as string;
      const object = objects.at(-1);
      if (object?.has(key)) throw new ProtocolError('JSON object contains a duplicate member');
      object?.add(key);
    }
  }
}
