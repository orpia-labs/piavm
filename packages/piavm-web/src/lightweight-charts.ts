import type { Bar, ExecutionResult, HLine, Plot, Signal, StepResponse } from "./types.ts";

/** Mirrors TradingView Lightweight Charts v5 `LineStyle` enum numeric values. */
export enum LwcLineStyle {
  Solid = 0,
  Dotted = 1,
  Dashed = 2,
  LargeDashed = 3,
  SparseDotted = 4,
}

export interface LwcWhitespacePoint {
  time: number;
}

export interface LwcLineDataPoint {
  time: number;
  value: number;
}

export interface LwcCandlestickPoint {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
}

export interface LwcSeriesMarker {
  time: number;
  position: "aboveBar" | "belowBar" | "inBar";
  color: string;
  shape: "arrowUp" | "arrowDown" | "circle" | "square";
  text?: string;
}

export interface LwcPriceLineOptions {
  price: number;
  color: string;
  lineWidth: number;
  lineStyle: LwcLineStyle;
  axisLabelVisible: boolean;
  title?: string;
}

export interface LwcPriceLineLike {
  options?: () => unknown;
}

export interface LwcSeriesLike {
  setData(data: ReadonlyArray<LwcLineDataPoint | LwcWhitespacePoint | LwcCandlestickPoint>): void;
  update(point: LwcLineDataPoint | LwcWhitespacePoint | LwcCandlestickPoint): void;
  createPriceLine(options: LwcPriceLineOptions): LwcPriceLineLike;
  removePriceLine(line: LwcPriceLineLike): void;
}

export interface LwcPaneLike {
  setHeight?(height: number): void;
}

export interface LwcChartLike {
  addSeries(
    seriesType: unknown,
    options?: Record<string, unknown>,
    paneIndex?: number,
  ): LwcSeriesLike;
  removeSeries(series: LwcSeriesLike): void;
  panes?(): LwcPaneLike[];
}

export interface LwcMarkersPrimitiveLike {
  setMarkers(markers: LwcSeriesMarker[]): void;
  markers?(): LwcSeriesMarker[];
}

export interface LwcAdapterBindings {
  chart: LwcChartLike;
  candleSeries: LwcSeriesLike;
  lineSeriesType: unknown;
  createSeriesMarkers: (
    series: LwcSeriesLike,
    markers: LwcSeriesMarker[],
  ) => LwcMarkersPrimitiveLike;
  subPaneIndex?: number;
  subPaneHeight?: number;
}

const MS_THRESHOLD = 1e11;

/** Converts Unix seconds or milliseconds into integer UTC seconds (`UTCTimestamp`). */
export function toUtcSeconds(timestamp: number): number {
  const seconds = Math.abs(timestamp) >= MS_THRESHOLD ? timestamp / 1000 : timestamp;
  return Math.floor(seconds);
}

/** Maps PiaVM bars to ascending, unique Lightweight Charts v5 candlestick points. */
export function barsToLwcCandlesticks(bars: readonly Bar[]): LwcCandlestickPoint[] {
  const byTime = new Map<number, LwcCandlestickPoint>();
  for (const bar of bars) {
    const time = toUtcSeconds(bar.timestamp);
    byTime.set(time, {
      time,
      open: bar.open,
      high: bar.high,
      low: bar.low,
      close: bar.close,
    });
  }
  return Array.from(byTime.values()).sort((a, b) => a.time - b.time);
}

/**
 * Maps a PiaVM plot series to Lightweight Charts v5 line/whitespace points.
 * `null` and non-finite entries emit `{ time }` without a `value` property.
 */
export function plotToLwcLineData(
  plot: Plot,
  bars: readonly Bar[],
): Array<LwcLineDataPoint | LwcWhitespacePoint> {
  const len = Math.min(plot.values.length, bars.length);
  const byTime = new Map<number, LwcLineDataPoint | LwcWhitespacePoint>();
  for (let i = 0; i < len; i += 1) {
    const time = toUtcSeconds(bars[i].timestamp);
    const val = plot.values[i];
    if (typeof val === "number" && Number.isFinite(val)) {
      byTime.set(time, { time, value: val });
    } else {
      byTime.set(time, { time });
    }
  }
  return Array.from(byTime.values()).sort((a, b) => a.time - b.time);
}

/** Maps PiaVM signals to sorted Lightweight Charts v5 series markers. */
export function signalsToLwcMarkers(
  signals: readonly Signal[],
  validBarTimes?: ReadonlySet<number>,
): LwcSeriesMarker[] {
  const out: LwcSeriesMarker[] = [];
  for (const sig of signals) {
    const time = toUtcSeconds(sig.timestamp);
    if (validBarTimes && !validBarTimes.has(time)) {
      continue;
    }
    if (sig.action === "buy") {
      out.push({
        time,
        position: "belowBar",
        color: "#089981",
        shape: "arrowUp",
        text: sig.comment?.trim() || "BUY",
      });
    } else if (sig.action === "sell") {
      out.push({
        time,
        position: "aboveBar",
        color: "#f23645",
        shape: "arrowDown",
        text: sig.comment?.trim() || "SELL",
      });
    } else if (sig.action === "close") {
      out.push({
        time,
        position: "aboveBar",
        color: "#787b86",
        shape: "circle",
        text: sig.comment?.trim() || "CLOSE",
      });
    }
  }
  return out.sort((a, b) => a.time - b.time);
}

