#include "../../sdk/mql5/piavm_mql5.hpp"

using namespace piavm::mql5;

namespace {

CTrade g_trade;
EmaIndicator g_fast_ema(5);
EmaIndicator g_slow_ema(12);
PlotHandle g_fast_plot;
PlotHandle g_slow_plot;
double g_prev_fast = kEmptyValue;
double g_prev_slow = kEmptyValue;

int32_t OnInit() {
    piavm_set_meta_cstr("MQL5-Style EMA Cross EA", 1);
    g_fast_plot = RegisterPlot("Fast EMA (5)", "#2962ff");
    g_slow_plot = RegisterPlot("Slow EMA (12)", "#ff9800");
    return 0;
}

int32_t OnBar(int32_t /*bar_index*/) {
    const double curr_close = iClose(0);
    const double fast = g_fast_ema.Next(curr_close);
    const double slow = g_slow_ema.Next(curr_close);

    g_fast_plot.Set(fast);
    g_slow_plot.Set(slow);

    if (IsFinite(g_prev_fast) && IsFinite(g_prev_slow) && IsFinite(fast) && IsFinite(slow)) {
        if (g_prev_fast <= g_prev_slow && fast > slow) {
            g_trade.Buy(2.0, curr_close - 5.0, curr_close + 10.0, "MQL5 EMA Cross");
            Alert("Bullish EMA crossover (C++ MQL5-style guest)");
        } else if (g_prev_fast >= g_prev_slow && fast < slow) {
            g_trade.PositionClose("Bearish Cross");
        }
    }

    g_prev_fast = fast;
    g_prev_slow = slow;
    return 0;
}

void OnDeinit() {}

} // namespace

PIAVM_MQL5_EA(OnInit, OnBar, OnDeinit)
