/* hmi_radio.c — zero-purchase radio component.
 *
 * Mirrors the host prototypes:
 *   wifi-spectrum.py :: scan()  -> hmi_radio_scan_record()
 *   vlf-dsp.py       :: highpass/envelope/detect -> hmi_radio_vlf_step()
 *
 * The host batch detector uses whole-buffer mean+std; on-device we keep a
 * bounded 512-sample envelope window (static, no allocation) and recompute
 * mean+std from it, refreshing the threshold as the window fills. Same
 * k * sigma rule, same refractory period.
 */

#include "hmi_radio.h"

#include <math.h>
#include <string.h>

#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif

#define HMI_RADIO_NO_RSSI ((int8_t)-127)

/* ---------------- scan aggregation ---------------- */

void hmi_radio_snapshot_init(hmi_radio_snapshot_t *snap)
{
    if (!snap) {
        return;
    }
    memset(snap, 0, sizeof(*snap));
    for (int c = HMI_RADIO_CH_MIN; c <= HMI_RADIO_CH_MAX; c++) {
        snap->ch[c].best_rssi = HMI_RADIO_NO_RSSI;
    }
}

void hmi_radio_scan_reset(hmi_radio_scan_t *s)
{
    if (!s) {
        return;
    }
    hmi_radio_snapshot_init(&s->acc);
}

void hmi_radio_scan_record(hmi_radio_scan_t *s, uint8_t channel, int rssi_dbm)
{
    if (!s) {
        return;
    }
    if (channel < HMI_RADIO_CH_MIN || channel > HMI_RADIO_CH_MAX) {
        return; /* 5 GHz / out-of-band records are ignored, like host scan() */
    }
    if (rssi_dbm > 0) {
        rssi_dbm = 0;
    }
    if (rssi_dbm < HMI_RADIO_NO_RSSI) {
        rssi_dbm = HMI_RADIO_NO_RSSI;
    }
    hmi_radio_chan_t *c = &s->acc.ch[channel];
    if (c->count < 255) {
        c->count++;
    }
    if (c->best_rssi == HMI_RADIO_NO_RSSI || rssi_dbm > c->best_rssi) {
        c->best_rssi = (int8_t)rssi_dbm;
    }
    s->acc.total_aps++;
}

/* ---------------- ring buffer ----------------
 * Single-writer (scan task) / multi-reader (UI) design. On ESP-IDF the
 * commit/latest pair is guarded by a mutex (see bottom of file); the
 * storage itself is a static bounded array — no allocation ever.
 */

static hmi_radio_snapshot_t s_ring[HMI_RADIO_RING_LEN];
static uint8_t s_ring_head = 0; /* next slot to write */
static uint8_t s_ring_fill = 0;
static uint64_t s_ring_seq = 0;
static bool s_ring_inited = false;

static void ring_ensure_init(void)
{
    if (!s_ring_inited) {
        for (int i = 0; i < HMI_RADIO_RING_LEN; i++) {
            hmi_radio_snapshot_init(&s_ring[i]);
        }
        s_ring_inited = true;
    }
}

void hmi_radio_ring_reset(void)
{
    ring_ensure_init();
    for (int i = 0; i < HMI_RADIO_RING_LEN; i++) {
        hmi_radio_snapshot_init(&s_ring[i]);
    }
    s_ring_head = 0;
    s_ring_fill = 0;
    s_ring_seq = 0;
}

void hmi_radio_ring_commit(const hmi_radio_scan_t *s)
{
    if (!s) {
        return;
    }
    ring_ensure_init();
    s_ring[s_ring_head] = s->acc; /* struct copy, bounded, no alloc */
    s_ring[s_ring_head].seq = ++s_ring_seq;
    s_ring_head = (uint8_t)((s_ring_head + 1) % HMI_RADIO_RING_LEN);
    if (s_ring_fill < HMI_RADIO_RING_LEN) {
        s_ring_fill++;
    }
}

bool hmi_radio_ring_latest(hmi_radio_snapshot_t *out)
{
    ring_ensure_init();
    if (s_ring_fill == 0) {
        return false;
    }
    uint8_t idx = (uint8_t)((s_ring_head + HMI_RADIO_RING_LEN - 1) % HMI_RADIO_RING_LEN);
    if (out) {
        *out = s_ring[idx];
    }
    return true;
}

