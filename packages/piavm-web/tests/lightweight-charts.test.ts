import { describe, expect, test } from "bun:test";
import {
  LwcLineStyle,
  PiaLwcOverlay,
  PiaVmClient,
  barsToLwcCandlesticks,
  hlinesToLwcPriceLineOptions,
  plotToLwcLineData,
  signalsToLwcMarkers,
  toUtcSeconds,
  type Bar,
  type ExecutionResult,
  type LwcChartLike,
  type LwcMarkersPrimitiveLike,
  type LwcPriceLineLike,
  type LwcPriceLineOptions,
  type LwcSeriesLike,
  type LwcSeriesMarker,
  type PiaVmWasmModule,
} from "../src/index.ts";

class MockSeries implements LwcSeriesLike {
  setDataCalls: unknown[][] = [];
  updateCalls: unknown[] = [];
  createdPriceLines: LwcPriceLineOptions[] = [];
  removedPriceLines: LwcPriceLineLike[] = [];

  setData(data: ReadonlyArray<unknown>): void {
    this.setDataCalls.push([...data]);
  }

  update(point: unknown): void {
    this.updateCalls.push(point);
  }

  createPriceLine(options: LwcPriceLineOptions): LwcPriceLineLike {
    this.createdPriceLines.push(options);
    return { options: () => options };
  }

  removePriceLine(line: LwcPriceLineLike): void {
    this.removedPriceLines.push(line);
  }
}

class MockChart implements LwcChartLike {
  added: Array<{ seriesType: unknown; options?: Record<string, unknown>; paneIndex?: number; series: MockSeries }> = [];
  removed: LwcSeriesLike[] = [];
  paneHeights: Record<number, number> = {};

  addSeries(seriesType: unknown, options?: Record<string, unknown>, paneIndex?: number): LwcSeriesLike {
    const series = new MockSeries();
    this.added.push({ seriesType, options, paneIndex, series });
    return series;
  }

  removeSeries(series: LwcSeriesLike): void {
    this.removed.push(series);
  }

  panes() {
    return [0, 1].map((idx) => ({
      setHeight: (h: number) => {
        this.paneHeights[idx] = h;
      },
    }));
  }
}

const sampleBars: Bar[] = [
  { timestamp: 1700000000, open: 100, high: 102, low: 99, close: 101, volume: 1000 },
  { timestamp: 1700003600000, open: 101, high: 104, low: 100, close: 103, volume: 1100 },
  { timestamp: 1700007200, open: 103, high: 105, low: 102, close: 104, volume: 1200 },
];

describe("Lightweight Charts v5 helpers", () => {
  test("toUtcSeconds normalizes seconds and milliseconds", () => {
    expect(toUtcSeconds(1700000000)).toBe(1700000000);
    expect(toUtcSeconds(1700003600000)).toBe(1700003600);
    expect(toUtcSeconds(1700003600999)).toBe(1700003600);
  });

  test("plotToLwcLineData emits whitespace objects without value key for nulls", () => {
    const points = plotToLwcLineData(
      { title: "EMA", color: "#2962ff", values: [null, 102.5, Number.NaN] },
      sampleBars,
    );
    expect(points).toHaveLength(3);
    expect("value" in points[0]).toBe(false);
    expect(points[0]).toEqual({ time: 1700000000 });
    expect(points[1]).toEqual({ time: 1700003600, value: 102.5 });
    expect("value" in points[2]).toBe(false);
  });

  test("signalsToLwcMarkers maps actions, sorts ascending, and filters misaligned times", () => {
    const valid = new Set(barsToLwcCandlesticks(sampleBars).map((b) => b.time));
    const markers = signalsToLwcMarkers(
      [
        { index: 2, timestamp: 1700007200, action: "sell", qty: 1, price: 104 },
        { index: 0, timestamp: 1700000000, action: "buy", qty: 1, price: 101, comment: "Long" },
        { index: 9, timestamp: 1799999999, action: "buy", qty: 1, price: 99 },
        { index: 1, timestamp: 1700003600000, action: "close", qty: 1, price: 103 },
      ],
      valid,
    );
    expect(markers).toEqual([
      { time: 1700000000, position: "belowBar", color: "#089981", shape: "arrowUp", text: "Long" },
      { time: 1700003600, position: "aboveBar", color: "#787b86", shape: "circle", text: "CLOSE" },
      { time: 1700007200, position: "aboveBar", color: "#f23645", shape: "arrowDown", text: "SELL" },
    ]);
  });

  test("hlinesToLwcPriceLineOptions uses dashed LwcLineStyle", () => {
    const lines = hlinesToLwcPriceLineOptions([
      { title: "Overbought", value: 70, color: "#f23645" },
      { title: "Invalid", value: Number.NaN, color: "#000000" },
    ]);
    expect(lines).toEqual([
      {
        price: 70,
        color: "#f23645",
        lineWidth: 1,
        lineStyle: LwcLineStyle.Dashed,
        axisLabelVisible: true,
        title: "Overbought",
      },
    ]);
  });
});

