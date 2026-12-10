import { PREVIEW_BYTES } from '../api/agentFiles';
import { renderStaticHtml } from './htmlPreviewPolicy';

const generation = location.hash.slice(1);
const parentOrigin = location.origin;

if (parent !== window && /^[a-f0-9-]{36}$/.test(generation)) {
  const reply = (kind: string) => parent.postMessage([generation, kind], parentOrigin);
  const receive = (event: MessageEvent<unknown>) => {
    const message = event.data;
    if (
      event.source !== parent ||
      event.origin !== parentOrigin ||
      !Array.isArray(message) ||
      message.length !== 3 ||
      message[0] !== generation ||
      message[1] !== 'render' ||
      typeof message[2] !== 'string' ||
      message[2].length > PREVIEW_BYTES ||
      new TextEncoder().encode(message[2]).length > PREVIEW_BYTES
    )
      return;

    window.removeEventListener('message', receive);
    try {
      reply(renderStaticHtml(message[2]));
    } catch {
      reply('failed');
    }
  };
  window.addEventListener('message', receive);
  window.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    if (!event.repeat) reply('escape');
  });
  reply('ready');
}
