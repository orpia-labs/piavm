#ifndef PIAVM_GUEST_H
#define PIAVM_GUEST_H

#include <stdint.h>

#define PIAVM_ABI_VERSION 1

#define PIAVM_ACTION_BUY 0
#define PIAVM_ACTION_SELL 1
#define PIAVM_ACTION_CLOSE 2
#define PIAVM_ACTION_UPDATE_BRACKET 3

#if defined(__wasm__)
#define PIAVM_IMPORT(name) __attribute__((import_module("piavm"), import_name(name)))
#define PIAVM_EXPORT(name) __attribute__((export_name(name)))
#else
#define PIAVM_IMPORT(name)
#define PIAVM_EXPORT(name)
#endif

#ifdef __cplusplus
extern "C" {
#endif

PIAVM_IMPORT("set_meta")
void piavm_set_meta(const char* title_ptr, int32_t title_len, int32_t overlay);

PIAVM_IMPORT("register_plot")
int32_t piavm_register_plot(const char* title_ptr, int32_t title_len,
                            const char* color_ptr, int32_t color_len);

PIAVM_IMPORT("emit_hline")
void piavm_emit_hline(double value,
                      const char* title_ptr, int32_t title_len,
                      const char* color_ptr, int32_t color_len);

PIAVM_IMPORT("bar_count")
int32_t piavm_bar_count(void);

PIAVM_IMPORT("bar_time")
int64_t piavm_bar_time(int32_t offset);

PIAVM_IMPORT("bar_open")
double piavm_bar_open(int32_t offset);

PIAVM_IMPORT("bar_high")
double piavm_bar_high(int32_t offset);

PIAVM_IMPORT("bar_low")
double piavm_bar_low(int32_t offset);

PIAVM_IMPORT("bar_close")
double piavm_bar_close(int32_t offset);

PIAVM_IMPORT("bar_volume")
double piavm_bar_volume(int32_t offset);

PIAVM_IMPORT("emit_plot")
void piavm_emit_plot(int32_t plot_id, double value);

PIAVM_IMPORT("emit_signal")
void piavm_emit_signal(int32_t action, double qty, double stop_loss, double take_profit,
                       const char* comment_ptr, int32_t comment_len);

PIAVM_IMPORT("emit_alert")
void piavm_emit_alert(const char* msg_ptr, int32_t msg_len);

static inline int32_t piavm_cstr_len(const char* s) {
    if (!s) return 0;
    int32_t n = 0;
    while (s[n] != '\0') ++n;
    return n;
}

static inline void piavm_set_meta_cstr(const char* title, int32_t overlay) {
    piavm_set_meta(title, piavm_cstr_len(title), overlay);
}

static inline int32_t piavm_register_plot_cstr(const char* title, const char* color) {
    return piavm_register_plot(title, piavm_cstr_len(title), color, piavm_cstr_len(color));
}

static inline void piavm_emit_hline_cstr(double value, const char* title, const char* color) {
    piavm_emit_hline(value, title, piavm_cstr_len(title), color, piavm_cstr_len(color));
}

static inline void piavm_buy(double qty, double stop_loss, double take_profit, const char* comment) {
    piavm_emit_signal(PIAVM_ACTION_BUY, qty, stop_loss, take_profit, comment, piavm_cstr_len(comment));
}

static inline void piavm_sell(double qty, double stop_loss, double take_profit, const char* comment) {
    piavm_emit_signal(PIAVM_ACTION_SELL, qty, stop_loss, take_profit, comment, piavm_cstr_len(comment));
}

static inline void piavm_close(const char* comment) {
    piavm_emit_signal(PIAVM_ACTION_CLOSE, 0.0, __builtin_nan(""), __builtin_nan(""),
                      comment, piavm_cstr_len(comment));
}

static inline void piavm_update_bracket(double stop_loss, double take_profit) {
    piavm_emit_signal(PIAVM_ACTION_UPDATE_BRACKET, 0.0, stop_loss, take_profit, 0, 0);
}

static inline void piavm_alert_cstr(const char* message) {
    piavm_emit_alert(message, piavm_cstr_len(message));
}

#ifdef __cplusplus
}
#endif

#endif /* PIAVM_GUEST_H */
