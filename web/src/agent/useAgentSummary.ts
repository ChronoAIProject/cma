import { useEffect, type Dispatch, type SetStateAction } from 'react';
import type { AgentDetail, AgentSummary } from '../api/types';
import type { AgentResourceState } from './controllerTypes';
import { sameAgent } from './status';
import { mergeRuntimeMetadata } from './runtimeMetadata';

/** Refresh navigation metadata without replacing the retained conversation. */
export function useAgentSummary(
  agentId: string | undefined,
  detail: AgentDetail | undefined,
  summary: AgentSummary | undefined,
  setState: Dispatch<SetStateAction<AgentResourceState>>,
) {
  useEffect(() => {
    if (summary === undefined || detail === undefined || summary.id !== agentId) return;
    let cancelled = false;
    // Reuse fresh tree metadata without reloading or replacing conversation history.
    queueMicrotask(() => {
      if (cancelled) return;
      setState((current) => {
        if (current.status !== 'ready' || !sameAgent(current.detail, summary)) return current;
        const summaryUpdatedAt = Date.parse(summary.updatedAt);
        const detailUpdatedAt = Date.parse(current.detail.updatedAt);
        if (!(summaryUpdatedAt >= detailUpdatedAt)) return current;
        const newer = summaryUpdatedAt > detailUpdatedAt;
        const status = newer ? summary.status : current.detail.status;
        const ownerTitle = summary.ownerTitle ?? current.detail.ownerTitle;
        const title =
          (newer || !current.detail.title?.trim()) && summary.title?.trim()
            ? summary.title
            : current.detail.title;
        const runtimeMetadata = mergeRuntimeMetadata(
          current.detail.runtimeMetadata,
          summary.runtimeMetadata,
        );
        if (
          current.detail.status === status &&
          current.detail.title === title &&
          current.detail.ownerTitle === ownerTitle &&
          current.detail.runtimeMetadata === runtimeMetadata
        )
          return current;
        return {
          ...current,
          detail: {
            ...current.detail,
            status,
            title,
            ownerTitle,
            runtimeMetadata,
            updatedAt: summary.updatedAt,
          },
        };
      });
    });
    return () => {
      cancelled = true;
    };
  }, [agentId, detail, summary, setState]);
}
