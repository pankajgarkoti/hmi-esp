#pragma once

/* hmi_radio — zero-purchase radio component for the RLCD board.
 *
 * Two receivers, no new hardware:
 *  1. Wi-Fi 2.4 GHz channel occupancy from esp_wifi scan records.
 *  2. VLF long-wire sferic detector on ADC1_CH1 (GPIO2 + breadboard wire).
 *
 * Threading: scan aggregation runs on the caller's (scan task) context;
 * the VLF sampling task owns the vlf state. The ring buffer + latest
 * snapshot use a mutex; the sample loop itself does no allocation and
 * takes no locks on the fast path except a short critical section when
 * publishing a committed snapshot / firing the callback pointer copy.
 */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HMI_RADIO_CH_MIN   1
#define HMI_RADIO_CH_MAX   13
#define HMI_RADIO_RING_LEN 8
/* Bounded envelope window used for the adaptive threshold (streaming
 * approximation of the host prototype's whole-buffer mean+std). */
#define HMI_RADIO_ENV_WIN  512

/* One aggregated channel: AP count + best (least-negative) RSSI. */
typedef struct {
    uint8_t count;
    int8_t  best_rssi; /* dBm; -127 == no observation */
} hmi_radio_chan_t;

typedef struct {
    hmi_radio_chan_t ch[HMI_RADIO_CH_MAX + 1]; /* index 1..13, [0] unused */
    uint32_t total_aps;
    uint32_t sferics; /* cumulative sferic detections */
    uint64_t seq;
} hmi_radio_snapshot_t;

/* Scratch accumulator: one scan aggregates here, then commits. */
typedef struct {
    hmi_radio_snapshot_t acc;
} hmi_radio_scan_t;

typedef void (*hmi_radio_sferic_cb_t)(uint64_t ts_ms, float peak, void *ctx);

typedef struct {
    float sample_rate_hz;   /* e.g. 20000 */
    float hp_cutoff_hz;     /* e.g. 3000: kills 50 Hz hum */
    float env_tau_s;        /* e.g. 0.004 envelope time constant */
    float thresh_k;         /* e.g. 6.0 std-deviations above mean */
    uint32_t refractory_ms; /* e.g. 150 */
} hmi_radio_vlf_config_t;

/* Streaming VLF detector state. All memory owned here; no malloc in loop. */
typedef struct {
    hmi_radio_vlf_config_t cfg;
    float hp_a;             /* one-pole high-pass coefficient */
    float hp_prev_x;
    float hp_prev_y;
    float env_a;            /* one-pole low-pass coefficient */
    float env;              /* current envelope value */
    float win[HMI_RADIO_ENV_WIN];
    uint16_t win_idx;
    uint16_t win_fill;
    float thresh;           /* adaptive threshold, refreshed from window */
    uint64_t last_hit_ms;
    uint64_t sample_idx;
    hmi_radio_sferic_cb_t cb;
    void *cb_ctx;
} hmi_radio_vlf_t;

/* ---- scan aggregation (pure logic, host-testable) ---- */
void hmi_radio_scan_reset(hmi_radio_scan_t *s);
void hmi_radio_scan_record(hmi_radio_scan_t *s, uint8_t channel, int rssi_dbm);
void hmi_radio_snapshot_init(hmi_radio_snapshot_t *snap);

/* ---- ring buffer of committed snapshots (UI polls latest) ---- */
void hmi_radio_ring_reset(void);
void hmi_radio_ring_commit(const hmi_radio_scan_t *s);
bool hmi_radio_ring_latest(hmi_radio_snapshot_t *out);
uint64_t hmi_radio_ring_seq(void);

/* ---- VLF detector (pure per-sample step, host-testable) ---- */
/* Returns envelope value. Sets *hit=true on a sferic (refractory applied). */
void hmi_radio_vlf_init(hmi_radio_vlf_t *st, const hmi_radio_vlf_config_t *cfg,
                        hmi_radio_sferic_cb_t cb, void *ctx);
float hmi_radio_vlf_step(hmi_radio_vlf_t *st, float x, uint64_t now_ms, bool *hit);

/* ---- lifecycle (ESP-IDF wiring; stubbed on host) ---- */
int  hmi_radio_start(const hmi_radio_vlf_config_t *vlf_cfg,
                     hmi_radio_sferic_cb_t cb, void *ctx);
void hmi_radio_stop(void);
bool hmi_radio_running(void);
/* Enable/disable the background 2.4 GHz scan task (runs every 5 s). */
void hmi_radio_scan_enable(bool enable);
/* Cumulative sferic detections since hmi_radio_start(). */
uint32_t hmi_radio_sferic_count(void);

#ifdef __cplusplus
}
#endif
