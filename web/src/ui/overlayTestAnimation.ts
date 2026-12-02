/** JSDOM has no Web Animations implementation for the CSS exit states. */
export function holdOverlayExit(overlay: Element) {
  let finish!: () => void;
  const finished = new Promise<void>((resolve) => {
    finish = resolve;
  });
  Object.defineProperty(overlay, 'getAnimations', {
    value: () => (overlay.hasAttribute('data-exiting') ? [{ playState: 'running', finished }] : []),
  });
  return finish;
}