uint64_t hmi_radio_ring_seq(void)
{
    return s_ring_seq;
}

/* ---------------- VLF detector ---------------- */

static float hp_coeff(float fs, float cutoff)
{
    float rc = 1.0f / (2.0f * (float)M_PI * cutoff);
    float dt = 1.0f / fs;
    return rc / (rc + dt);
}

static float env_coeff(float fs, float tau)
{
    float dt = 1.0f / fs;
    return dt / (tau + dt);
}

void hmi_radio_vlf_init(hmi_radio_vlf_t *st, const hmi_radio_vlf_config_t *cfg,
                        hmi_radio_sferic_cb_t cb, void *ctx)
{
    if (!st) {
        return;
    }
    memset(st, 0, sizeof(*st));
    if (cfg) {
        st->cfg = *cfg;
    } else {
        st->cfg.sample_rate_hz = 20000.0f;
        st->cfg.hp_cutoff_hz = 3000.0f;
        st->cfg.env_tau_s = 0.004f;
        st->cfg.thresh_k = 6.0f;
        st->cfg.refractory_ms = 150;
    }
    if (st->cfg.sample_rate_hz < 1000.0f) {
        st->cfg.sample_rate_hz = 20000.0f;
    }
    st->hp_a = hp_coeff(st->cfg.sample_rate_hz, st->cfg.hp_cutoff_hz);
    st->env_a = env_coeff(st->cfg.sample_rate_hz, st->cfg.env_tau_s);
    st->thresh = 1e9f; /* nothing fires until the window fills */
    st->cb = cb;
    st->cb_ctx = ctx;
}

/* Recompute mean + k*sigma over the bounded window. Called from the
 * sample path but over static memory only — no allocation. */
static void vlf_refresh_thresh(hmi_radio_vlf_t *st)
{
    if (st->win_fill == 0) {
        return;
    }
    double mean = 0.0;
    for (int i = 0; i < st->win_fill; i++) {
        mean += st->win[i];
    }
    mean /= st->win_fill;
    double var = 0.0;
    for (int i = 0; i < st->win_fill; i++) {
        double d = st->win[i] - mean;
        var += d * d;
    }
    var /= st->win_fill;
    st->thresh = (float)(mean + st->cfg.thresh_k * sqrt(var));
}

float hmi_radio_vlf_step(hmi_radio_vlf_t *st, float x, uint64_t now_ms, bool *hit)
{
    bool h = false;
    if (!st) {
        if (hit) {
            *hit = false;
        }
        return 0.0f;
    }
    /* 1. one-pole high-pass: kills 50 Hz hum, keeps VLF band. */
    float y = st->hp_a * (st->hp_prev_y + x - st->hp_prev_x);
    st->hp_prev_x = x;
    st->hp_prev_y = y;
    /* 2. rectify + one-pole low-pass -> envelope. */
    float ax = y < 0.0f ? -y : y;
    st->env += st->env_a * (ax - st->env);
    /* 3. push envelope into the bounded window (ring). */
    st->win[st->win_idx] = st->env;
    st->win_idx = (uint16_t)((st->win_idx + 1) % HMI_RADIO_ENV_WIN);
    if (st->win_fill < HMI_RADIO_ENV_WIN) {
        st->win_fill++;
    }
    st->sample_idx++;
    /* Refresh threshold once per 64 samples (amortised streaming cost). */
    if ((st->sample_idx & 63u) == 0u && st->win_fill >= 64) {
        vlf_refresh_thresh(st);
    }
    /* 4. adaptive threshold + refractory. */
    if (st->win_fill >= 64 && st->env > st->thresh) {
        uint64_t since = now_ms - st->last_hit_ms;
        bool armed = (st->last_hit_ms == 0 && st->sample_idx > 64) ||
                     (st->last_hit_ms != 0 && since >= st->cfg.refractory_ms);
        if (armed) {
            st->last_hit_ms = now_ms;
            h = true;
            if (st->cb) {
                st->cb(now_ms, st->env, st->cb_ctx);
            }
        }
    }
    if (hit) {
        *hit = h;
    }
    return st->env;
}

/* ---------------- lifecycle (ESP-IDF only) ----------------
 * The scan path uses esp_wifi_scan_* APIs and the VLF path uses
 * esp_adc_oneshot on ADC1_CH1 in a pinned FreeRTOS task. All ESP-IDF
 * includes live behind ESP_PLATFORM so the pure logic above stays
 * host-compilable for the Python-mirrored test (and test_radio.c).
 */