/** Maps PiaVM `HLine` declarations into dashed Lightweight Charts v5 price-line options. */
export function hlinesToLwcPriceLineOptions(hlines: readonly HLine[]): LwcPriceLineOptions[] {
  return hlines
    .filter((hline) => Number.isFinite(hline.value))
    .map((hline) => ({
      price: hline.value,
      color: hline.color || "#787b86",
      lineWidth: 1,
      lineStyle: LwcLineStyle.Dashed,
      axisLabelVisible: true,
      title: hline.title,
    }));
}

/**
 * Manages PiaVM plot series, horizontal price lines, and signal markers on a
 * TradingView Lightweight Charts v5 instance.
 */
export class PiaLwcOverlay {
  private readonly chart: LwcChartLike;
  private readonly candleSeries: LwcSeriesLike;
  private readonly lineSeriesType: unknown;
  private readonly createSeriesMarkers: LwcAdapterBindings["createSeriesMarkers"];
  private readonly subPaneIndex: number;
  private readonly subPaneHeight: number;

  private plotSeries: LwcSeriesLike[] = [];
  private priceLines: Array<{ owner: LwcSeriesLike; line: LwcPriceLineLike }> = [];
  private markersPrimitive: LwcMarkersPrimitiveLike | null = null;
  private currentMarkers: LwcSeriesMarker[] = [];

  constructor(bindings: LwcAdapterBindings) {
    this.chart = bindings.chart;
    this.candleSeries = bindings.candleSeries;
    this.lineSeriesType = bindings.lineSeriesType;
    this.createSeriesMarkers = bindings.createSeriesMarkers;
    this.subPaneIndex = bindings.subPaneIndex ?? 1;
    this.subPaneHeight = bindings.subPaneHeight ?? 140;
  }

  /** Replaces all rendered script plots, price lines, and markers from a batch run. */
  applyResult(result: ExecutionResult, bars: readonly Bar[]): void {
    this.clear();
    if (!result.success) {
      return;
    }

    const paneIndex = result.overlay ? 0 : this.subPaneIndex;
    for (const plot of result.plots) {
      const series = this.chart.addSeries(
        this.lineSeriesType,
        {
          title: plot.title,
          color: plot.color || "#2962ff",
          lineWidth: 2,
        },
        paneIndex,
      );
      series.setData(plotToLwcLineData(plot, bars));
      this.plotSeries.push(series);
    }

    if (!result.overlay && this.plotSeries.length > 0) {
      this.chart.panes?.()[paneIndex]?.setHeight?.(this.subPaneHeight);
    }

    const lineOwner = result.overlay
      ? this.candleSeries
      : (this.plotSeries[0] ?? this.candleSeries);
    for (const options of hlinesToLwcPriceLineOptions(result.hlines)) {
      const line = lineOwner.createPriceLine(options);
      this.priceLines.push({ owner: lineOwner, line });
    }

    const validTimes = new Set(bars.map((bar) => toUtcSeconds(bar.timestamp)));
    this.currentMarkers = signalsToLwcMarkers(result.signals, validTimes);
    this.syncMarkers();
  }

  /** Incrementally updates existing series and markers from a live `VmSession` step. */
  pushBarStep(step: StepResponse, bar: Bar): void {
    if (!step.ok) {
      return;
    }
    const time = toUtcSeconds(bar.timestamp);
    for (let i = 0; i < this.plotSeries.length; i += 1) {
      const value = step.plots[i];
      if (typeof value === "number" && Number.isFinite(value)) {
        this.plotSeries[i].update({ time, value });
      } else {
        this.plotSeries[i].update({ time });
      }
    }

    if (step.signals.length > 0) {
      const incoming = signalsToLwcMarkers(step.signals);
      if (incoming.length > 0) {
        this.currentMarkers = [...this.currentMarkers, ...incoming].sort((a, b) => a.time - b.time);
        this.syncMarkers();
      }
    }
  }

  /** Removes plotted series and price lines and clears markers without destroying the chart. */
  clear(): void {
    for (const entry of this.priceLines) {
      entry.owner.removePriceLine(entry.line);
    }
    this.priceLines = [];

    for (const series of this.plotSeries) {
      this.chart.removeSeries(series);
    }
    this.plotSeries = [];

    this.currentMarkers = [];
    if (this.markersPrimitive) {
      this.markersPrimitive.setMarkers([]);
    }
  }

  /** Alias for `clear()` releasing all owned overlays from the host chart. */
  dispose(): void {
    this.clear();
  }

  private syncMarkers(): void {
    if (!this.markersPrimitive) {
      this.markersPrimitive = this.createSeriesMarkers(this.candleSeries, this.currentMarkers);
    } else {
      this.markersPrimitive.setMarkers(this.currentMarkers);
    }
  }
}
