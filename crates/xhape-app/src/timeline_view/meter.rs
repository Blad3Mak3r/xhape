//! Fader and level meter maths for the track headers (`src/audio/level.ts`): the taper between a fader
//! position and dB, and the segments a peak lights.

pub const FADER_MIN_DB: f32 = -60.0;
pub const FADER_MAX_DB: f32 = 6.0;
pub const METER_SEGMENTS: i32 = 24;
const METER_FLOOR_DB: f32 = -60.0;
const SEGMENT_DB: f32 = -METER_FLOOR_DB / METER_SEGMENTS as f32;
/// The bar falls this fast; it rises at once, so a short peak is never missed.
const FALL_DB_PER_S: f32 = 24.0;

/// Fader position (0 to 1) against dB, as straight pieces: more travel around 0 dB than near -inf.
const TAPER: [(f32, f32); 5] = [
    (0.0, FADER_MIN_DB),
    (0.25, -30.0),
    (0.5, -12.0),
    (0.8, 0.0),
    (1.0, FADER_MAX_DB),
];

/// The position of a fader at `db`.
pub fn db_to_fader(db: f32) -> f32 {
    let db = db.clamp(FADER_MIN_DB, FADER_MAX_DB);
    for pair in TAPER.windows(2) {
        let ((p0, d0), (p1, d1)) = (pair[0], pair[1]);
        if db <= d1 {
            return p0 + (db - d0) / (d1 - d0) * (p1 - p0);
        }
    }
    1.0
}

/// The gain, to a tenth of a dB, of a fader at `position` (0 to 1).
pub fn fader_to_db(position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    for pair in TAPER.windows(2) {
        let ((p0, d0), (p1, d1)) = (pair[0], pair[1]);
        if position <= p1 {
            let db = d0 + (position - p0) / (p1 - p0) * (d1 - d0);
            return (db * 10.0).round() / 10.0;
        }
    }
    FADER_MAX_DB
}

/// "+3.0", "-6.0", "0.0", and "-inf" at the bottom of the fader.
pub fn format_db(db: f32) -> String {
    if db.is_nan() || db <= FADER_MIN_DB {
        return "-inf".into();
    }
    let text = format!("{:.1}", db.abs());
    match db.partial_cmp(&0.0) {
        Some(std::cmp::Ordering::Greater) => format!("+{text}"),
        Some(std::cmp::Ordering::Less) if text != "0.0" => format!("-{text}"),
        _ => text,
    }
}

/// dBFS of a linear peak; silence is -inf.
pub fn db_from_linear(peak: f32) -> f32 {
    if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        f32::NEG_INFINITY
    }
}

/// How many segments are lit for a level: one as soon as it clears the floor.
pub fn lit_segments(db: f32) -> i32 {
    if db > METER_FLOOR_DB {
        (((db - METER_FLOOR_DB) / SEGMENT_DB).ceil() as i32).min(METER_SEGMENTS)
    } else {
        0
    }
}

/// What a meter remembers between frames: the bar in dBFS, which falls slowly.
#[derive(Debug, Clone, Copy)]
pub struct Bar(pub f32);

impl Default for Bar {
    fn default() -> Self {
        Self(f32::NEG_INFINITY)
    }
}

impl Bar {
    /// Advances by `dt_ms` given the peak in dBFS since the last step; answers the lit segments.
    pub fn step(&mut self, peak_db: f32, dt_ms: f32) -> i32 {
        self.0 = peak_db.max(self.0 - FALL_DB_PER_S * dt_ms / 1000.0);
        lit_segments(self.0)
    }

    pub fn settled(&self) -> bool {
        self.0 <= METER_FLOOR_DB || self.0.is_nan()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_should_sit_at_four_fifths_of_the_travel() {
        assert!((db_to_fader(0.0) - 0.8).abs() < 1e-6);
        assert_eq!(db_to_fader(-60.0), 0.0);
        assert_eq!(db_to_fader(6.0), 1.0);
    }

    #[test]
    fn format_db_should_sign_and_round_to_a_tenth() {
        assert_eq!(format_db(0.0), "0.0");
        assert_eq!(format_db(-6.04), "-6.0");
        assert_eq!(format_db(3.0), "+3.0");
        assert_eq!(format_db(-60.0), "-inf");
    }

    #[test]
    fn a_meter_should_rise_at_once_and_fall_slowly() {
        let mut bar = Bar::default();
        assert_eq!(bar.step(0.0, 16.0), 24);
        let fell = bar.step(f32::NEG_INFINITY, 1000.0);
        assert!(fell < 24 && fell > 12);
    }

    #[test]
    fn the_fader_should_give_back_the_gain_it_was_put_at() {
        for db in [-30.0, -12.0, -3.5, 0.0, 3.0] {
            assert!((fader_to_db(db_to_fader(db)) - db).abs() <= 0.1, "{db}");
        }
        assert_eq!(fader_to_db(1.0), FADER_MAX_DB);
    }
}