static volatile bool s_running = false;

bool hmi_radio_running(void)
{
    return s_running;
}

#ifdef ESP_PLATFORM
#include "esp_log.h"
#include "esp_wifi.h"
#include "esp_adc/adc_oneshot.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/semphr.h"

static const char *TAG = "hmi_radio";
static TaskHandle_t s_vlf_task = NULL;
static TaskHandle_t s_scan_task = NULL;
static volatile bool s_scan_enabled = false;
static volatile uint32_t s_sferics = 0;
static SemaphoreHandle_t s_ring_mux = NULL;
static hmi_radio_vlf_t s_vlf;
static hmi_radio_sferic_cb_t s_user_cb = NULL;
static void *s_user_ctx = NULL;

#define HMI_RADIO_VLF_STACK 3072
#define HMI_RADIO_VLF_PRIO  5
/* ADC1_CH1 == GPIO2 = P1 pin 9 (primary long-wire pin; GPIO1/P1-7 fallback).
 * GPIO7 is free on the module but not exposed on the 2x8 header. */
#define HMI_RADIO_ADC_UNIT  ADC_UNIT_1
#define HMI_RADIO_ADC_CHAN  ADC_CHANNEL_1

static void vlf_bridge_cb(uint64_t ts_ms, float peak, void *ctx)
{
    (void)peak;
    (void)ctx;
    s_sferics++;
    if (s_user_cb) {
        s_user_cb(ts_ms, peak, s_user_ctx);
    }
}

static void vlf_task_main(void *arg)
{
    (void)arg;
    /* hmi_board already owns ADC1 for the battery. Reuse that unit; creating
     * a second one fails and leaves the long-wire detector dead. */
    extern void *hmi_board_adc_handle(void);
    bool own_adc = false;
    adc_oneshot_unit_handle_t adc =
        (adc_oneshot_unit_handle_t)hmi_board_adc_handle();
    if (!adc) {
        adc_oneshot_unit_init_cfg_t ucfg = { .unit_id = HMI_RADIO_ADC_UNIT };
        if (adc_oneshot_new_unit(&ucfg, &adc) != ESP_OK) {
            ESP_LOGE(TAG, "adc unit init failed");
            vTaskDelete(NULL);
            return;
        }
        own_adc = true;
    }
    adc_oneshot_chan_cfg_t ccfg = {
        .atten = ADC_ATTEN_DB_12,
        .bitwidth = ADC_BITWIDTH_DEFAULT,
    };
    if (adc_oneshot_config_channel(adc, HMI_RADIO_ADC_CHAN, &ccfg) != ESP_OK) {
        ESP_LOGE(TAG, "adc channel config failed");
        if (own_adc) adc_oneshot_del_unit(adc);
        vTaskDelete(NULL);
        return;
    }
    /* Static scratch only — no malloc in the loop. */
    const TickType_t period = pdMS_TO_TICKS(1); /* paced below by sample rate */
    TickType_t last = xTaskGetTickCount();
    uint32_t decim = 0;
    const uint32_t fs = (uint32_t)s_vlf.cfg.sample_rate_hz;
    const uint32_t tick_hz = 1000; /* 1 ms tick pacing */
    uint32_t per_tick = fs / tick_hz;
    if (per_tick < 1) {
        per_tick = 1;
    }
    int raw = 0;
    while (s_running) {
        vTaskDelayUntil(&last, period);
        uint64_t now_ms = (uint64_t)(xTaskGetTickCount() * portTICK_PERIOD_MS);
        for (uint32_t i = 0; i < per_tick; i++) {
            if (adc_oneshot_read(adc, HMI_RADIO_ADC_CHAN, &raw) != ESP_OK) {
                continue;
            }
            /* 12-bit raw -> roughly zero-mean normalised float. */
            float x = ((float)raw - 2048.0f) / 2048.0f;
            bool hit = false;
            hmi_radio_vlf_step(&s_vlf, x, now_ms, &hit);
            (void)hit;
            (void)decim;
        }
    }
    if (own_adc) adc_oneshot_del_unit(adc);
    vTaskDelete(NULL);
}

