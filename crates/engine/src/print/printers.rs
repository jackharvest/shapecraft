//! Printers the Print workspace knows: their build volume and how their plate looks. Bambu Lab's whole lineup,
//! some common others, and Custom for any size.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Printer {
    /// Stable id kept in settings ("bambu-h2s").
    pub id: &'static str,
    pub brand: &'static str,
    pub model: &'static str,
    /// Build volume (mm): width, depth, height.
    pub size: [f64; 3],
    pub nozzle: f64,
    pub plate: Plate,
}

/// How the plate is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Plate {
    /// Dark textured PEI with a bronze cast.
    TexturedDark,
    /// Gold textured spring steel.
    TexturedGold,
    /// Smooth black.
    SmoothBlack,
    /// Plain grey.
    Plain,
}

const fn p(id: &'static str, brand: &'static str, model: &'static str, size: [f64; 3], plate: Plate) -> Printer {
    Printer { id, brand, model, size, nozzle: 0.4, plate }
}

pub const PRINTERS: &[Printer] = &[
    p("bambu-h2s", "Bambu Lab", "H2S", [340.0, 320.0, 340.0], Plate::TexturedDark),
    p("bambu-h2d", "Bambu Lab", "H2D", [350.0, 320.0, 325.0], Plate::TexturedDark),
    p("bambu-h2d-pro", "Bambu Lab", "H2D Pro", [350.0, 320.0, 325.0], Plate::TexturedDark),
    p("bambu-h2c", "Bambu Lab", "H2C", [325.0, 320.0, 325.0], Plate::TexturedDark),
    p("bambu-x2d", "Bambu Lab", "X2D", [256.0, 256.0, 260.0], Plate::TexturedDark),
    p("bambu-x1c", "Bambu Lab", "X1 Carbon", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-x1e", "Bambu Lab", "X1E", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-p2s", "Bambu Lab", "P2S", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-p1s", "Bambu Lab", "P1S", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-p1p", "Bambu Lab", "P1P", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-a1", "Bambu Lab", "A1", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("bambu-a1-mini", "Bambu Lab", "A1 mini", [180.0, 180.0, 180.0], Plate::TexturedDark),
    p("prusa-core-one", "Prusa", "CORE One", [250.0, 220.0, 270.0], Plate::TexturedGold),
    p("prusa-mk4s", "Prusa", "MK4S", [250.0, 210.0, 220.0], Plate::TexturedGold),
    p("prusa-xl", "Prusa", "XL", [360.0, 360.0, 360.0], Plate::TexturedGold),
    p("prusa-mini", "Prusa", "MINI+", [180.0, 180.0, 180.0], Plate::TexturedGold),
    p("creality-k2-plus", "Creality", "K2 Plus", [350.0, 350.0, 350.0], Plate::SmoothBlack),
    p("creality-k1-max", "Creality", "K1 Max", [300.0, 300.0, 300.0], Plate::SmoothBlack),
    p("creality-k1c", "Creality", "K1C", [220.0, 220.0, 250.0], Plate::SmoothBlack),
    p("creality-ender3-v3", "Creality", "Ender-3 V3", [220.0, 220.0, 250.0], Plate::SmoothBlack),
    p("elegoo-centauri-carbon", "Elegoo", "Centauri Carbon", [256.0, 256.0, 256.0], Plate::TexturedDark),
    p("qidi-plus4", "Qidi", "Plus4", [305.0, 305.0, 280.0], Plate::SmoothBlack),
    p("voron-24-350", "Voron", "2.4 (350)", [350.0, 350.0, 340.0], Plate::TexturedGold),
];

/// The default: Bambu Lab H2S.
pub const DEFAULT: &str = "bambu-h2s";

pub fn find(id: &str) -> Option<&'static Printer> {
    PRINTERS.iter().find(|p| p.id == id)
}

/// The printer for a settings id, or a Custom one of `size` (id "custom").
pub fn resolve(id: &str, custom: [f64; 3]) -> Printer {
    find(id).copied().unwrap_or_else(|| {
        let ok = custom.iter().all(|v| v.is_finite() && (1.0..=100_000.0).contains(v));
        Printer { id: "custom", brand: "", model: "Custom", size: if ok { custom } else { [256.0; 3] }, nozzle: 0.4, plate: Plate::Plain }
    })
}

impl Printer {
    pub fn name(&self) -> String {
        if self.brand.is_empty() { self.model.to_string() } else { format!("{} {}", self.brand, self.model) }
    }
}
