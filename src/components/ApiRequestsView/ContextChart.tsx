import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight } from "lucide-react";
import { Num } from "@/lib/format/Num";
import { useFormat } from "@/lib/format/useFormat";
import {
  axisTicks,
  fitColumns,
  groupTokens,
  KIND_LABELS,
  type ContextColumn,
  type ContextGroupId,
  type LabeledKind,
} from "./composition";

const HEIGHT = 200;
const MARGIN = { top: 8, right: 8, bottom: 20, left: 48 };
const PLOT_HEIGHT = HEIGHT - MARGIN.top - MARGIN.bottom;
/** The narrowest slot a column and its gap still read in. */
const MIN_SLOT = 4;
const MAX_BAR = 24;

const color = (id: ContextGroupId) => `var(--context-${id})`;

/** The width of an element, following its size. */
function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    setWidth(el.clientWidth);
    const observer = new ResizeObserver(() => setWidth(el.clientWidth));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return [ref, width] as const;
}

interface StackProps {
  column: ContextColumn;
  x: number;
  width: number;
  max: number;
}

/** One request's column: its groups stacked from the baseline. */
function Stack({ column, x, width, max }: StackProps) {
  let y = MARGIN.top + PLOT_HEIGHT;
  const groups = groupTokens(column.composition).filter((g) => g.tokens > 0);
  return (
    <>
      {groups.map((group, i) => {
        const height = (group.tokens / max) * PLOT_HEIGHT;
        y -= height;
        // The gap between segments gives way before a thin segment does.
        const gap = i === groups.length - 1 ? 0 : Math.min(2, height / 3);
        const r = i === groups.length - 1 ? Math.min(4, width / 2, height) : 0;
        const top = y + gap;
        const bottom = y + height;
        return (
          <path
            key={group.id}
            fill={color(group.id)}
            d={`M${x} ${bottom}V${top + r}q0 ${-r} ${r} ${-r}H${x + width - r}q${r} 0 ${r} ${r}V${bottom}Z`}
          />
        );
      })}
    </>
  );
}

/** The chart's legend and its numbers for one request. */
function Breakdown({ column }: { column: ContextColumn }) {
  const { t } = useTranslation();
  const fmt = useFormat();
  const { composition } = column;
  return (
    <table className="w-full text-caption tabular-nums">
      <caption className="text-left font-medium text-foreground pb-1">
        {t("messageViewer.apiView.request", { n: column.number })}
      </caption>
      <thead className="text-muted-foreground">
        <tr>
          <th scope="col" className="text-left font-normal">{t("messageViewer.apiView.composition.category")}</th>
          <th scope="col" className="text-right font-normal pl-3">{t("messageViewer.apiView.composition.tokens")}</th>
          <th scope="col" className="text-right font-normal pl-3">{t("messageViewer.apiView.composition.share")}</th>
        </tr>
      </thead>
      <tbody>
        {groupTokens(composition)
          .filter((group) => group.id !== "unidentified" || group.tokens > 0)
          .map((group) => (
            <tr key={group.id} className="align-baseline">
              <th scope="row" className="text-left font-normal">
                <span
                  aria-hidden
                  className="inline-block w-2 h-2 rounded-full mr-2"
                  style={{ backgroundColor: color(group.id) }}
                />
                {t(`messageViewer.apiView.composition.group.${group.id}`)}
                {group.parts.length > 1 && (
                  <span className="block pl-4 text-muted-foreground">
                    {group.parts.map((p, i) => (
                      <span key={p.kind} className="inline-block mr-1">
                        {t(KIND_LABELS[p.kind as LabeledKind])}{" "}
                        <Num>{fmt.tokens(p.tokens)}</Num>
                        {i < group.parts.length - 1 && " ·"}
                      </span>
                    ))}
                  </span>
                )}
              </th>
              <td className="text-right pl-3 text-foreground"><Num>{fmt.tokens(group.tokens)}</Num></td>
              <td className="text-right pl-3 text-muted-foreground">
                <Num>{fmt.percent(composition.total > 0 ? group.tokens / composition.total : 0)}</Num>
              </td>
            </tr>
          ))}
        <tr className="border-t border-border font-medium">
          <th scope="row" className="text-left font-medium">
            {composition.measured
              ? t("messageViewer.apiView.composition.total")
              : t("messageViewer.apiView.composition.totalEstimated")}
          </th>
          <td className="text-right pl-3"><Num>{fmt.tokens(composition.total)}</Num></td>
          <td />
        </tr>
      </tbody>
    </table>
  );
}

interface ContextChartProps {
  columns: ContextColumn[];
  onOpenRequest: (requestId: string) => void;
}

