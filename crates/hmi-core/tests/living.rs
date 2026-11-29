use hmi_core::living::{
    Automaton, LivingDisplay, ModemCycle, Rule, Settings, Surface, GRID_HEIGHT, GRID_WIDTH,
};
use hmi_core::{Button, Gesture, InputEvent};

fn event(button: Button, gesture: Gesture) -> InputEvent {
    InputEvent {
        button,
        gesture,
        held_ms: 700,
    }
}

#[test]
fn conway_blinker_oscillates_without_changing_population() {
    let mut a = Automaton::empty(12, 10, Rule::Life, 42);
    for x in 4..7 {
        a.set(x, 5, 1);
    }
    a.step();
    assert_eq!(a.population(), 3);
    for y in 4..7 {
        assert_eq!(a.cell(5, y), 1);
    }
    a.step();
    for x in 4..7 {
        assert_eq!(a.cell(x, 5), 1);
    }
}

#[test]
fn toroidal_edges_are_neighbours() {
    let mut a = Automaton::empty(10, 10, Rule::Life, 1);
    for x in [9, 0, 1] {
        a.set(x, 0, 1);
    }
    a.step();
    for y in [9, 0, 1] {
        assert_eq!(a.cell(0, y), 1);
    }
    assert_eq!(a.population(), 3);
}

#[test]
fn highlife_births_with_six_neighbours_and_brain_has_refractory_state() {
    let mut a = Automaton::empty(10, 10, Rule::HighLife, 1);
    for (x, y) in [(4, 4), (5, 4), (6, 4), (4, 5), (6, 5), (4, 6)] {
        a.set(x, y, 1);
    }
    a.step();
    assert_eq!(a.cell(5, 5), 1);
    let mut b = Automaton::empty(10, 10, Rule::Brain, 1);
    b.set(4, 5, 1);
    b.set(6, 5, 1);
    b.step();
    assert_eq!(b.cell(5, 5), 1);
    assert_eq!(b.cell(4, 5), 2);
    b.step();
    assert_eq!(b.cell(4, 5), 0);
}

#[test]
fn clock_overlay_expires_while_generations_continue() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.advance(1000);
    let before = app.automaton.generation;
    app.show_clock(1000);
    assert_eq!(app.surface(1001), Surface::Clock);
    for ms in (1125..=6000).step_by(125) {
        app.advance(ms);
    }
    // Speed default 1 = 2 GEN/SEC (500 ms interval): 5 s of glance gives 10 gens.
    assert!(app.automaton.generation >= before + 10);
    assert_eq!(app.surface(5999), Surface::Clock);
    assert_eq!(app.surface(6000), Surface::Life);
}

#[test]
fn settings_dont_pause_simulation_and_key_returns_to_life() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.input(event(Button::Boot, Gesture::Click), 0);
    assert_eq!(app.surface(0), Surface::Settings);
    // Speed default 1 = 2 GEN/SEC, so one generation takes 500 ms.
    app.advance(500);
    assert_eq!(app.automaton.generation, 1);
    app.input(event(Button::Boot, Gesture::LongPress), 126);
    assert_eq!(app.settings.rule, Rule::HighLife);
    app.input(event(Button::Key, Gesture::Click), 127);
    assert_eq!(app.surface(127), Surface::Life);
}

#[test]
fn audio_randomness_is_replayable_and_disabled_injection_changes_no_cells() {
    let mut a = LivingDisplay::new(Settings::default(), 123);
    let mut b = LivingDisplay::new(Settings::default(), 123);
    let mut c = LivingDisplay::new(Settings::default(), 123);
    for ms in (125..=2500).step_by(125) {
        a.audio(&[123, -500, 15000, -1024]);
        b.audio(&[123, -500, 15000, -1024]);
        c.audio(&[-99, 50, 4096, -1025]);
        a.advance(ms);
        b.advance(ms);
        c.advance(ms);
    }
    assert_eq!(a.automaton.cells(), b.automaton.cells());
    // Same seed + same audio diverge from different audio: mic injection
    // (SUBTLE by default) perturbs live cells, not just future randomness.
    assert_ne!(a.automaton.cells(), c.automaton.cells());
    let config = Settings {
        microphone: 0,
        ..Settings::default()
    };
    let mut off = LivingDisplay::new(config, 99);
    let mut quiet = LivingDisplay::new(config, 99);
    off.audio(&[10000, -25000]);
    off.advance(125);
    quiet.advance(125);
    assert_eq!(off.automaton.cells(), quiet.automaton.cells());
}

