import { describe, expect, it } from "vitest";
import type { ApiRequest, ContextComposition } from "@/types/apiView.types";
import { axisTicks, contextColumns, CONTEXT_GROUPS, fitColumns, groupTokens, type ContextColumn } from "./composition";

const composition = (total: number): ContextComposition => ({
  total,
  measured: true,
  parts: [{ kind: "tool_results", tokens: total }],
});
const column = (number: number, total: number): ContextColumn => ({
  request: { id: `r${number}` } as ApiRequest,
  number,
  composition: composition(total),
});

describe("groupTokens", () => {
  it("sums parts into their group and keeps the total", () => {
    const groups = groupTokens({
      total: 100,
      measured: true,
      parts: [
        { kind: "system_prompt", tokens: 10 },
        { kind: "tool_calls", tokens: 30 },
        { kind: "thinking", tokens: 60 },
      ],
    });
    expect(groups.map((g) => g.id)).toEqual(CONTEXT_GROUPS.map((g) => g.id));
    expect(groups.find((g) => g.id === "claude")).toEqual({
      id: "claude",
      tokens: 90,
      parts: [
        { kind: "tool_calls", tokens: 30 },
        { kind: "thinking", tokens: 60 },
      ],
    });
    expect(groups.reduce((sum, g) => sum + g.tokens, 0)).toBe(100);
  });
});

describe("contextColumns", () => {
  it("skips loose lines and requests without a composition", () => {
    const request = (id: string, c: ContextComposition | null) => ({ id, composition: c }) as ApiRequest;
    const columns = contextColumns([
      { kind: "request", request: request("a", null), number: 1, shapeChanged: false },
      { kind: "loose", lines: [] },
      { kind: "request", request: request("b", composition(5)), number: 2, shapeChanged: false },
    ]);
    expect(columns.map((c) => c.number)).toEqual([2]);
  });
});

describe("fitColumns", () => {
  it("keeps every request while they fit", () => {
    const all = [column(1, 5), column(2, 6)];
    expect(fitColumns(all, 2)).toEqual({ columns: all, perColumn: 1 });
  });

  it("shows a run by its largest request", () => {
    const all = [5, 9, 3, 4, 8].map((total, i) => column(i + 1, total));
    const { columns, perColumn } = fitColumns(all, 3);
    expect(perColumn).toBe(2);
    expect(columns.map((c) => c.number)).toEqual([2, 4, 5]);
  });
});

describe("axisTicks", () => {
  it("covers the maximum in round steps", () => {
    expect(axisTicks(137_000)).toEqual([0, 50_000, 100_000, 150_000]);
    expect(axisTicks(0)).toEqual([0]);
  });
});
