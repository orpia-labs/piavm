import type {
  BacktestConfig,
  Bar,
  CheckSummary,
  DisasmResponse,
  ExecutionLimits,
  ExecutionResult,
  HLine,
  PiaVmWasmModule,
  SessionMeta,
  SourceLanguage,
  StepResponse,
  WasmPiaSessionHandle,
} from "./types.ts";

/** Stateful bar-by-bar streaming wrapper over a `WasmPiaSession` instance. */
export class PiaVmLiveSession {
  private readonly handle: WasmPiaSessionHandle;

  constructor(handle: WasmPiaSessionHandle) {
    this.handle = handle;
  }

  stepBar(bar: Bar): StepResponse {
    return JSON.parse(this.handle.step_bar(JSON.stringify(bar))) as StepResponse;
  }

  hlines(): HLine[] {
    return JSON.parse(this.handle.hlines_json()) as HLine[];
  }

  meta(): SessionMeta {
    return JSON.parse(this.handle.meta_json()) as SessionMeta;
  }

  free(): void {
    this.handle.free?.();
  }
}

/** High-level typed client over the `piavm-wasm` JSON bridge module. */
export class PiaVmClient {
  private readonly wasm: PiaVmWasmModule;

  constructor(wasm: PiaVmWasmModule) {
    this.wasm = wasm;
  }

  checkScript(source: string, language: SourceLanguage): CheckSummary {
    return JSON.parse(this.wasm.check_script(source, language)) as CheckSummary;
  }

  disasmScript(source: string, language: SourceLanguage): DisasmResponse {
    return JSON.parse(this.wasm.disasm_script(source, language)) as DisasmResponse;
  }

  runScript(
    source: string,
    language: SourceLanguage,
    bars: readonly Bar[],
    options?: {
      limits?: Partial<ExecutionLimits>;
      backtest?: Partial<BacktestConfig>;
    },
  ): ExecutionResult {
    const limitsJson = options?.limits ? JSON.stringify(options.limits) : undefined;
    const backtestJson = options?.backtest ? JSON.stringify(options.backtest) : undefined;
    return JSON.parse(
      this.wasm.run_script(source, language, JSON.stringify(bars), limitsJson, backtestJson),
    ) as ExecutionResult;
  }

  createSession(
    source: string,
    language: SourceLanguage,
    limits?: Partial<ExecutionLimits>,
  ): PiaVmLiveSession {
    const limitsJson = limits ? JSON.stringify(limits) : undefined;
    const handle = new this.wasm.WasmPiaSession(source, language, limitsJson);
    return new PiaVmLiveSession(handle);
  }
}