#[test]
fn settings_roundtrip_and_corrupt_storage_is_rejected() {
    let config = Settings {
        rule: Rule::Brain,
        speed: 3,
        microphone: 2,
        linger: 2,
        tour: 0,
        cell_size: 8,
        wifi_sync: 3,
    };
    assert_eq!(Settings::decode(config.encode()), config);
    for bad in [0, u32::MAX, 0xa100ffff] {
        assert_eq!(Settings::decode(bad), Settings::default());
    }
}

#[test]
fn changing_automata_restores_their_independent_worlds() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.advance(1000);
    let life = app.automaton.snapshot();
    app.switch_rule(Rule::Brain);
    app.advance(1250);
    let brain = app.automaton.snapshot();
    app.switch_rule(Rule::Life);
    assert_eq!(app.automaton.snapshot(), life);
    app.switch_rule(Rule::Brain);
    assert_eq!(app.automaton.snapshot(), brain);
}

#[test]
fn sd_snapshot_restores_cells_generation_and_randomness_and_rejects_corruption() {
    let mut app = LivingDisplay::new(Settings::default(), 19);
    app.audio(&[234, -432, 321]);
    app.advance(1000);
    let snapshot = app.automaton.snapshot();
    let mut restored = Automaton::restore(&snapshot).unwrap();
    assert_eq!(restored.snapshot(), snapshot);
    restored.step();
    app.automaton.step();
    assert_eq!(restored.snapshot(), app.automaton.snapshot());
    for at in [0, 4, 8, 15, snapshot.len() - 5, snapshot.len() - 1] {
        let mut bad = snapshot.clone();
        bad[at] ^= 0x80;
        assert!(Automaton::restore(&bad).is_none());
    }
    assert!(Automaton::restore(&snapshot[..snapshot.len() - 1]).is_none());
}

#[test]
fn all_sixteen_rules_stay_bounded_and_roundtrip() {
    assert_eq!(Rule::ALL.len(), 16);
    for rule in Rule::ALL {
        let config = Settings {
            rule,
            ..Settings::default()
        };
        assert_eq!(Settings::decode(config.encode()), config);
        let mut a = Automaton::empty(14, 10, rule, 14);
        a.reseed();
        for _ in 0..50 {
            a.step();
        }
        assert_eq!(a.generation, 50);
        assert!(a
            .cells()
            .iter()
            .all(|&c| c <= if rule == Rule::Brain { 2 } else { 1 }));
    }
}

#[test]
fn highlife_replicator_doubles_in_twelve_generations() {
    let mut a = Automaton::empty(50, 50, Rule::HighLife, 3);
    for (x, y) in [
        (2, 0),
        (3, 0),
        (4, 0),
        (1, 1),
        (4, 1),
        (0, 2),
        (4, 2),
        (0, 3),
        (3, 3),
        (0, 4),
        (1, 4),
        (2, 4),
    ] {
        a.set(x + 20, y + 20, 1);
    }
    assert_eq!(a.population(), 12);
    for _ in 0..12 {
        a.step();
    }
    assert_eq!(a.population(), 24);
}

#[test]
fn tour_returns_to_saved_world_without_resetting() {
    let mut app = LivingDisplay::new(
        Settings {
            tour: 1,
            microphone: 0,
            ..Settings::default()
        },
        3,
    );
    for now in (250..30000).step_by(250) {
        app.advance(now);
    }
    let generation = app.automaton.generation;
    app.advance(30000);
    assert_eq!(app.settings.rule, Rule::HighLife);
    app.switch_rule(Rule::Life);
    assert_eq!(app.automaton.generation, generation);
}

