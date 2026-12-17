import { useCallback, useContext, type ReactNode, type RefObject } from 'react';
import { ServiceBodyVisibility } from '../routing/serviceBodyVisibility';
import { useViewArrival } from '../ui/arrivalMotion';
import { DocumentTitleScope } from '../ui/useDocumentTitle';
import './Services.css';

/** Visited portals keep their exact DOM and in-flight work while another portal is visible. */
export function ServiceBody({
  visible = true,
  focusRef,
  children,
}: {
  readonly visible?: boolean;
  readonly focusRef?: RefObject<HTMLDivElement | null>;
  readonly children: ReactNode;
}) {
  const parentVisible = useContext(ServiceBodyVisibility);
  const ref = useViewArrival<HTMLDivElement>('service', visible, false);
  const attach = useCallback(
    (element: HTMLDivElement | null) => {
      ref.current = element;
      if (focusRef) focusRef.current = element;
    },
    [focusRef, ref],
  );
  return (
    <div
      className="service-shell__body"
      hidden={!visible}
      ref={attach}
      tabIndex={focusRef ? -1 : undefined}
    >
      <ServiceBodyVisibility value={parentVisible && visible}>
        <DocumentTitleScope visible={visible}>{children}</DocumentTitleScope>
      </ServiceBodyVisibility>
    </div>
  );
}
