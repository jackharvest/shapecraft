//! Real filament colours, so a model's colours can be the spools people own instead of something slightly off.
//! Bambu Lab's PLA Basic, PLA Matte and PETG HF (names and colours as the maker publishes them).

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Spool {
    pub line: &'static str,
    pub name: &'static str,
    /// 0xRRGGBB.
    pub rgb: u32,
}

impl Spool {
    /// sRGB 0..1.
    pub fn color(&self) -> [f32; 3] {
        [((self.rgb >> 16) & 255) as f32 / 255.0, ((self.rgb >> 8) & 255) as f32 / 255.0, (self.rgb & 255) as f32 / 255.0]
    }

    pub fn label(&self) -> String {
        format!("Bambu {} {}", self.line, self.name)
    }

    pub fn hex(&self) -> String {
        format!("#{:06X}", self.rgb)
    }
}

pub const SPOOLS: &[Spool] = &[
    Spool { line: "PLA Basic", name: "Orange", rgb: 0xFF6A13 },
    Spool { line: "PLA Basic", name: "Pumpkin Orange", rgb: 0xFF9016 },
    Spool { line: "PLA Basic", name: "Blue Gray", rgb: 0x5B6579 },
    Spool { line: "PLA Basic", name: "Cobalt Blue", rgb: 0x0056B8 },
    Spool { line: "PLA Basic", name: "Turquoise", rgb: 0x00B1B7 },
    Spool { line: "PLA Basic", name: "Cyan", rgb: 0x0086D6 },
    Spool { line: "PLA Basic", name: "Blue", rgb: 0x0A2989 },
    Spool { line: "PLA Basic", name: "Gray", rgb: 0x8E9089 },
    Spool { line: "PLA Basic", name: "Silver", rgb: 0xA6A9AA },
    Spool { line: "PLA Basic", name: "Light Gray", rgb: 0xD1D3D5 },
    Spool { line: "PLA Basic", name: "Dark Gray", rgb: 0x545454 },
    Spool { line: "PLA Basic", name: "Mistletoe Green", rgb: 0x3F8E43 },
    Spool { line: "PLA Basic", name: "Bright Green", rgb: 0xBECF00 },
    Spool { line: "PLA Basic", name: "Bambu Green", rgb: 0x00AE42 },
    Spool { line: "PLA Basic", name: "Black", rgb: 0x000000 },
    Spool { line: "PLA Basic", name: "Brown", rgb: 0x9D432C },
    Spool { line: "PLA Basic", name: "Cocoa Brown", rgb: 0x6F5034 },
    Spool { line: "PLA Basic", name: "Beige", rgb: 0xF7E6DE },
    Spool { line: "PLA Basic", name: "Pink", rgb: 0xF55A74 },
    Spool { line: "PLA Basic", name: "Indigo Purple", rgb: 0x482960 },
    Spool { line: "PLA Basic", name: "Purple", rgb: 0x5E43B7 },
    Spool { line: "PLA Basic", name: "Magenta", rgb: 0xEC008C },
    Spool { line: "PLA Basic", name: "Red", rgb: 0xC12E1F },
    Spool { line: "PLA Basic", name: "Maroon Red", rgb: 0x9D2235 },
    Spool { line: "PLA Basic", name: "Hot Pink", rgb: 0xF5547C },
    Spool { line: "PLA Basic", name: "Jade White", rgb: 0xFFFFFF },
    Spool { line: "PLA Basic", name: "Yellow", rgb: 0xF4EE2A },
    Spool { line: "PLA Basic", name: "Sunflower Yellow", rgb: 0xFEC600 },
    Spool { line: "PLA Basic", name: "Bronze", rgb: 0x847D48 },
    Spool { line: "PLA Basic", name: "Gold", rgb: 0xE4BD68 },
    Spool { line: "PLA Matte", name: "Mandarin Orange", rgb: 0xF99963 },
    Spool { line: "PLA Matte", name: "Sky Blue", rgb: 0x56B7E6 },
    Spool { line: "PLA Matte", name: "Marine Blue", rgb: 0x0078BF },
    Spool { line: "PLA Matte", name: "Ice Blue", rgb: 0xA3D8E1 },
    Spool { line: "PLA Matte", name: "Dark Blue", rgb: 0x042F56 },
    Spool { line: "PLA Matte", name: "Nardo Gray", rgb: 0x757575 },
    Spool { line: "PLA Matte", name: "Ash Gray", rgb: 0x9B9EA0 },
    Spool { line: "PLA Matte", name: "Apple Green", rgb: 0xC2E189 },
    Spool { line: "PLA Matte", name: "Grass Green", rgb: 0x61C680 },
    Spool { line: "PLA Matte", name: "Dark Green", rgb: 0x68724D },
    Spool { line: "PLA Matte", name: "Charcoal", rgb: 0x000000 },
    Spool { line: "PLA Matte", name: "Dark Chocolate", rgb: 0x4D3324 },
    Spool { line: "PLA Matte", name: "Latte Brown", rgb: 0xD3B7A7 },
    Spool { line: "PLA Matte", name: "Dark Brown", rgb: 0x7D6556 },
    Spool { line: "PLA Matte", name: "Caramel", rgb: 0xAE835B },
    Spool { line: "PLA Matte", name: "Sakura Pink", rgb: 0xE8AFCF },
    Spool { line: "PLA Matte", name: "Lilac Purple", rgb: 0xAE96D4 },
    Spool { line: "PLA Matte", name: "Scarlet Red", rgb: 0xDE4343 },
    Spool { line: "PLA Matte", name: "Terracotta", rgb: 0xB15533 },
    Spool { line: "PLA Matte", name: "Plum", rgb: 0x950051 },
    Spool { line: "PLA Matte", name: "Dark Red", rgb: 0xBB3D43 },
    Spool { line: "PLA Matte", name: "Ivory White", rgb: 0xFFFFFF },
    Spool { line: "PLA Matte", name: "Bone White", rgb: 0xCBC6B8 },
    Spool { line: "PLA Matte", name: "Lemon Yellow", rgb: 0xF7D959 },
    Spool { line: "PLA Matte", name: "Desert Tan", rgb: 0xE8DBB7 },
    Spool { line: "PETG HF", name: "Orange", rgb: 0xF75403 },
    Spool { line: "PETG HF", name: "Blue", rgb: 0x002E96 },
    Spool { line: "PETG HF", name: "Lake Blue", rgb: 0x1F79E5 },
    Spool { line: "PETG HF", name: "Gray", rgb: 0xADB1B2 },
    Spool { line: "PETG HF", name: "Dark Gray", rgb: 0x515151 },
    Spool { line: "PETG HF", name: "Green", rgb: 0x00AE42 },
    Spool { line: "PETG HF", name: "Lime Green", rgb: 0x6EE53C },
    Spool { line: "PETG HF", name: "Forest Green", rgb: 0x39541A },
    Spool { line: "PETG HF", name: "Black", rgb: 0x000000 },
    Spool { line: "PETG HF", name: "Peanut Brown", rgb: 0x875718 },
    Spool { line: "PETG HF", name: "Red", rgb: 0xBC0900 },
    Spool { line: "PETG HF", name: "White", rgb: 0xFFFFFF },
    Spool { line: "PETG HF", name: "Yellow", rgb: 0xFFD00B },
    Spool { line: "PETG HF", name: "Cream", rgb: 0xF9DFB9 },
];

/// CIELAB of an sRGB colour (D65).
pub fn lab(c: [f32; 3]) -> [f64; 3] {
    let lin = |v: f32| {
        let v = f64::from(v.clamp(0.0, 1.0));
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let [r, g, b] = c.map(lin);
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// How far apart two colours look (CIE76 ΔE: about 2 is just noticeable).
pub fn delta_e(a: [f32; 3], b: [f32; 3]) -> f64 {
    let (a, b) = (lab(a), lab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The nearest spool to a colour, and how far off the colour is.
pub fn nearest(c: [f32; 3]) -> (&'static Spool, f64) {
    let mut best = (&SPOOLS[0], f64::INFINITY);
    for s in SPOOLS {
        let d = delta_e(c, s.color());
        if d < best.1 {
            best = (s, d);
        }
    }
    best
}

/// A colour that is the spool's (within rounding).
pub const EXACT: f64 = 0.6;
/// Closer than this, a colour is taken as an off version of the spool (rather than a colour of its own).
pub const SLIGHTLY_OFF: f64 = 12.0;