#[test]
fn wifi_setup_is_only_requested_from_settings_and_simulation_keeps_stepping() {
    let mut app = LivingDisplay::new(Settings::default(), 17);
    for now in (100..=150).step_by(10) {
        app.advance(now);
    }
    app.input(event(Button::Boot, Gesture::Click), 150);
    for index in 0..7 {
        app.input(event(Button::Boot, Gesture::Click), 160 + index * 10);
    }
    assert_eq!(app.selected, 7);
    app.input(event(Button::Boot, Gesture::LongPress), 240);
    assert!(app.wifi_setup_requested);
    app.begin_wifi_setup(240, "Living-265C", "ABCDEFGH2345", "192.168.71.1");
    assert_eq!(app.surface(250), Surface::WifiSetup);
    assert!(!app.voice_time(250));
    app.advance(1500);
    assert!(app.automaton.generation > 0);
    app.input(event(Button::Key, Gesture::Click), 1500);
    assert_ne!(app.surface(1500), Surface::WifiSetup);
}

#[test]
fn settings_hold_reseeds_current_world() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    for ms in (500..=2000).step_by(500) {
        app.advance(ms);
    }
    assert!(app.automaton.generation > 0);
    let before = app.automaton.cells().to_vec();
    app.input(event(Button::Boot, Gesture::Click), 2000);
    assert_eq!(app.surface(2000), Surface::Settings);
    for i in 0..5 {
        app.input(event(Button::Boot, Gesture::Click), 2010 + i * 10);
    }
    assert_eq!(app.selected, 5);
    assert_eq!(app.surface(2060), Surface::Settings);
    app.input(event(Button::Boot, Gesture::LongPress), 2060);
    assert_eq!(app.automaton.generation, 0);
    assert_ne!(app.automaton.cells(), before.as_slice());
    assert_eq!(app.surface(2060), Surface::Settings);
}

#[test]
fn long_press_pins_clock_against_expiry() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.input(event(Button::Key, Gesture::Click), 1000); // temporary glance
    assert_eq!(app.surface(1000), Surface::Clock);
    app.input(event(Button::Key, Gesture::LongPress), 2000); // pin the clock
    assert_eq!(app.surface(2000), Surface::Clock);
    // Pinned clock survives clock_ms expiry (glance was until 6000) and the
    // auto-glance window.
    for ms in [6000, 11000, 30000, 61000] {
        app.advance(ms);
        assert_eq!(app.surface(ms), Surface::Clock);
    }
    // Click does not unpin.
    app.input(event(Button::Key, Gesture::Click), 61000);
    assert_eq!(app.surface(61000), Surface::Clock);
    // Long-press unpins; the glance died while pinned, so back to Life, and
    // the 5 s auto-glance resumes.
    app.input(event(Button::Key, Gesture::LongPress), 61001);
    assert_eq!(app.surface(61001), Surface::Life);
    app.advance(66001);
    assert_eq!(app.surface(66001), Surface::Clock);
}

#[test]
fn long_press_pins_automaton_against_auto_glance() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.input(event(Button::Key, Gesture::LongPress), 1000); // pin from Life
    assert_eq!(app.surface(1000), Surface::Life);
    // The 5 s auto-glance must never fire while the automaton is pinned.
    for ms in [2000, 6000, 11000, 30000, 61000] {
        app.advance(ms);
        assert_eq!(app.surface(ms), Surface::Life);
    }
    // Click while pinned: no glance.
    app.input(event(Button::Key, Gesture::Click), 61000);
    assert_eq!(app.surface(61000), Surface::Life);
    // Unpin: timer-driven behavior resumes, auto-glance 5 s later.
    app.input(event(Button::Key, Gesture::LongPress), 61001);
    assert_eq!(app.surface(61001), Surface::Life);
    app.advance(66001);
    assert_eq!(app.surface(66001), Surface::Clock);
}

