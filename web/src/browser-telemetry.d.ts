interface Window {
  __CMA_TERMINAL_OBSERVATION__?: boolean;
  cmaReportFatal?: (
    kind:
      'uncaught_error' | 'unhandled_rejection' | 'react_error' | 'resource_error' | 'chunk_error',
  ) => void;
}
