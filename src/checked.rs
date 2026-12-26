#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextPercent(u32);

impl TextPercent {
    pub const MIN: Self = Self(80);
    pub const MAX: Self = Self(200);
    const STEP: u32 = 10;

    pub fn nearest(percent: u32) -> Self {
        let steps = percent.saturating_add(Self::STEP / 2) / Self::STEP;
        Self((steps * Self::STEP).clamp(Self::MIN.0, Self::MAX.0))
    }

    pub fn larger(self) -> Self {
        Self::nearest(self.0 + Self::STEP)
    }

    pub fn smaller(self) -> Self {
        Self::nearest(self.0 - Self::STEP)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

impl Default for TextPercent {
    fn default() -> Self {
        Self(100)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoadbookFontPercent(u32);

impl RoadbookFontPercent {
    pub const MIN: Self = Self(80);
    pub const MAX: Self = Self(220);
    const STEP: u32 = 10;
    pub const PRESETS: [(u32, &'static str); 6] = [
        (80, "Compact (80%)"),
        (100, "Standard (100%)"),
        (120, "Large (120%)"),
        (150, "Bike — Handlebar (150%)"),
        (180, "Bike — Extra Large (180%)"),
        (200, "Bike — Max (200%)"),
    ];

    pub fn nearest(percent: u32) -> Self {
        let steps = percent.saturating_add(Self::STEP / 2) / Self::STEP;
        Self((steps * Self::STEP).clamp(Self::MIN.0, Self::MAX.0))
    }

    pub fn larger(self) -> Self {
        Self::nearest(self.0 + Self::STEP)
    }

    pub fn smaller(self) -> Self {
        Self::nearest(self.0 - Self::STEP)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

impl Default for RoadbookFontPercent {
    fn default() -> Self {
        Self(100)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextScale(f32);

impl TextScale {
    pub fn new(scale: f32) -> Option<Self> {
        (scale > 0. && scale.is_finite()).then_some(Self(scale))
    }

    pub fn get(self) -> f32 {
        self.0
    }
}

impl Default for TextScale {
    fn default() -> Self {
        Self(1.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadiusKm(f64);

impl RadiusKm {
    pub const MIN: f64 = 1.0;
    pub const MAX: f64 = 20.0;
    pub const PRESETS: [f64; 5] = [2.0, 3.0, 5.0, 10.0, 15.0];

    pub fn clamped(km: f64) -> Self {
        if !km.is_finite() {
            return Self::default();
        }
        Self(km.clamp(Self::MIN, Self::MAX))
    }

    pub fn get(self) -> f64 {
        self.0
    }

    pub fn meters(self) -> u32 {
        (self.0 * 1000.0).round() as u32
    }

    pub fn label(self) -> String {
        if (self.0 - self.0.round()).abs() < 1e-6 {
            format!("±{} km", self.0.round() as i32)
        } else {
            format!("±{:.1} km", self.0)
        }
    }
}

impl Default for RadiusKm {
    fn default() -> Self {
        Self(5.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_percent_snaps_and_clamps() {
        assert_eq!(TextPercent::nearest(134).get(), 130);
        assert_eq!(TextPercent::nearest(135).get(), 140);
        assert_eq!(TextPercent::nearest(10).get(), 80);
        assert_eq!(TextPercent::nearest(999).get(), 200);
        assert_eq!(TextPercent::default().larger().get(), 110);
        assert_eq!(TextPercent::default().smaller().get(), 90);
    }

    #[test]
    fn roadbook_font_percent_snaps_and_clamps() {
        assert_eq!(RoadbookFontPercent::default().get(), 100);
        assert_eq!(RoadbookFontPercent::nearest(154).get(), 150);
        assert_eq!(RoadbookFontPercent::nearest(155).get(), 160);
        assert_eq!(RoadbookFontPercent::nearest(20).get(), 80);
        assert_eq!(RoadbookFontPercent::nearest(999).get(), 220);
        assert_eq!(RoadbookFontPercent::default().larger().get(), 110);
        assert_eq!(RoadbookFontPercent::default().smaller().get(), 90);
    }

    #[test]
    fn radius_km_clamps_and_formats() {
        assert_eq!(RadiusKm::default().get(), 5.0);
        assert_eq!(RadiusKm::default().meters(), 5000);
        assert_eq!(RadiusKm::default().label(), "±5 km");
        assert_eq!(RadiusKm::clamped(0.1).get(), 1.0);
        assert_eq!(RadiusKm::clamped(99.0).get(), 20.0);
        assert_eq!(RadiusKm::clamped(f64::NAN).get(), 5.0);
        assert_eq!(RadiusKm::clamped(2.5).label(), "±2.5 km");
    }
}