#[test]
fn unpin_falls_back_to_active_glance_or_life() {
    let mut app = LivingDisplay::new(Settings::default(), 5);
    assert!(app.voice_time(1000)); // glance until 6000
    app.input(event(Button::Key, Gesture::LongPress), 2000); // pin
    assert_eq!(app.surface(2000), Surface::Clock);
    app.advance(30000); // pinned: glance timer cannot expire the surface
    assert_eq!(app.surface(30000), Surface::Clock);
    app.input(event(Button::Key, Gesture::LongPress), 30000); // unpin
    assert_eq!(app.surface(30000), Surface::Life); // glance died while pinned
    assert!(app.voice_time(31000)); // fresh glance until 36000
    app.input(event(Button::Key, Gesture::LongPress), 32000); // pin
    app.input(event(Button::Key, Gesture::LongPress), 33000); // unpin
    assert_eq!(app.surface(33000), Surface::Clock); // live glance survived
    assert_eq!(app.surface(36000), Surface::Life);
}

#[test]
fn pace_menu_adds_one_gen_per_sec_slowest_first() {
    // Default stays at 2 GEN/SEC (index 1); index 0 is the new 1/SEC pace.
    assert_eq!(Settings::default().interval_ms(), 500);
    assert_eq!(
        Settings {
            speed: 0,
            ..Settings::default()
        }
        .interval_ms(),
        1000
    );
    let mut app = LivingDisplay::new(
        Settings {
            speed: 0,
            ..Settings::default()
        },
        7,
    );
    app.advance(999);
    assert_eq!(app.automaton.generation, 0);
    app.advance(1000);
    assert_eq!(app.automaton.generation, 1);
    let fast = Settings {
        speed: 4,
        ..Settings::default()
    };
    assert_eq!(fast.interval_ms(), 62);
    assert_eq!(Settings::decode(fast.encode()), fast);
    assert_eq!(
        Settings::decode(
            Settings {
                speed: 5,
                ..Settings::default()
            }
            .encode()
        ),
        Settings::default()
    );
}

#[test]
fn grid_size_menu_cycles_cells_and_reseeds() {
    let mut app = LivingDisplay::new(Settings::default(), 7);
    assert_eq!(app.dims(), (100, 62));
    app.input(event(Button::Boot, Gesture::Click), 0);
    for i in 0..8 {
        app.input(event(Button::Boot, Gesture::Click), 10 + i as u64 * 10);
    }
    assert_eq!(app.selected, 8);
    app.input(event(Button::Boot, Gesture::LongPress), 100);
    assert_eq!(app.settings.cell_size, 8);
    assert_eq!(app.dims(), (50, 31));
    assert_eq!(app.automaton.dimensions(), (50, 31));
    assert_eq!(app.automaton.generation, 0);
    assert_eq!(app.surface(100), Surface::Settings);
    // Rule switches match the new size; stale parked worlds are dropped.
    app.switch_rule(Rule::Brain);
    assert_eq!(app.automaton.dimensions(), (50, 31));
    // 8 -> 2 -> 4 px cells.
    app.input(event(Button::Boot, Gesture::LongPress), 200);
    assert_eq!(app.settings.cell_size, 2);
    assert_eq!(app.automaton.dimensions(), (200, 124));
    assert!(app.automaton.population() > 0);
    app.input(event(Button::Boot, Gesture::LongPress), 300);
    assert_eq!(app.settings.cell_size, 4);
    assert_eq!(app.automaton.dimensions(), (100, 62));
    assert_eq!(app.automaton.generation, 0);
}

