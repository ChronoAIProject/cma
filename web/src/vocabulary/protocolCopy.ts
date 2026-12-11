// Keep the Wave 2 protocol sentinel vocabulary at the presentation boundary.
export const protocolCopy =
  /\b(?:chrono-llm-public|ornn-api|authority|cma\.agent\.live_gap|agent-events-v2|preference-applied|raw.error(?:_sentinel)?|idempotency|http \d{3})\b/i;
