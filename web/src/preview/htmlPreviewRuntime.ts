import { PREVIEW_BYTES } from '../api/agentFiles';
import { renderStaticHtml } from './htmlPreviewPolicy';

const generation = location.hash.slice(1);
const parentOrigin = location.origin;

function hadScriptOrExternalLink(source: string) {
  // Inspect only inert template nodes. The sanitizer alone supplies the rendered DOM.
  const template = document.createElement('template');
  template.innerHTML = source;
  for (const element of template.content.querySelectorAll('*')) {
    if (
      element.localName === 'script' ||
      element
        .getAttributeNames()
        .some((attribute) => attribute.startsWith('on') && attribute in element)
    ) {
      return true;
    }
  }
  return [...template.content.querySelectorAll('a, area[href], link[href]')].some((link) => {
    const href = (link.getAttribute('href') ?? link.getAttribute('xlink:href'))?.trim();
    return !!href && !href.startsWith('#');
  });
}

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
      const result = renderStaticHtml(message[2]);
      const blocked =
        (result === 'filtered' || result === 'filtered-empty') &&
        hadScriptOrExternalLink(message[2]);
      parent.postMessage([generation, result, blocked], parentOrigin);
    } catch {
      parent.postMessage([generation, 'failed', false], parentOrigin);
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