#[test]
fn pin_indicator_draws_only_while_pinned() {
    use embedded_graphics::{pixelcolor::BinaryColor, prelude::*};
    struct Canvas {
        pixels: Vec<BinaryColor>,
    }
    impl OriginDimensions for Canvas {
        fn size(&self) -> Size {
            Size::new(400, 300)
        }
    }
    impl DrawTarget for Canvas {
        type Color = BinaryColor;
        type Error = core::convert::Infallible;
        fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
        where
            I: IntoIterator<Item = Pixel<Self::Color>>,
        {
            for Pixel(p, color) in pixels {
                if (0..400).contains(&p.x) && (0..300).contains(&p.y) {
                    self.pixels[p.y as usize * 400 + p.x as usize] = color;
                }
            }
            Ok(())
        }
    }
    fn dot(app: &LivingDisplay, now: u64) -> BinaryColor {
        let mut canvas = Canvas {
            pixels: vec![BinaryColor::On; 400 * 300],
        };
        hmi_core::living::render(
            &mut canvas,
            app,
            &hmi_core::DashboardState::default(),
            now,
        )
        .unwrap();
        // Inside the 5x5 pin dot at (3,10); header text starts at x=12.
        canvas.pixels[12 * 400 + 5]
    }
    let plain = LivingDisplay::new(Settings::default(), 7);
    assert_eq!(dot(&plain, 1000), BinaryColor::On);
    let mut pinned_life = LivingDisplay::new(Settings::default(), 7);
    pinned_life.input(event(Button::Key, Gesture::LongPress), 1000);
    assert_eq!(pinned_life.surface(1000), Surface::Life);
    assert_eq!(dot(&pinned_life, 1000), BinaryColor::Off);
    let mut glance = LivingDisplay::new(Settings::default(), 7);
    glance.input(event(Button::Key, Gesture::Click), 1000);
    assert_eq!(glance.surface(1000), Surface::Clock);
    assert_eq!(dot(&glance, 1000), BinaryColor::On);
    let mut pinned_clock = LivingDisplay::new(Settings::default(), 7);
    pinned_clock.input(event(Button::Key, Gesture::Click), 1000);
    pinned_clock.input(event(Button::Key, Gesture::LongPress), 1100);
    assert_eq!(pinned_clock.surface(1100), Surface::Clock);
    assert_eq!(dot(&pinned_clock, 1100), BinaryColor::Off);
}

#[test]
fn settings_v3_adds_grid_and_sync_with_legacy_defaults() {
    // A pre-grid, pre-sync 0xa2 blob boots the 4 px field + 2 h cycle.
    let legacy = Settings {
        rule: Rule::Maze,
        speed: 3,
        microphone: 2,
        linger: 2,
        tour: 1,
        cell_size: 4,
        wifi_sync: 2,
    };
    let raw = (legacy.encode() & 0x00ff_ffff) | (0xa2 << 24);
    let back = Settings::decode(raw & !(0xf << 20));
    assert_eq!((back.cell_size, back.wifi_sync), (4, 2));
    assert_eq!((back.rule, back.speed, back.tour), (Rule::Maze, 3, 1));
    // v0xa3 round-trips every field, including the new ones.
    let full = Settings {
        rule: Rule::Brain,
        speed: 4,
        microphone: 3,
        linger: 2,
        tour: 3,
        cell_size: 2,
        wifi_sync: 0,
    };
    assert_eq!(Settings::decode(full.encode()), full);
    for bad in [0, u32::MAX, 0xa100ffff, 0xa3000000 | (5 << 4)] {
        assert_eq!(Settings::decode(bad), Settings::default());
    }
}

