import { useLayoutEffect, type RefObject } from 'react';
import { useSystemTextSize } from '../theme/textSize';

function measureTextarea(field: HTMLTextAreaElement) {
  const { overflowY } = field.style;
  const scrollTop = field.scrollTop;
  field.style.overflowY = 'hidden';
  field.style.height = '0px';
  const borders = field.offsetHeight - field.clientHeight;
  field.style.height = `${field.scrollHeight + borders}px`;
  field.style.overflowY = overflowY;
  field.scrollTop = scrollTop;
}

export function useAutosizeTextarea(
  input: RefObject<HTMLTextAreaElement | null>,
  value: string | undefined,
) {
  const textSize = useSystemTextSize();
  const editable = value !== undefined;

  useLayoutEffect(() => {
    if (input.current && value !== undefined) measureTextarea(input.current);
  }, [input, value, textSize]);

  useLayoutEffect(() => {
    const field = input.current;
    const view = field?.ownerDocument.defaultView;
    if (!editable || !field || !view) return;

    let width = field.getBoundingClientRect().width;
    const resize = () => {
      width = field.getBoundingClientRect().width;
      measureTextarea(field);
    };
    const observer = new ResizeObserver(() => {
      if (field.getBoundingClientRect().width !== width) resize();
    });
    observer.observe(field, { box: 'border-box' });
    const fonts = field.ownerDocument.fonts;
    fonts?.addEventListener('loadingdone', resize);
    view.addEventListener('resize', resize);
    return () => {
      observer.disconnect();
      fonts?.removeEventListener('loadingdone', resize);
      view.removeEventListener('resize', resize);
    };
  }, [input, editable]);
}
