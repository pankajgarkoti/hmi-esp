//! Presentation model for the zero-purchase radio feature.
//!
//! The firmware owns the C component (Wi-Fi scan aggregation + VLF detector).
//! This module is the pure, host-testable view of the latest snapshot: one bar
//! per 2.4 GHz channel, plus the running sferic count from the long wire.

use alloc::format;
use embedded_graphics::{
    mono_font::{ascii::FONT_6X10, MonoTextStyle},
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text},
};

const INK: BinaryColor = BinaryColor::Off;

pub const RADIO_CHANNELS: usize = 14; // index 1..13 in use

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadioSnapshot {
    pub count: [u8; RADIO_CHANNELS],
    pub best_rssi: [i8; RADIO_CHANNELS],
    pub total_aps: u32,
    pub sferics: u32,
    pub seq: u64,
}

impl RadioSnapshot {
    /// Build a snapshot from the C ABI's representation.
    pub fn from_abi(ch: &[(u8, i8)], total_aps: u32, sferics: u32, seq: u64) -> Self {
        let mut out = Self {
            total_aps,
            sferics,
            seq,
            ..Default::default()
        };
        for i in 1..RADIO_CHANNELS.min(ch.len()) {
            out.count[i] = ch[i].0;
            out.best_rssi[i] = ch[i].1;
        }
        for r in out.best_rssi.iter_mut() {
            if *r == 0 {
                *r = -127;
            }
        }
        out
    }

    pub fn best_channel(&self) -> usize {
        let mut best = 0;
        let mut best_rssi = -127i8;
        for ch in 1..RADIO_CHANNELS {
            if self.count[ch] > 0 && self.best_rssi[ch] > best_rssi {
                best_rssi = self.best_rssi[ch];
                best = ch;
            }
        }
        best
    }
}

fn text<D: DrawTarget<Color = BinaryColor>>(
    d: &mut D,
    s: &str,
    x: i32,
    y: i32,
) -> Result<(), D::Error> {
    Text::with_baseline(
        s,
        Point::new(x, y),
        MonoTextStyle::new(&FONT_6X10, INK),
        Baseline::Top,
    )
    .draw(d)?;
    Ok(())
}

/// Draw the radio view: channel occupancy on top, long-wire log below.
pub fn render<D: DrawTarget<Color = BinaryColor> + OriginDimensions>(
    d: &mut D,
    snap: &RadioSnapshot,
    radio_on: bool,
) -> Result<(), D::Error> {
    d.clear(BinaryColor::On)?;
    text(d, "RADIO", 12, 12)?;
    text(
        d,
        if radio_on {
            "2.4 GHZ + VLF LIVE"
        } else {
            "2.4 GHZ + VLF IDLE"
        },
        66,
        12,
    )?;
    let ap_label = format!("{} AP", snap.total_aps);
    text(d, &ap_label, 330, 12)?;
    Line::new(Point::new(12, 30), Point::new(388, 30))
        .into_styled(PrimitiveStyle::with_stroke(INK, 1))
        .draw(d)?;

    // 13 channels, 26 px per slot starting at x=18. Bar width is the AP count
    // (capped), filled from the bottom so the baseline reads as a spectrum.
    let max_count = (1..RADIO_CHANNELS)
        .map(|c| snap.count[c])
        .max()
        .unwrap_or(1)
        .max(1);
    for ch in 1..RADIO_CHANNELS {
        let x = 18 + ((ch - 1) as i32) * 28;
        let count = snap.count[ch] as usize;
        let height = if count == 0 {
            1
        } else {
            (count * 90 / max_count as usize).max(4) as u32
        };
        Rectangle::new(Point::new(x, 112 - height as i32), Size::new(14, height))
            .into_styled(PrimitiveStyle::with_fill(INK))
            .draw(d)?;
        text(d, &format!("{}", ch), x + 3, 118)?;
    }
    Line::new(Point::new(12, 136), Point::new(388, 136))
        .into_styled(PrimitiveStyle::with_stroke(INK, 1))
        .draw(d)?;

    let best = snap.best_channel();
    let best_label = if best == 0 {
        "NO AP".into()
    } else {
        format!("CH {} / {} dBm", best, snap.best_rssi[best])
    };
    text(d, "BUSIEST CHANNEL", 12, 150)?;
    text(d, &best_label, 180, 150)?;
    text(d, "LONG WIRE", 12, 180)?;
    text(d, &format!("{} SFERICS", snap.sferics), 180, 180)?;
    text(d, "GPIO2 / ADC1_CH1", 12, 210)?;
    text(d, &format!("SCAN #{}", snap.seq), 180, 210)?;

    Line::new(Point::new(12, 250), Point::new(388, 250))
        .into_styled(PrimitiveStyle::with_stroke(INK, 1))
        .draw(d)?;
    text(d, "BOOT: SETTINGS   KEY: BACK", 12, 264)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_from_abi_maps_channels() {
        let ch = [
            (0u8, -127i8),
            (3, -50),
            (0, -127),
            (0, -127),
            (0, -127),
            (0, -127),
            (9, -40),
            (0, -127),
            (0, -127),
            (0, -127),
            (0, -127),
            (0, -127),
            (0, -127),
            (0, -127),
        ];
        let s = RadioSnapshot::from_abi(&ch, 12, 4, 7);
        assert_eq!(s.count[1], 3);
        assert_eq!(s.best_rssi[6], -40);
        assert_eq!(s.best_channel(), 6);
        assert_eq!(s.sferics, 4);
        assert_eq!(s.seq, 7);
    }
}