/* Aggregate one Wi-Fi scan into the ring. Bounded copy, no alloc. */
static void scan_aggregate_once(void)
{
    uint16_t n = 0;
    if (esp_wifi_scan_get_ap_num(&n) != ESP_OK || n == 0) {
        return;
    }
    if (n > 64) {
        n = 64; /* bounded stack array below */
    }
    /* Static, not stack: 64 wifi_ap_record_t entries exceed the scan task's
     * stack and corrupt FreeRTOS queues (seen as xQueueSemaphoreTake asserts
     * and boot loops). Bounded size, single task owns it. */
    static wifi_ap_record_t recs[64];
    uint16_t got = n;
    if (esp_wifi_scan_get_ap_records(&got, recs) != ESP_OK) {
        return;
    }
    hmi_radio_scan_t s;
    hmi_radio_scan_reset(&s);
    for (uint16_t i = 0; i < got; i++) {
        /* wifi_ap_record_t.primary is the 2.4 GHz channel for these scans. */
        hmi_radio_scan_record(&s, recs[i].primary, recs[i].rssi);
    }
    s.acc.sferics = s_sferics;
    xSemaphoreTake(s_ring_mux, portMAX_DELAY);
    hmi_radio_ring_commit(&s);
    xSemaphoreGive(s_ring_mux);
}

/* Background scanner: a blocking active scan in its own task keeps the UI
 * loop free. Runs only while enabled (radio view open) and Wi-Fi is up. */
static void scan_task_main(void *arg)
{
    (void)arg;
    while (s_running) {
        if (s_scan_enabled) {
            wifi_scan_config_t cfg = { 0 };
            cfg.scan_type = WIFI_SCAN_TYPE_ACTIVE;
            if (esp_wifi_scan_start(&cfg, true) == ESP_OK) {
                scan_aggregate_once();
            }
        }
        for (int i = 0; i < 50 && s_running; i++) {
            vTaskDelay(pdMS_TO_TICKS(100));
        }
    }
    s_scan_task = NULL;
    vTaskDelete(NULL);
}

void hmi_radio_scan_enable(bool enable)
{
    s_scan_enabled = enable;
}

uint32_t hmi_radio_sferic_count(void)
{
    return s_sferics;
}

int hmi_radio_start(const hmi_radio_vlf_config_t *vlf_cfg,
                    hmi_radio_sferic_cb_t cb, void *ctx)
{
    if (s_running) {
        return 0;
    }
    if (!s_ring_mux) {
        s_ring_mux = xSemaphoreCreateMutex();
        if (!s_ring_mux) {
            return -1;
        }
    }
    hmi_radio_ring_reset();
    s_user_cb = cb;
    s_user_ctx = ctx;
    hmi_radio_vlf_init(&s_vlf, vlf_cfg, vlf_bridge_cb, NULL);
    s_running = true;
    if (xTaskCreatePinnedToCore(vlf_task_main, "hmi_radio_vlf",
                                HMI_RADIO_VLF_STACK, NULL,
                                HMI_RADIO_VLF_PRIO, &s_vlf_task, 1) != pdPASS) {
        s_running = false;
        return -1;
    }
    xTaskCreatePinnedToCore(scan_task_main, "hmi_radio_scan",
                            8192, NULL, 4, &s_scan_task, 1);
    ESP_LOGI(TAG, "started (ADC1_CH1 GPIO2, scan agg channels 1-13)");
    return 0;
}

void hmi_radio_stop(void)
{
    s_running = false;
    if (s_vlf_task) {
        TaskHandle_t t = s_vlf_task;
        s_vlf_task = NULL;
        /* Task exits its loop and self-deletes; give it a tick. */
        vTaskDelay(pdMS_TO_TICKS(50));
        (void)t;
    }
    s_user_cb = NULL;
    s_user_ctx = NULL;
}

#else /* host stubs: let integration code link while testing logic */

static bool s_scan_enabled = false;
static uint32_t s_sferics = 0;

int hmi_radio_start(const hmi_radio_vlf_config_t *vlf_cfg,
                    hmi_radio_sferic_cb_t cb, void *ctx)
{
    (void)vlf_cfg;
    (void)cb;
    (void)ctx;
    s_running = true;
    return 0;
}

void hmi_radio_stop(void)
{
    s_running = false;
}

void hmi_radio_scan_enable(bool enable)
{
    s_scan_enabled = enable;
}

uint32_t hmi_radio_sferic_count(void)
{
    return s_sferics;
}

#endif /* ESP_PLATFORM */
