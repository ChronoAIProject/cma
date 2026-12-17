import { useLayoutEffect, type RefObject } from 'react';
import { useSystemTextSize } from '../theme/textSize';
import timeline from './TurnLayout.module.css';

const draftHeight = '--composer-draft-height';

function fitDraft(field: HTMLTextAreaElement) {
  if (field.value === '') {
    field.style.removeProperty(draftHeight);
    field.scrollTop = 0;
    return;
  }

  const measureClass = timeline.composerMeasure;
  if (!measureClass) throw new Error('Missing Composer measurement CSS class');
  const measure = field.ownerDocument.createElement('textarea');
  measure.className = measureClass;
  measure.style.width = `${field.getBoundingClientRect().width}px`;
  measure.value = field.value;
  field.after(measure);
  const height = measure.scrollHeight;
  measure.remove();
  field.style.setProperty(draftHeight, `${height}px`);
}

export function useComposerResize(inputRef: RefObject<HTMLTextAreaElement | null>, text: string) {
  const textSize = useSystemTextSize();
  useLayoutEffect(() => {
    const field = inputRef.current;
    if (field) fitDraft(field);
  }, [inputRef, text, textSize]);

  useLayoutEffect(() => {
    const field = inputRef.current;
    if (!field) return;
    let width = field.getBoundingClientRect().width;
    let frame: number | undefined;
    const requestFit = () => {
      if (frame !== undefined) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        fitDraft(field);
      });
    };
    const observer = new ResizeObserver(() => {
      const nextWidth = field.getBoundingClientRect().width;
      if (nextWidth === width) return;
      width = nextWidth;
      requestFit();
    });
    const fonts = field.ownerDocument.fonts;
    fonts?.addEventListener('loadingdone', requestFit);
    observer.observe(field);
    return () => {
      observer.disconnect();
      fonts?.removeEventListener('loadingdone', requestFit);
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [inputRef]);
}