describe("PiaLwcOverlay lifecycle", () => {
  test("renders overlay and sub-pane scripts, streams updates, and disposes cleanly", () => {
    const chart = new MockChart();
    const candleSeries = new MockSeries();
    const lineSeriesType = Symbol("LineSeries");
    let capturedMarkers: LwcSeriesMarker[] = [];
    let createCalls = 0;

    const createSeriesMarkers = (_series: LwcSeriesLike, markers: LwcSeriesMarker[]): LwcMarkersPrimitiveLike => {
      createCalls += 1;
      capturedMarkers = [...markers];
      return {
        setMarkers: (next) => {
          capturedMarkers = [...next];
        },
        markers: () => capturedMarkers,
      };
    };

    const overlay = new PiaLwcOverlay({
      chart,
      candleSeries,
      lineSeriesType,
      createSeriesMarkers,
      subPaneIndex: 1,
      subPaneHeight: 160,
    });

    const emaOverlayResult: ExecutionResult = {
      success: true,
      title: "EMA Cross",
      overlay: true,
      diagnostics: [],
      plots: [
        { title: "Fast EMA", color: "#2962ff", values: [null, 101, 102] },
        { title: "Slow EMA", color: "#ff9800", values: [null, null, 100.5] },
      ],
      hlines: [{ title: "Pivot", value: 100, color: "#787b86" }],
      signals: [{ index: 0, timestamp: 1700000000, action: "buy", qty: 1, price: 101 }],
      alerts: [],
      backtest: null,
      metrics: { total_instructions: 10, bars_processed: 3, compile_time_us: 1, exec_time_us: 1 },
    };

    overlay.applyResult(emaOverlayResult, sampleBars);
    expect(chart.added).toHaveLength(2);
    expect(chart.added[0].paneIndex).toBe(0);
    expect(candleSeries.createdPriceLines).toHaveLength(1);
    expect(createCalls).toBe(1);
    expect(capturedMarkers).toHaveLength(1);

    const rsiSubPaneResult: ExecutionResult = {
      ...emaOverlayResult,
      title: "RSI Mean Reversion",
      overlay: false,
      plots: [{ title: "RSI", color: "#9c27b0", values: [null, 45, 72] }],
      hlines: [
        { title: "Overbought", value: 70, color: "#f23645" },
        { title: "Oversold", value: 30, color: "#089981" },
      ],
      signals: [{ index: 2, timestamp: 1700007200, action: "sell", qty: 1, price: 104 }],
    };

    overlay.applyResult(rsiSubPaneResult, sampleBars);
    expect(chart.removed).toHaveLength(2);
    expect(candleSeries.removedPriceLines).toHaveLength(1);
    const subSeries = chart.added[2].series;
    expect(chart.added[2].paneIndex).toBe(1);
    expect(chart.paneHeights[1]).toBe(160);
    expect(subSeries.createdPriceLines).toHaveLength(2);
    expect(createCalls).toBe(1);
    expect(capturedMarkers).toHaveLength(1);
    expect(capturedMarkers[0].shape).toBe("arrowDown");

    const setDataCountBefore = subSeries.setDataCalls.length;
    overlay.pushBarStep(
      {
        ok: true,
        bar_index: 3,
        plots: [68],
        signals: [{ index: 3, timestamp: 1700010800, action: "buy", qty: 1, price: 103 }],
        alerts: [],
        instructions: 20,
      },
      { timestamp: 1700010800, open: 104, high: 104, low: 102, close: 103, volume: 900 },
    );
    expect(subSeries.setDataCalls.length).toBe(setDataCountBefore);
    expect(subSeries.updateCalls).toEqual([{ time: 1700010800, value: 68 }]);
    expect(capturedMarkers).toHaveLength(2);

    overlay.dispose();
    expect(chart.removed).toHaveLength(3);
    expect(subSeries.removedPriceLines).toHaveLength(2);
    expect(capturedMarkers).toEqual([]);
  });
});

describe("PiaVmClient", () => {
  test("invokes wasm module methods and live session wrapper", () => {
    const mockWasm: PiaVmWasmModule = {
      check_script: () =>
        JSON.stringify({
          ok: true,
          title: "EMA",
          overlay: true,
          language: "pia",
          instruction_count: 10,
          function_count: 0,
          var_count: 2,
          ta_slot_count: 2,
          plot_count: 2,
          diagnostics: [],
        }),
      disasm_script: () => JSON.stringify({ ok: true, disassembly: "main:", diagnostics: [] }),
      run_script: () =>
        JSON.stringify({
          success: true,
          title: "EMA",
          overlay: true,
          diagnostics: [],
          plots: [],
          hlines: [],
          signals: [],
          alerts: [],
          backtest: null,
          metrics: { total_instructions: 10, bars_processed: 3, compile_time_us: 1, exec_time_us: 1 },
        }),
      run_request: () => "{}",
      WasmPiaSession: class {
        step_bar() {
          return JSON.stringify({
            ok: true,
            bar_index: 0,
            plots: [101],
            signals: [],
            alerts: [],
            instructions: 5,
          });
        }
        hlines_json() {
          return JSON.stringify([{ title: "Midline", value: 50, color: "#787b86" }]);
        }
        meta_json() {
          return JSON.stringify({
            title: "RSI",
            overlay: false,
            plot_specs: [{ title: "RSI", color: "#9c27b0" }],
          });
        }
      },
    };

    const client = new PiaVmClient(mockWasm);
    expect(client.checkScript("x = close", "pia").ok).toBe(true);
    expect(client.disasmScript("x = close", "pia").disassembly).toBe("main:");
    expect(client.runScript("x = close", "pia", sampleBars).success).toBe(true);

    const session = client.createSession("x = close", "pine");
    expect(session.meta().overlay).toBe(false);
    expect(session.stepBar(sampleBars[0]).plots).toEqual([101]);
    expect(session.hlines()).toHaveLength(1);
    session.free();
  });
});