/** What filled the context of each request, over the session. */
export function ContextChart({ columns: all, onOpenRequest }: ContextChartProps) {
  const { t } = useTranslation();
  const fmt = useFormat();
  const [open, setOpen] = useState(true);
  const [ref, width] = useWidth();
  // The request the table shows; the last one until the reader picks another.
  const [activeId, setActiveId] = useState<string | null>(null);

  const plotWidth = Math.max(0, width - MARGIN.left - MARGIN.right);
  const { columns, perColumn } = useMemo(
    () => fitColumns(all, Math.floor(plotWidth / MIN_SLOT)),
    [all, plotWidth]
  );
  const ticks = useMemo(() => axisTicks(Math.max(...columns.map((c) => c.composition.total))), [columns]);
  const max = ticks[ticks.length - 1] || 1;
  const slot = Math.min(MAX_BAR + 2, plotWidth / columns.length);
  const bar = slot - (slot >= 8 ? 2 : 1);

  const found = columns.findIndex((c) => c.request.id === activeId);
  const active = found >= 0 ? found : columns.length - 1;
  const current = columns[active];

  const stacks = useMemo(
    () =>
      plotWidth > 0 &&
      columns.map((column, i) => (
        <Stack key={column.request.id} column={column} x={MARGIN.left + i * slot} width={bar} max={max} />
      )),
    [columns, slot, bar, max, plotWidth]
  );

  if (!current) return null;

  const pick = (index: number) =>
    setActiveId(columns[Math.max(0, Math.min(columns.length - 1, index))]!.request.id);
  const indexAt = (e: React.PointerEvent<SVGSVGElement>) =>
    Math.floor((e.clientX - e.currentTarget.getBoundingClientRect().left - MARGIN.left) / slot);
  const onKeyDown = (e: React.KeyboardEvent) => {
    const to = { ArrowLeft: active - 1, ArrowRight: active + 1, Home: 0, End: columns.length - 1 }[e.key];
    if (to != null) pick(to);
    else if (e.key === "Enter") onOpenRequest(current.request.id);
    else return;
    e.preventDefault();
  };
  const Chevron = open ? ChevronDown : ChevronRight;
  const y = (tokens: number) => MARGIN.top + PLOT_HEIGHT * (1 - tokens / max);

  return (
    <section className="rounded-md border border-border bg-card my-2 px-3 py-2">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex items-center gap-1 text-caption font-medium text-foreground"
        aria-expanded={open}
      >
        <Chevron className="w-3.5 h-3.5" />
        {t("messageViewer.apiView.composition.title")}
      </button>
      {open && (
        <div className="flex flex-wrap gap-x-6 gap-y-3 mt-2">
          <div className="flex-1 min-w-80">
            <div ref={ref}>
              <svg
                width="100%"
                height={HEIGHT}
                tabIndex={0}
                role="slider"
                aria-label={t("messageViewer.apiView.composition.chartLabel")}
                aria-valuemin={1}
                aria-valuemax={columns.length}
                aria-valuenow={active + 1}
                aria-valuetext={`${t("messageViewer.apiView.request", { n: current.number })}, ${fmt.tokens(current.composition.total)}`}
                className="block cursor-pointer"
                onPointerMove={(e) => pick(indexAt(e))}
                onClick={() => onOpenRequest(current.request.id)}
                onKeyDown={onKeyDown}
              >
                {ticks.map((tick) => (
                  <g key={tick}>
                    <line
                      x1={MARGIN.left}
                      x2={MARGIN.left + plotWidth}
                      y1={y(tick)}
                      y2={y(tick)}
                      stroke={tick === 0 ? "var(--border)" : "var(--chart-grid)"}
                    />
                    <text
                      x={MARGIN.left - 6}
                      y={y(tick)}
                      dy="0.32em"
                      textAnchor="end"
                      className="text-caption tabular-nums"
                      fill="var(--chart-axis)"
                    >
                      {fmt.tokens(tick)}
                    </text>
                  </g>
                ))}
                <rect
                  x={MARGIN.left + active * slot - 1}
                  y={MARGIN.top}
                  width={bar + 2}
                  height={PLOT_HEIGHT}
                  fill="var(--foreground)"
                  opacity={0.12}
                />
                {stacks}
                <text
                  x={MARGIN.left + active * slot + bar / 2}
                  y={HEIGHT - 5}
                  textAnchor={active * slot < 16 ? "start" : active * slot > plotWidth - 32 ? "end" : "middle"}
                  className="text-caption tabular-nums"
                  fill="var(--chart-axis)"
                >
                  #{current.number}
                </text>
              </svg>
            </div>
            <p className="text-caption text-muted-foreground mt-1">
              {t("messageViewer.apiView.composition.hint")}{" "}
              {perColumn > 1 && t("messageViewer.apiView.composition.grouped", { n: perColumn })}
            </p>
          </div>
          <div className="w-80 max-w-full">
            <Breakdown column={current} />
          </div>
        </div>
      )}
    </section>
  );
}
