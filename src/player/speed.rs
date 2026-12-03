//! Playback speed: the steps the player offers, from half speed to double.

use serde::{Deserialize, Serialize};

/// A playback speed from [`Speed::ALL`], kept as a percentage so settings and comparisons stay
/// exact. Saved as that number; one that isn't a step (an edited settings file) snaps to the
/// nearest step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u16", into = "u16")]
pub struct Speed(u16);

impl Speed {
    pub const NORMAL: Self = Self(100);
    /// The steps, slowest first.
    pub const ALL: [Self; 7] = [
        Self(50),
        Self(75),
        Self::NORMAL,
        Self(125),
        Self(150),
        Self(175),
        Self(200),
    ];

    /// How many times faster than normal: 1.5 for 1.5×.
    pub fn factor(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    /// "1×", "0.75×", "1.5×".
    pub fn label(self) -> String {
        let (whole, hundredths) = (self.0 / 100, self.0 % 100);
        match hundredths {
            0 => format!("{whole}×"),
            h if h % 10 == 0 => format!("{whole}.{}×", h / 10),
            h => format!("{whole}.{h:02}×"),
        }
    }

    /// The next step up, or this one at the top.
    pub fn faster(self) -> Self {
        Self::ALL.into_iter().find(|s| s.0 > self.0).unwrap_or(self)
    }

    /// The next step down, or this one at the bottom.
    pub fn slower(self) -> Self {
        Self::ALL
            .into_iter()
            .rev()
            .find(|s| s.0 < self.0)
            .unwrap_or(self)
    }
}

impl Default for Speed {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl From<u16> for Speed {
    /// The step nearest `percent` (the slower one on a tie).
    fn from(percent: u16) -> Self {
        Self::ALL
            .into_iter()
            .min_by_key(|s| s.0.abs_diff(percent))
            .unwrap_or(Self::NORMAL)
    }
}

impl From<Speed> for u16 {
    fn from(speed: Speed) -> Self {
        speed.0
    }
}

#[cfg(test)]
mod tests {
    use super::Speed;

    #[test]
    fn labels_read_like_other_players() {
        let labels: Vec<String> = Speed::ALL.into_iter().map(Speed::label).collect();
        assert_eq!(
            labels,
            ["0.5×", "0.75×", "1×", "1.25×", "1.5×", "1.75×", "2×"],
            "one label per step"
        );
    }

    #[test]
    fn factors_match_the_labels() {
        assert!(
            (Speed::from(150).factor() - 1.5).abs() < f32::EPSILON,
            "1.5× plays 1.5 times as fast"
        );
        assert!(
            (Speed::NORMAL.factor() - 1.0).abs() < f32::EPSILON,
            "normal is 1"
        );
    }

    #[test]
    fn steps_stop_at_either_end() {
        assert_eq!(Speed::NORMAL.faster(), Speed::from(125), "one step up");
        assert_eq!(Speed::NORMAL.slower(), Speed::from(75), "one step down");
        let top = Speed::ALL[Speed::ALL.len() - 1];
        assert_eq!(top.faster(), top, "2× is the fastest");
        assert_eq!(Speed::ALL[0].slower(), Speed::ALL[0], "0.5× is the slowest");
    }

    #[test]
    fn odd_saved_values_snap_to_a_step() {
        assert_eq!(Speed::from(130), Speed::from(125), "nearest step");
        assert_eq!(Speed::from(0), Speed::ALL[0], "below the range");
        assert_eq!(Speed::from(1000), Speed::from(200), "above the range");
    }

    #[test]
    fn saves_as_a_percentage() {
        let json = serde_json::to_string(&Speed::from(175)).unwrap_or_default();
        assert_eq!(json, "175", "the percentage");
        let back: Option<Speed> = serde_json::from_str("140").ok();
        assert_eq!(back, Some(Speed::from(150)), "snapped on load");
    }
}
