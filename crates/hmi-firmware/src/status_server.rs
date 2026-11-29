//! Normal-mode status endpoint for live power/env polling.
//!
//! Serves `GET /api/status` on port 8080 (the Wi-Fi setup portal keeps port
//! 80) so the orchestrator can poll the discharge curve while the display is
//! off USB: `{"battery_pct":..,"battery_v":..,"temp_c":..,"rh":..,
//! "wifi_on":..,"pinned":..,"pace":..}`. Reachable only while the modem is
//! powered; Wi-Fi cycling keeps it mostly off by design.
use anyhow::{anyhow, Result};
use embedded_io::Write;
use embedded_svc::http::Method;
use esp_idf_svc::http::server::{Configuration, EspHttpServer};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct StatusSnapshot {
    pub battery_pct: u8,
    pub battery_mv: u32,
    pub temp_centi_c: i32,
    pub rh_centi_pct: u32,
    pub env_ok: bool,
    pub wifi_on: bool,
    pub pinned: bool,
    pub pace: u8,
}

pub struct StatusServer {
    _server: EspHttpServer<'static>,
}

impl StatusServer {
    pub fn start(shared: Arc<Mutex<StatusSnapshot>>) -> Result<Self> {
        let mut server = EspHttpServer::new(&Configuration {
            http_port: 8080,
            ..Default::default()
        })?;
        server.fn_handler("/api/status", Method::Get, move |request| -> Result<()> {
            let snapshot = shared
                .lock()
                .map_err(|_| anyhow!("status snapshot poisoned"))?
                .clone();
            // No serde on the firmware target; the shape is fixed, so format
            // the JSON by hand. Unhealthy sensors read as null.
            let body = if snapshot.env_ok {
                format!(
                    "{{\"battery_pct\":{},\"battery_v\":{:.3},\"temp_c\":{:.2},\"rh\":{},\"wifi_on\":{},\"pinned\":{},\"pace\":{}}}",
                    snapshot.battery_pct,
                    snapshot.battery_mv as f32 / 1000.0,
                    snapshot.temp_centi_c as f32 / 100.0,
                    snapshot.rh_centi_pct / 100,
                    snapshot.wifi_on,
                    snapshot.pinned,
                    snapshot.pace
                )
            } else {
                format!(
                    "{{\"battery_pct\":{},\"battery_v\":{:.3},\"temp_c\":null,\"rh\":null,\"wifi_on\":{},\"pinned\":{},\"pace\":{}}}",
                    snapshot.battery_pct,
                    snapshot.battery_mv as f32 / 1000.0,
                    snapshot.wifi_on,
                    snapshot.pinned,
                    snapshot.pace
                )
            };
            request
                .into_response(
                    200,
                    Some("OK"),
                    &[
                        ("Content-Type", "application/json"),
                        ("Cache-Control", "no-store"),
                    ],
                )?
                .write_all(body.as_bytes())?;
            Ok(())
        })?;
        Ok(Self { _server: server })
    }
}
