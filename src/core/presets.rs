use super::settings::{AppSettings, DisplayMode, LyricsMotion, StripStyle};

pub struct LookPreset {
    pub name: &'static str,
    pub description: &'static str,
    style: StripStyle,
    display: DisplayMode,
    /// unsung, sung, next line, sub, outline
    colours: [&'static str; 5],
    outline_width: f64,
    glow: bool,
    word_lift: f64,
    word_glow: bool,
    bold: bool,
    /// Only presets with a card set the background colour and corner radius.
    card: Option<(&'static str, f64)>,
    background_opacity: f64,
    font_size: f64,
    font_family: &'static str,
}

impl LookPreset {
    pub fn apply(&self, s: &mut AppSettings) {
        s.strip_style = self.style;
        s.display = self.display;
        let [u, g, n, sub, o] = self.colours;
        s.unsung_color = u.into(); s.sung_color = g.into(); s.next_line_color = n.into(); s.sub_color = sub.into(); s.outline_color = o.into();
        s.outline_width = self.outline_width; s.glow = self.glow; s.word_lift = self.word_lift; s.word_glow = self.word_glow; s.bold = self.bold;
        if let Some((bg, radius)) = self.card { s.background_color = bg.into(); s.corner_radius = radius; }
        s.background_opacity = self.background_opacity;
        s.font_size = self.font_size;
        s.font_family = self.font_family.into();
    }
}

const SEGOE: &str = "Segoe UI";
const SEGOE_DISPLAY: &str = "Segoe UI Variable Display";
const YELLOW_PINK: [&str; 5] = ["#FFE14D", "#FF3D9A", "#FFE14D", "#E6FFFFFF", "#000000"];

pub static ALL: [LookPreset; 9] = [
    LookPreset { name: "Classic", description: "The original LycRomanise: the line being sung, the next one straight under it, yellow turning pink.",
        style: StripStyle::Classic, display: DisplayMode::RomanizedOnly, colours: YELLOW_PINK, outline_width: 1.5, glow: true,
        word_lift: 0.0, word_glow: false, bold: true, card: None, background_opacity: 0.0, font_size: 34.0, font_family: SEGOE },
    LookPreset { name: "Modern", description: "Original and romanized together, a bolder outline and a soft glow.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: YELLOW_PINK, outline_width: 3.0, glow: true,
        word_lift: 0.0, word_glow: false, bold: true, card: None, background_opacity: 0.0, font_size: 34.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Apple Music", description: "White words that light up and lift as they're sung, on frosted glass.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: ["#59FFFFFF", "#FFFFFF", "#73FFFFFF", "#B3FFFFFF", "#000000"],
        outline_width: 0.0, glow: true, word_lift: 3.0, word_glow: true, bold: true, card: Some(("#1C1C24", 22.0)),
        background_opacity: 0.55, font_size: 34.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Spotify", description: "Grey turning white on a dark card, like Spotify's lyrics.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: ["#7A7A7A", "#FFFFFF", "#9A9A9A", "#B3B3B3", "#000000"],
        outline_width: 0.0, glow: false, word_lift: 0.0, word_glow: false, bold: true, card: Some(("#121212", 14.0)),
        background_opacity: 0.9, font_size: 32.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Neon", description: "Cyan into magenta with a glow around the sung words.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: ["#7CF5FF", "#FF3DF2", "#7CF5FF", "#E6FFFFFF", "#1A0030"],
        outline_width: 2.0, glow: true, word_lift: 1.5, word_glow: true, bold: true, card: None, background_opacity: 0.0,
        font_size: 34.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Karaoke", description: "Big white words filling blue with a thick outline, like a karaoke screen.",
        style: StripStyle::Classic, display: DisplayMode::RomanizedOnly, colours: ["#FFFFFF", "#2E7DFF", "#FFFFFF", "#E6FFFFFF", "#000000"],
        outline_width: 4.0, glow: false, word_lift: 0.0, word_glow: false, bold: true, card: None, background_opacity: 0.0,
        font_size: 40.0, font_family: SEGOE },
    LookPreset { name: "Minimal", description: "Just the line being sung, small and quiet.",
        style: StripStyle::Minimal, display: DisplayMode::RomanizedOnly, colours: ["#B3FFFFFF", "#FFFFFF", "#80FFFFFF", "#B3FFFFFF", "#000000"],
        outline_width: 1.5, glow: true, word_lift: 0.0, word_glow: false, bold: false, card: None, background_opacity: 0.0,
        font_size: 28.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Sunset", description: "Peach turning coral.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: ["#FFD1A9", "#FF6B6B", "#FFD1A9", "#E6FFFFFF", "#2A0A0A"],
        outline_width: 2.5, glow: true, word_lift: 0.0, word_glow: false, bold: true, card: None, background_opacity: 0.0,
        font_size: 34.0, font_family: SEGOE_DISPLAY },
    LookPreset { name: "Mint", description: "Pale green turning bright green.",
        style: StripStyle::Minimal, display: DisplayMode::OriginalAndRomanized, colours: ["#C3F0CA", "#2ED573", "#C3F0CA", "#E6FFFFFF", "#002010"],
        outline_width: 2.5, glow: true, word_lift: 0.0, word_glow: false, bold: true, card: None, background_opacity: 0.0,
        font_size: 34.0, font_family: SEGOE_DISPLAY },
];

pub fn find(name: &str) -> Option<&'static LookPreset> { ALL.iter().find(|p| p.name == name) }

/// Display is left out: other settings pages change it too.
pub fn same_look(a: &AppSettings, b: &AppSettings) -> bool {
    let c = |x: &str, y: &str| x.eq_ignore_ascii_case(y);
    let d = |x: f64, y: f64| (x - y).abs() < 0.001;
    a.strip_style == b.strip_style && c(&a.unsung_color, &b.unsung_color) && c(&a.sung_color, &b.sung_color)
        && c(&a.next_line_color, &b.next_line_color) && c(&a.sub_color, &b.sub_color) && c(&a.outline_color, &b.outline_color)
        && d(a.outline_width, b.outline_width) && a.glow == b.glow && d(a.word_lift, b.word_lift) && a.word_glow == b.word_glow
        && a.bold == b.bold && c(&a.background_color, &b.background_color) && d(a.background_opacity, b.background_opacity)
        && d(a.corner_radius, b.corner_radius) && d(a.font_size, b.font_size) && c(&a.font_family, &b.font_family)
}

pub fn matching(s: &AppSettings) -> Option<&'static LookPreset> {
    ALL.iter().find(|p| { let mut t = s.clone(); p.apply(&mut t); same_look(&t, s) })
}

/// Used to undo a preset click, so Display and the preset name are copied too.
pub fn copy_look(from: &AppSettings, to: &mut AppSettings) {
    to.strip_style = from.strip_style; to.display = from.display;
    to.unsung_color = from.unsung_color.clone(); to.sung_color = from.sung_color.clone();
    to.next_line_color = from.next_line_color.clone(); to.sub_color = from.sub_color.clone(); to.outline_color = from.outline_color.clone();
    to.outline_width = from.outline_width; to.glow = from.glow; to.word_lift = from.word_lift; to.word_glow = from.word_glow;
    to.bold = from.bold; to.background_color = from.background_color.clone(); to.background_opacity = from.background_opacity;
    to.corner_radius = from.corner_radius; to.font_size = from.font_size; to.font_family = from.font_family.clone();
    to.look_preset = from.look_preset.clone();
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion { pub lift: f64, pub glow: f64, pub stagger: f64, pub scroll: f64, pub dim: f64 }

pub fn motion(m: LyricsMotion) -> Motion {
    let (lift, glow, stagger, scroll, dim) = match m {
        LyricsMotion::Glow => (1.5, 1.0, 0.18, 9.0, 0.42),
        LyricsMotion::Float => (7.0, 0.5, 0.28, 7.0, 0.42),
        LyricsMotion::Calm => (0.0, 0.0, 0.0, 6.0, 0.55),
        LyricsMotion::Snappy => (2.0, 0.3, 0.05, 18.0, 0.4),
        LyricsMotion::AppleMusic => (2.5, 0.5, 0.18, 9.0, 0.42),
    };
    Motion { lift, glow, stagger, scroll, dim }
}

pub const MOTION_NAMES: [(LyricsMotion, &str); 5] = [
    (LyricsMotion::AppleMusic, "Apple Music"), (LyricsMotion::Glow, "Glow"), (LyricsMotion::Float, "Float"),
    (LyricsMotion::Calm, "Calm"), (LyricsMotion::Snappy, "Snappy"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_is_recognised_after_applying_it() {
        for p in &ALL {
            let mut s = AppSettings::default();
            p.apply(&mut s);
            assert_eq!(matching(&s).map(|m| m.name), Some(p.name));
        }
    }

    #[test]
    fn own_colours_match_no_preset() {
        let s = AppSettings { unsung_color: "#000000".into(), ..Default::default() };
        assert!(matching(&s).is_none());
    }
}
