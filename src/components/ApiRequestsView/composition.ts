import type { ApiRequest, ContextComposition, ContextKind } from "@/types/apiView.types";
import type { TimelineItem } from "./timeline";

/**
 * What the chart stacks, bottom to top. `kinds` are the parts a group sums;
 * colours are fixed to the group (see `--context-*` in index.css).
 */
export const CONTEXT_GROUPS = [
  { id: "system", kinds: ["system_prompt"] },
  { id: "tools", kinds: ["tools", "mcp_instructions"] },
  { id: "instructions", kinds: ["instructions"] },
  { id: "skills", kinds: ["skills", "agents"] },
  { id: "reminders", kinds: ["hooks", "reminders"] },
  { id: "user", kinds: ["user_prompt", "files"] },
  { id: "results", kinds: ["tool_results"] },
  { id: "claude", kinds: ["assistant_text", "tool_calls", "thinking", "summary"] },
  { id: "unidentified", kinds: ["unidentified"] },
] as const satisfies readonly { id: string; kinds: readonly ContextKind[] }[];

export type ContextGroupId = (typeof CONTEXT_GROUPS)[number]["id"];

/** Names of the parts shown under a group that has more than one. */
export const KIND_LABELS = {
  tools: "messageViewer.apiView.composition.kind.tools",
  mcp_instructions: "messageViewer.apiView.composition.kind.mcp_instructions",
  skills: "messageViewer.apiView.composition.kind.skills",
  agents: "messageViewer.apiView.composition.kind.agents",
  hooks: "messageViewer.apiView.composition.kind.hooks",
  reminders: "messageViewer.apiView.composition.kind.reminders",
  user_prompt: "messageViewer.apiView.composition.kind.user_prompt",
  files: "messageViewer.apiView.composition.kind.files",
  assistant_text: "messageViewer.apiView.composition.kind.assistant_text",
  tool_calls: "messageViewer.apiView.composition.kind.tool_calls",
  thinking: "messageViewer.apiView.composition.kind.thinking",
  summary: "messageViewer.apiView.composition.kind.summary",
} as const satisfies Partial<Record<ContextKind, string>>;

/** A kind that can share its group with another. */
export type LabeledKind = keyof typeof KIND_LABELS;

export interface GroupTokens {
  id: ContextGroupId;
  tokens: number;
  /** The non-empty parts of the group, in group order. */
  parts: { kind: ContextKind; tokens: number }[];
}

export function groupTokens(composition: ContextComposition): GroupTokens[] {
  const byKind = new Map(composition.parts.map((p) => [p.kind, p.tokens]));
  return CONTEXT_GROUPS.map(({ id, kinds }) => {
    const parts = kinds
      .map((kind) => ({ kind, tokens: byKind.get(kind) ?? 0 }))
      .filter((p) => p.tokens > 0);
    return { id, parts, tokens: parts.reduce((sum, p) => sum + p.tokens, 0) };
  });
}

export interface ContextColumn {
  request: ApiRequest;
  number: number;
  composition: ContextComposition;
}

export function contextColumns(timeline: TimelineItem[]): ContextColumn[] {
  return timeline.flatMap((item) =>
    item.kind === "request" && item.request.composition
      ? [{ request: item.request, number: item.number, composition: item.request.composition }]
      : []
  );
}

/**
 * At most `max` columns. A run that shares a column is shown by its largest
 * request, so every column is a real request and no peak is lost.
 */
export function fitColumns(columns: ContextColumn[], max: number): { columns: ContextColumn[]; perColumn: number } {
  const perColumn = Math.max(1, Math.ceil(columns.length / Math.max(1, max)));
  if (perColumn === 1) return { columns, perColumn };
  const fitted: ContextColumn[] = [];
  for (let i = 0; i < columns.length; i += perColumn) {
    const run = columns.slice(i, i + perColumn);
    fitted.push(run.reduce((a, b) => (b.composition.total > a.composition.total ? b : a)));
  }
  return { columns: fitted, perColumn };
}

/** Round axis values from 0 up to at least `max`. */
export function axisTicks(max: number, count = 4): number[] {
  if (max <= 0) return [0];
  const rough = max / count;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= rough) ?? rough;
  const ticks = [0];
  while (ticks[ticks.length - 1]! < max) ticks.push(ticks.length * step);
  return ticks;
}
