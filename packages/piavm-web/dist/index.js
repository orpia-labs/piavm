// src/lightweight-charts.ts
var LwcLineStyle;
((LwcLineStyle2) => {
  LwcLineStyle2[LwcLineStyle2["Solid"] = 0] = "Solid";
  LwcLineStyle2[LwcLineStyle2["Dotted"] = 1] = "Dotted";
  LwcLineStyle2[LwcLineStyle2["Dashed"] = 2] = "Dashed";
  LwcLineStyle2[LwcLineStyle2["LargeDashed"] = 3] = "LargeDashed";
  LwcLineStyle2[LwcLineStyle2["SparseDotted"] = 4] = "SparseDotted";
})(LwcLineStyle ||= {});
var MS_THRESHOLD = 100000000000;
function toUtcSeconds(timestamp) {
  const seconds = Math.abs(timestamp) >= MS_THRESHOLD ? timestamp / 1000 : timestamp;
  return Math.floor(seconds);
}
function barsToLwcCandlesticks(bars) {
  const byTime = new Map;
  for (const bar of bars) {
    const time = toUtcSeconds(bar.timestamp);
    byTime.set(time, {
      time,
      open: bar.open,
      high: bar.high,
      low: bar.low,
      close: bar.close
    });
  }
  return Array.from(byTime.values()).sort((a, b) => a.time - b.time);
}
function plotToLwcLineData(plot, bars) {
  const len = Math.min(plot.values.length, bars.length);
  const byTime = new Map;
  for (let i = 0;i < len; i += 1) {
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
function signalsToLwcMarkers(signals, validBarTimes) {
  const out = [];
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
        text: sig.comment?.trim() || "BUY"
      });
    } else if (sig.action === "sell") {
      out.push({
        time,
        position: "aboveBar",
        color: "#f23645",
        shape: "arrowDown",
        text: sig.comment?.trim() || "SELL"
      });
    } else if (sig.action === "close") {
      out.push({
        time,
        position: "aboveBar",
        color: "#787b86",
        shape: "circle",
        text: sig.comment?.trim() || "CLOSE"
      });
    }
  }
  return out.sort((a, b) => a.time - b.time);
}
function hlinesToLwcPriceLineOptions(hlines) {
  return hlines.filter((hline) => Number.isFinite(hline.value)).map((hline) => ({
    price: hline.value,
    color: hline.color || "#787b86",
    lineWidth: 1,
    lineStyle: 2 /* Dashed */,
    axisLabelVisible: true,
    title: hline.title
  }));
}

class PiaLwcOverlay {
  chart;
  candleSeries;
  lineSeriesType;
  createSeriesMarkers;
  subPaneIndex;
  subPaneHeight;
  plotSeries = [];
  priceLines = [];
  markersPrimitive = null;
  currentMarkers = [];
  constructor(bindings) {
    this.chart = bindings.chart;
    this.candleSeries = bindings.candleSeries;
    this.lineSeriesType = bindings.lineSeriesType;
    this.createSeriesMarkers = bindings.createSeriesMarkers;
    this.subPaneIndex = bindings.subPaneIndex ?? 1;
    this.subPaneHeight = bindings.subPaneHeight ?? 140;
  }
  applyResult(result, bars) {
    this.clear();
    if (!result.success) {
      return;
    }
    const paneIndex = result.overlay ? 0 : this.subPaneIndex;
    for (const plot of result.plots) {
      const series = this.chart.addSeries(this.lineSeriesType, {
        title: plot.title,
        color: plot.color || "#2962ff",
        lineWidth: 2
      }, paneIndex);
      series.setData(plotToLwcLineData(plot, bars));
      this.plotSeries.push(series);
    }
    if (!result.overlay && this.plotSeries.length > 0) {
      this.chart.panes?.()[paneIndex]?.setHeight?.(this.subPaneHeight);
    }
    const lineOwner = result.overlay ? this.candleSeries : this.plotSeries[0] ?? this.candleSeries;
    for (const options of hlinesToLwcPriceLineOptions(result.hlines)) {
      const line = lineOwner.createPriceLine(options);
      this.priceLines.push({ owner: lineOwner, line });
    }
    const validTimes = new Set(bars.map((bar) => toUtcSeconds(bar.timestamp)));
    this.currentMarkers = signalsToLwcMarkers(result.signals, validTimes);
    this.syncMarkers();
  }
  pushBarStep(step, bar) {
    if (!step.ok) {
      return;
    }
    const time = toUtcSeconds(bar.timestamp);
    for (let i = 0;i < this.plotSeries.length; i += 1) {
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
  clear() {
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
  dispose() {
    this.clear();
  }
  syncMarkers() {
    if (!this.markersPrimitive) {
      this.markersPrimitive = this.createSeriesMarkers(this.candleSeries, this.currentMarkers);
    } else {
      this.markersPrimitive.setMarkers(this.currentMarkers);
    }
  }
}
// src/client.ts
class PiaVmLiveSession {
  handle;
  constructor(handle) {
    this.handle = handle;
  }
  stepBar(bar) {
    return JSON.parse(this.handle.step_bar(JSON.stringify(bar)));
  }
  hlines() {
    return JSON.parse(this.handle.hlines_json());
  }
  meta() {
    return JSON.parse(this.handle.meta_json());
  }
  free() {
    this.handle.free?.();
  }
}

class PiaVmClient {
  wasm;
  constructor(wasm) {
    this.wasm = wasm;
  }
  checkScript(source, language) {
    return JSON.parse(this.wasm.check_script(source, language));
  }
  disasmScript(source, language) {
    return JSON.parse(this.wasm.disasm_script(source, language));
  }
  runScript(source, language, bars, options) {
    const limitsJson = options?.limits ? JSON.stringify(options.limits) : undefined;
    const backtestJson = options?.backtest ? JSON.stringify(options.backtest) : undefined;
    return JSON.parse(this.wasm.run_script(source, language, JSON.stringify(bars), limitsJson, backtestJson));
  }
  createSession(source, language, limits) {
    const limitsJson = limits ? JSON.stringify(limits) : undefined;
    const handle = new this.wasm.WasmPiaSession(source, language, limitsJson);
    return new PiaVmLiveSession(handle);
  }
}
export {
  LwcLineStyle,
  PiaLwcOverlay,
  PiaVmClient,
  PiaVmLiveSession,
  barsToLwcCandlesticks,
  hlinesToLwcPriceLineOptions,
  plotToLwcLineData,
  signalsToLwcMarkers,
  toUtcSeconds
};