#[test]
fn wifi_sync_menu_cycles_and_modem_policy_holds() {
    assert_eq!(Settings::default().wifi_sync, 2);
    assert_eq!(Settings::default().wifi_sync_ms(), 2 * 3_600_000);
    assert_eq!(Settings::default().wifi_sync_label(), "2 HOURS");
    let mut app = LivingDisplay::new(Settings::default(), 7);
    app.input(event(Button::Boot, Gesture::Click), 0);
    for i in 0..9 {
        app.input(event(Button::Boot, Gesture::Click), 10 + i as u64 * 10);
    }
    assert_eq!(app.selected, 9);
    app.input(event(Button::Boot, Gesture::LongPress), 100);
    assert_eq!(app.settings.wifi_sync_label(), "6 HOURS");
    app.input(event(Button::Boot, Gesture::LongPress), 200);
    assert_eq!(app.settings.wifi_sync_label(), "OFF");
    app.input(event(Button::Boot, Gesture::LongPress), 300);
    assert_eq!(app.settings.wifi_sync_label(), "30 MIN");
    app.input(event(Button::Boot, Gesture::LongPress), 400);
    assert_eq!(app.settings.wifi_sync_label(), "2 HOURS");
    // Modem policy: OFF never powers down; timed sync powers down once.
    let mut modem = ModemCycle::new();
    assert!(modem.modem_on);
    let off = Settings {
        wifi_sync: 0,
        ..Settings::default()
    };
    assert!(!modem.note_synced(1000, off));
    assert!(modem.modem_on);
    let cfg = Settings::default();
    assert!(modem.note_synced(2000, cfg));
    assert!(!modem.modem_on);
    assert!(!modem.wake_due(2000 + 3_600_000, cfg));
    assert!(modem.wake_due(2000 + 2 * 3_600_000, cfg));
    // Switching to OFF while down wakes immediately.
    assert!(modem.wake_due(2001, off));
    // A failed start backs the next wake off a full interval.
    modem.back_off(5000);
    assert!(!modem.wake_due(5000 + 3_600_000, cfg));
    assert!(modem.wake_due(5000 + 2 * 3_600_000, cfg));
}

#[test]
fn battery_label_shows_real_percentage_or_unavailable() {
    use hmi_core::{BatteryTelemetry, Health};
    let mut battery = BatteryTelemetry::default();
    assert_eq!(hmi_core::living::battery_label(&battery), "BAT --%");
    battery.health = Health::Ok;
    battery.percent = 87;
    assert_eq!(hmi_core::living::battery_label(&battery), "BAT 87%");
}

#[test]
fn voice_retrigger_cannot_pin_the_clock_forever() {
    let mut app = LivingDisplay::new(Settings::default(), 5);
    assert!(app.voice_time(1000));
    assert!(!app.voice_time(4000));
    assert_eq!(app.surface(6000), Surface::Life);
    assert!(!app.voice_time(6500));
    assert!(app.voice_time(8000));
}

#[test]
fn a_sound_cue_cannot_interrupt_settings_navigation() {
    let mut app = LivingDisplay::new(Settings::default(), 13);
    app.input(event(Button::Boot, Gesture::Click), 100);
    assert_eq!(app.surface(200), Surface::Settings);
    assert!(!app.voice_time(200));
    assert_eq!(app.surface(200), Surface::Settings);
    for step in 0..7 {
        app.input(event(Button::Boot, Gesture::Click), 210 + step * 10);
    }
    assert_eq!(app.selected, 7);
}

#[test]
fn expands_legacy_worlds_without_losing_their_cells_or_generation() {
    // New intended defaults: CELL_SIZE=4 grid is 100x62 (legacy and grid coincide).
    assert_eq!((GRID_WIDTH, GRID_HEIGHT), (100, 62));
    for rule in Rule::ALL {
        let mut legacy = Automaton::empty(100, 62, rule, 17);
        legacy.generation = 4_321;
        legacy.set(0, 0, 1);
        legacy.set(99, 61, if rule == Rule::Brain { 2 } else { 1 });
        legacy.set(47, 27, 1);
        let saved = legacy.snapshot();
        let mut app = LivingDisplay::new(
            Settings {
                rule,
                microphone: 0,
                ..Settings::default()
            },
            99,
        );
        assert!(
            app.restore_world(Automaton::restore(&saved).unwrap()),
            "{}",
            rule.name()
        );
        assert_eq!(app.automaton.dimensions(), (100, 62));
        assert_eq!(app.automaton.generation, 4_321);
        assert_eq!(app.automaton.cell(0, 0), 1);
        assert_eq!(
            app.automaton.cell(99, 61),
            if rule == Rule::Brain { 2 } else { 1 }
        );
        assert_eq!(app.automaton.cell(47, 27), 1);
        assert_eq!(
            app.automaton.population(),
            legacy.population(),
            "same-size grid restores cells exactly"
        );
        let migrated = app.automaton.snapshot();
        assert_eq!(Automaton::restore(&migrated).unwrap().snapshot(), migrated);
    }
}

