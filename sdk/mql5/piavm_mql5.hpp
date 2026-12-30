#ifndef PIAVM_MQL5_HPP
#define PIAVM_MQL5_HPP

#include "../cpp/piavm_guest.h"

namespace piavm::mql5 {

inline constexpr double kEmptyValue = __builtin_nan("");

inline bool IsFinite(double v) {
    return (v == v) && !__builtin_isinf(v);
}

inline int Bars() { return static_cast<int>(piavm_bar_count()); }
inline int64_t iTime(int shift = 0) { return piavm_bar_time(shift); }
inline double iOpen(int shift = 0) { return piavm_bar_open(shift); }
inline double iHigh(int shift = 0) { return piavm_bar_high(shift); }
inline double iLow(int shift = 0) { return piavm_bar_low(shift); }
inline double iClose(int shift = 0) { return piavm_bar_close(shift); }
inline double iVolume(int shift = 0) { return piavm_bar_volume(shift); }

struct PlotHandle {
    int32_t id = -1;
    void Set(double value) const { piavm_emit_plot(id, value); }
};

inline PlotHandle RegisterPlot(const char* title, const char* color) {
    return PlotHandle{piavm_register_plot_cstr(title, color)};
}

inline void HLine(double value, const char* title, const char* color) {
    piavm_emit_hline_cstr(value, title, color);
}

inline void Alert(const char* message) {
    piavm_alert_cstr(message);
}

class EmaIndicator {
public:
    explicit constexpr EmaIndicator(int period)
        : period_(period < 1 ? 1 : period), count_(0), sum_(0.0), value_(kEmptyValue) {}

    double Next(double input) {
        if (!IsFinite(input)) return Value();
        if (count_ < period_) {
            sum_ += input;
            ++count_;
            if (count_ == period_) {
                value_ = sum_ / static_cast<double>(period_);
                return value_;
            }
            return kEmptyValue;
        }
        const double alpha = 2.0 / (static_cast<double>(period_) + 1.0);
        value_ = (input - value_) * alpha + value_;
        return value_;
    }

    double Value() const { return count_ >= period_ ? value_ : kEmptyValue; }

private:
    int period_;
    int count_;
    double sum_;
    double value_;
};

class SmaIndicator {
public:
    explicit constexpr SmaIndicator(int period) : period_(period < 1 ? 1 : period) {}

    double Compute(int shift = 0) const {
        if (Bars() < shift + period_) return kEmptyValue;
        double sum = 0.0;
        for (int i = 0; i < period_; ++i) {
            const double v = iClose(shift + i);
            if (!IsFinite(v)) return kEmptyValue;
            sum += v;
        }
        return sum / static_cast<double>(period_);
    }

private:
    int period_;
};

class RsiIndicator {
public:
    explicit constexpr RsiIndicator(int period)
        : period_(period < 1 ? 1 : period),
          count_(0),
          has_prev_(false),
          prev_close_(0.0),
          gain_sum_(0.0),
          loss_sum_(0.0),
          avg_gain_(0.0),
          avg_loss_(0.0),
          value_(kEmptyValue) {}

    double Next(double close_price) {
        if (!IsFinite(close_price)) return Value();
        if (!has_prev_) {
            prev_close_ = close_price;
            has_prev_ = true;
            return kEmptyValue;
        }
        const double delta = close_price - prev_close_;
        prev_close_ = close_price;
        const double gain = delta > 0.0 ? delta : 0.0;
        const double loss = delta < 0.0 ? -delta : 0.0;

        if (count_ < period_) {
            gain_sum_ += gain;
            loss_sum_ += loss;
            ++count_;
            if (count_ == period_) {
                avg_gain_ = gain_sum_ / static_cast<double>(period_);
                avg_loss_ = loss_sum_ / static_cast<double>(period_);
                value_ = ComputeRsi(avg_gain_, avg_loss_);
                return value_;
            }
            return kEmptyValue;
        }
        const double p = static_cast<double>(period_);
        avg_gain_ = ((avg_gain_ * (p - 1.0)) + gain) / p;
        avg_loss_ = ((avg_loss_ * (p - 1.0)) + loss) / p;
        value_ = ComputeRsi(avg_gain_, avg_loss_);
        return value_;
    }

    double Value() const { return count_ >= period_ ? value_ : kEmptyValue; }

private:
    static double ComputeRsi(double gain, double loss) {
        if (loss == 0.0) return 100.0;
        const double rs = gain / loss;
        return 100.0 - (100.0 / (1.0 + rs));
    }

    int period_;
    int count_;
    bool has_prev_;
    double prev_close_;
    double gain_sum_;
    double loss_sum_;
    double avg_gain_;
    double avg_loss_;
    double value_;
};

class CTrade {
public:
    void Buy(double volume, double sl = kEmptyValue, double tp = kEmptyValue,
             const char* comment = nullptr) const {
        piavm_buy(volume, sl, tp, comment);
    }

    void Sell(double volume, double sl = kEmptyValue, double tp = kEmptyValue,
              const char* comment = nullptr) const {
        piavm_sell(volume, sl, tp, comment);
    }

    void PositionClose(const char* comment = nullptr) const {
        piavm_close(comment);
    }

    void PositionModify(double sl, double tp) const {
        piavm_update_bracket(sl, tp);
    }
};

} // namespace piavm::mql5

#define PIAVM_MQL5_EA(on_init_fn, on_bar_fn, on_deinit_fn)            \
    extern "C" {                                                      \
    PIAVM_EXPORT("piavm_abi_version") int32_t piavm_abi_version() {   \
        return PIAVM_ABI_VERSION;                                     \
    }                                                                 \
    PIAVM_EXPORT("piavm_init") int32_t piavm_init() {                 \
        return (on_init_fn)();                                        \
    }                                                                 \
    PIAVM_EXPORT("piavm_on_bar") int32_t piavm_on_bar(int32_t idx) {  \
        return (on_bar_fn)(idx);                                      \
    }                                                                 \
    PIAVM_EXPORT("piavm_on_deinit") void piavm_on_deinit() {          \
        (on_deinit_fn)();                                             \
    }                                                                 \
    }

#endif // PIAVM_MQL5_HPP