#[test]
fn landscape_renders_the_far_corner_of_the_expanded_world() {    use embedded_graphics::{pixelcolor::BinaryColor, prelude::*};
    struct Canvas {
        pixels: Vec<BinaryColor>,
    }
    impl OriginDimensions for Canvas {
        fn size(&self) -> Size {
            Size::new(400, 300)
        }
    }
    impl DrawTarget for Canvas {
        type Color = BinaryColor;
        type Error = core::convert::Infallible;
        fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
        where
            I: IntoIterator<Item = Pixel<Self::Color>>,
        {
            for Pixel(p, color) in pixels {
                if (0..400).contains(&p.x) && (0..300).contains(&p.y) {
                    self.pixels[p.y as usize * 400 + p.x as usize] = color;
                }
            }
            Ok(())
        }
    }
    let mut app = LivingDisplay::new(Settings::default(), 42);
    // CELL_SIZE=4 grid: far corner (99,61) covers pixels x 396..=399, y 270..=273.
    app.automaton.set(99, 61, 1);
    let mut canvas = Canvas {
        pixels: vec![BinaryColor::On; 400 * 300],
    };
    hmi_core::living::render(&mut canvas, &app, &hmi_core::DashboardState::default(), 0).unwrap();
    for y in [270, 271, 272, 273] {
        for x in [396, 397, 398, 399] {
            assert_eq!(canvas.pixels[y * 400 + x], BinaryColor::Off);
        }
    }
    assert_eq!(canvas.pixels[274 * 400 + 399], BinaryColor::On);
}

#[test]
fn sparse_methuselah_seed_also_uses_the_new_outer_territory() {
    let mut a = Automaton::empty(GRID_WIDTH, GRID_HEIGHT, Rule::Life, 42);
    a.reseed();
    assert_eq!(a.cell(GRID_WIDTH / 2 - 2, GRID_HEIGHT / 2 - 2), 1);
    // Soups for the 100x62 CELL_SIZE=4 field live at (5,5),(60,5),(5,32),(60,32).
    let quadrants = [
        (5..40, 5..30),
        (60..95, 5..30),
        (5..40, 32..57),
        (60..95, 32..57),
    ];
    for (xs, ys) in quadrants {
        assert!(
            ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
                .any(|(x, y)| a.cell(x, y) == 1),
            "new seed should have life beyond its center"
        );
    }
}

#[test]
fn radio_view_stays_open_until_key_returns() {
    let mut app = LivingDisplay::new(Settings::default(), 1);
    let t0 = 1_000;
    // Open via Settings -> RADIO hold.
    let _ = app.input(
        InputEvent { button: Button::Boot, gesture: Gesture::Click, held_ms: 0 },
        t0,
    );
    for _ in 0..10 {
        let _ = app.input(
            InputEvent { button: Button::Boot, gesture: Gesture::Click, held_ms: 0 },
            t0 + 1,
        );
    }
    let _ = app.input(
        InputEvent { button: Button::Boot, gesture: Gesture::LongPress, held_ms: 700 },
        t0 + 2,
    );
    assert_eq!(app.surface(t0 + 2), Surface::Radio);
    // Well past the old 60 s deadline it must still be open.
    assert_eq!(app.surface(t0 + 200_000), Surface::Radio);
    // KEY returns to Life; BOOT also leaves for Settings.
    let _ = app.input(
        InputEvent { button: Button::Key, gesture: Gesture::Click, held_ms: 0 },
        t0 + 200_000,
    );
    assert_ne!(app.surface(t0 + 200_001), Surface::Radio);
}
