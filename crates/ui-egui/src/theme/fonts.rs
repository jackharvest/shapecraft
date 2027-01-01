//! Fonts: the platform UI font when installed (never bundled), its semibold cut, a monospaced face for
//! dimensions, a symbol font for shortcut glyphs and CJK fallbacks.

use egui::{FontFamily, FontId};

pub const SEMIBOLD: &str = "semibold";

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// The language whose own letters come from the first East Asian font, for [`install_fonts`]; "" for all others, which
/// differ in nothing.
pub fn font_language() -> &'static str {
    match crate::i18n::current() {
        l @ ("简体中文" | "繁體中文" | "한국어") => l,
        _ => "",
    }
}

/// Uses the platform UI font when it's installed (it is never bundled), else egui's default. To be called again when
/// [`font_language`] changes.
pub fn install_fonts(ctx: &egui::Context) {
    install_fonts_for(ctx, font_language());
}

fn install_fonts_for(ctx: &egui::Context, language: &str) {
    use egui::epaint::text::{FontData, FontDefinitions, FontTweak, VariationCoords};
    let candidates = [
        "/System/Library/Fonts/SFNS.ttf",
        // iOS / iPadOS: the system font, variable (checked in the iOS 27.2 runtime). Without it the phone fell back
        // to egui's own face, which has no semibold.
        "/System/Library/Fonts/Core/SFUI.ttf",
        "/usr/share/fonts/truetype/inter/InterVariable.ttf",
        "/usr/share/fonts/inter/InterVariable.ttf",
        "/usr/share/fonts/opentype/inter/InterVariable.ttf",
        "/usr/share/fonts/cantarell/Cantarell-VF.otf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        // Android 12+: variable, with a weight axis.
        "/system/fonts/Roboto-Regular.ttf",
    ];
    let mut fonts = FontDefinitions::default();
    let semibold_family = FontFamily::Name(SEMIBOLD.into());
    let mut found = false;
    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else { continue };
        // The system draws its UI text with SF's Text optical size (17), which spaces letters wider than the file's
        // default Display size (28): without it every label came out 7-13% narrower than the system's at the
        // same point size.
        let sf = path.contains("/SF");
        let weight = |bytes: &[u8], w: f32| {
            let mut d = FontData::from_owned(bytes.to_vec());
            let coords = if sf { VariationCoords::new([(b"wght", w), (b"opsz", 17.0)]) } else { VariationCoords::new([(b"wght", w)]) };
            d.tweak = FontTweak { coords, ..Default::default() };
            d
        };
        // Segoe UI has no weight axis: its semibold is a file of its own.
        let semibold = if path.ends_with("segoeui.ttf") { std::fs::read(path.replace("segoeui", "seguisb")).ok() } else { None };
        fonts.font_data.insert("ui".into(), weight(&bytes, 430.0).into());
        fonts.font_data.insert("ui-semibold".into(), weight(semibold.as_deref().unwrap_or(&bytes), 620.0).into());
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "ui".into());
        }
        let mut semi = vec!["ui-semibold".to_string()];
        if let Some(rest) = fonts.families.get(&FontFamily::Proportional) {
            semi.extend(rest.iter().skip(1).cloned());
        }
        fonts.families.insert(semibold_family.clone(), semi);
        found = true;
        break;
    }
    // Dimension labels use the platform's monospaced UI face when there is one.
    for path in [
        "/System/Library/Fonts/SFNSMono.ttf",
        "/System/Library/Fonts/Core/SFUIMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "C:\\Windows\\Fonts\\consola.ttf",
        "/system/fonts/DroidSansMono.ttf",
    ] {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let mut d = FontData::from_owned(bytes);
        d.tweak = FontTweak { coords: VariationCoords::new([(b"wght", 560.0)]), ..Default::default() };
        fonts.font_data.insert("mono".into(), d.into());
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "mono".into());
        }
        break;
    }
    // Shortcut glyphs (⌘ ⇧ ⌥ ⌫) come from a symbol font when the UI font lacks them.
    for path in [
        "/System/Library/Fonts/Apple Symbols.ttf",
        "/System/Library/Fonts/Core/AppleSymbols.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        "C:\\Windows\\Fonts\\seguisym.ttf",
        // Android: has every symbol the interface uses (✓ ⌥ ⌃ ⌀ ∿ …), checked against Android 15's copy.
        "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
    ] {
        let Ok(bytes) = std::fs::read(path) else { continue };
        fonts.font_data.insert("symbols".into(), FontData::from_owned(bytes).into());
        for family in [FontFamily::Proportional, semibold_family.clone()] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.push("symbols".into());
            }
        }
        break;
    }
    // Japanese, Chinese and Korean names, from the system's own fonts, one per script at most. Most characters are in
    // several of them, each drawn its country's way: those of the app's language come first, or a Chinese label would have
    // its letters from two fonts (#262). All of them are in the one Noto file on Linux. Glyphs are only rasterized when
    // text needs them.
    let (japanese, korean) = ((JAPANESE_FONTS, &[][..]), (KOREAN_FONTS, KOREAN_FACES));
    let (simplified, traditional) = ((CHINESE_FONTS, CHINESE_FACES), (TRADITIONAL_FONTS, TRADITIONAL_FACES));
    let cjk = match language {
        "简体中文" => [simplified, japanese, korean],
        "繁體中文" => [traditional, japanese, korean],
        "한국어" => [korean, japanese, simplified],
        _ => [japanese, simplified, korean],
    };
    let ui_baseline = fonts.font_data.get("ui").and_then(|d| baseline((*d.font).as_ref(), d.index));
    let mut loaded = Vec::new();
    for (i, (paths, faces)) in cjk.into_iter().enumerate() {
        let Some((path, bytes)) = paths.iter().find_map(|p| std::fs::read(p).ok().map(|b| (*p, b))) else { continue };
        if loaded.contains(&path) {
            continue;
        }
        loaded.push(path);
        let name = format!("cjk{i}");
        let mut data = FontData::from_owned(bytes);
        data.index = ttc_face_index((*data.font).as_ref(), faces).unwrap_or(0);
        // Fonts are centered on each other, not set on one line: each is moved by what its baseline is off then.
        data.tweak.y_offset_factor = match (ui_baseline, baseline((*data.font).as_ref(), data.index)) {
            // Yu Gothic sits high beside Segoe UI (measured: 0.2 em).
            _ if path.ends_with("YuGothR.ttc") => 0.2,
            (Some(ui), Some(own)) => ui - own,
            _ => 0.0,
        };
        fonts.font_data.insert(name.clone(), data.into());
        for family in [FontFamily::Proportional, semibold_family.clone()] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.push(name.clone());
            }
        }
    }
    if !found {
        let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        fonts.families.insert(semibold_family, fallback);
    }
    ctx.set_fonts(fonts);
    // A missing glyph (a shortcut symbol on a system without it) must never take the app down.
    ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
}

/// How far below the middle of its line a font's baseline is, in em: what the text layout centers.
fn baseline(bytes: &[u8], index: u32) -> Option<f32> {
    use skrifa::MetadataProvider as _;
    let font = skrifa::FontRef::from_index(bytes, index).ok()?;
    let m = font.metrics(skrifa::instance::Size::new(1.0), skrifa::instance::LocationRef::default());
    let at = m.ascent - (m.ascent - m.descent + m.leading) / 2.0;
    at.is_finite().then_some(at)
}

const JAPANESE_FONTS: &[&str] = &[
    "C:\\Windows\\Fonts\\YuGothR.ttc",
    "C:\\Windows\\Fonts\\msgothic.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/System/Library/Fonts/Core/HiraginoKakuGothic.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansCJK-Regular.ttc",
];

const KOREAN_FONTS: &[&str] = &[
    "C:\\Windows\\Fonts\\malgun.ttf",
    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    "/System/Library/Fonts/Core/AppleSDGothicNeo.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansCJK-Regular.ttc",
];
const KOREAN_FACES: &[&str] = &["AppleSDGothicNeo-Regular", "NotoSansCJKkr-Regular"];

const TRADITIONAL_FONTS: &[&str] = &[
    "C:\\Windows\\Fonts\\msjh.ttc",
    "/System/Library/Fonts/LanguageSupport/PingFang.ttc",
    "/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved/PingFangUI.ttc",
    "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
    "/System/Library/Fonts/CorePrivate/PingFangUI.ttc",
    "/System/Library/Fonts/CoreAddition/PingFang.ttc",
    "/System/Library/Fonts/Core/PingFang.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Core/STHeiti Light.ttc",
    "/System/Library/Fonts/STHeiti Medium.ttc",
    "/System/Library/Fonts/Core/STHeiti Medium.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansCJK-Regular.ttc",
    "C:\\Windows\\Fonts\\msyh.ttc",
];
const TRADITIONAL_FACES: &[&str] = &[
    "PingFangTC-Regular",
    ".PingFangUITextTC-Default",
    "MicrosoftJhengHeiRegular",
    "STHeitiTC-Light",
    "STHeitiTC-Medium",
    "NotoSansCJKtc-Regular",
];

/// System Chinese font paths across Windows, macOS, and iOS/iPadOS (15 through current).
const CHINESE_FONTS: &[&str] = &[
    "C:\\Windows\\Fonts\\msyh.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    // iOS / iPadOS 11-17: PingFang collection (Simplified Chinese is not face 0; picked by name table).
    "/System/Library/Fonts/LanguageSupport/PingFang.ttc",
    // iOS / iPadOS 18+ and macOS 15+: PingFang moved into FontServices.
    "/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved/PingFangUI.ttc",
    "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
    "/System/Library/Fonts/CorePrivate/PingFangUI.ttc",
    "/System/Library/Fonts/CoreAddition/PingFang.ttc",
    "/System/Library/Fonts/Core/PingFang.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Core/STHeiti Light.ttc",
    "/System/Library/Fonts/STHeiti Medium.ttc",
    "/System/Library/Fonts/Core/STHeiti Medium.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansCJK-Regular.ttc",
];

/// Preferred PostScript face names inside a Chinese `.ttc` collection, in priority order.
const CHINESE_FACES: &[&str] = &[
    "PingFangSC-Regular",
    ".PingFangUITextSC-Default",
    "PingFangSC-Medium",
    "HiraginoSansGB-W3",
    "STHeitiSC-Light",
    "STHeitiSC-Medium",
    "NotoSansCJKsc-Regular",
];

/// Finds the face index of the highest-priority PostScript name in a TrueType Collection (`.ttc`).
fn ttc_face_index(bytes: &[u8], preferred: &[&str]) -> Option<u32> {
    if bytes.get(..4) != Some(b"ttcf") {
        return None;
    }
    let u16_at = |at: usize| bytes.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
    let u32_at = |at: usize| bytes.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let num_fonts = u32_at(8)?.min(128);
    let mut best: Option<(usize, u32)> = None;
    for face in 0..num_fonts {
        let Some(off) = u32_at(12 + (face as usize) * 4).map(|n| n as usize) else { continue };
        let Some(num_tables) = u16_at(off + 4).map(|n| (n as usize).min(128)) else { continue };
        let mut name_off = None;
        for t in 0..num_tables {
            let rec = off + 12 + t * 16;
            if bytes.get(rec..rec + 4) == Some(b"name") {
                name_off = u32_at(rec + 8).map(|n| n as usize);
                break;
            }
        }
        let Some(name_off) = name_off else { continue };
        let Some(count) = u16_at(name_off + 2).map(|n| (n as usize).min(512)) else { continue };
        let Some(str_off) = u16_at(name_off + 4).map(|n| name_off + n as usize) else { continue };
        for r in 0..count {
            let rec = name_off + 6 + r * 12;
            let (Some(pid), Some(eid), Some(nid), Some(len), Some(off_in)) =
                (u16_at(rec), u16_at(rec + 2), u16_at(rec + 6), u16_at(rec + 8), u16_at(rec + 10))
            else {
                break;
            };
            if nid != 6 {
                continue;
            }
            let start = str_off + off_in as usize;
            let Some(raw) = bytes.get(start..start + len as usize) else { continue };
            let ps = if pid == 3 && eid == 1 {
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes).collect();
                String::from_utf16_lossy(&units)
            } else if pid == 1 && eid == 0 {
                String::from_utf8_lossy(raw).into_owned()
            } else {
                continue;
            };
            if let Some(rank) = preferred.iter().position(|&want| want == ps)
                && best.is_none_or(|(b, _)| rank < b)
            {
                best = Some((rank, face));
            }
        }
    }
    best.map(|(_, face)| face)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Builds a minimal valid TTC whose faces carry only PostScript `name` records.
    fn fake_ttc(postscript_names: &[(&str, bool)]) -> Vec<u8> {
        let n = postscript_names.len();
        let header_len = 12 + 4 * n;
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&(n as u32).to_be_bytes());
        let offsets_pos = out.len();
        out.resize(header_len, 0);
        for (i, (ps, utf16)) in postscript_names.iter().enumerate() {
            let face_off = out.len() as u32;
            out[offsets_pos + i * 4..offsets_pos + (i + 1) * 4].copy_from_slice(&face_off.to_be_bytes());
            // SFNT header (12 bytes) + 1 table record (16 bytes) = 28 bytes before the name table.
            let name_off = face_off + 28;
            out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            out.extend_from_slice(&1u16.to_be_bytes());
            out.extend_from_slice(&[0; 6]);
            out.extend_from_slice(b"name");
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&name_off.to_be_bytes());
            let raw: Vec<u8> = if *utf16 { ps.encode_utf16().flat_map(u16::to_be_bytes).collect() } else { ps.as_bytes().to_vec() };
            let name_len = (6 + 12 + raw.len()) as u32;
            out.extend_from_slice(&name_len.to_be_bytes());
            // Name table: format 0, 1 record, string storage at offset 18.
            out.extend_from_slice(&0u16.to_be_bytes());
            out.extend_from_slice(&1u16.to_be_bytes());
            out.extend_from_slice(&18u16.to_be_bytes());
            let (pid, eid, lid): (u16, u16, u16) = if *utf16 { (3, 1, 0x0409) } else { (1, 0, 0) };
            out.extend_from_slice(&pid.to_be_bytes());
            out.extend_from_slice(&eid.to_be_bytes());
            out.extend_from_slice(&lid.to_be_bytes());
            out.extend_from_slice(&6u16.to_be_bytes());
            out.extend_from_slice(&(raw.len() as u16).to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes());
            out.extend_from_slice(&raw);
        }
        out
    }

    #[test]
    fn ttc_picker_selects_simplified_chinese_face_over_index_zero() {
        let pingfang = fake_ttc(&[("PingFangHK-Regular", true), ("PingFangTC-Regular", true), ("PingFangSC-Regular", true)]);
        assert_eq!(ttc_face_index(&pingfang, CHINESE_FACES), Some(2));
        let mac_roman = fake_ttc(&[("STHeitiTC-Light", false), ("STHeitiSC-Light", false)]);
        assert_eq!(ttc_face_index(&mac_roman, CHINESE_FACES), Some(1));
        assert_eq!(ttc_face_index(b"not a ttc", CHINESE_FACES), None);
    }

    #[test]
    fn chinese_fallback_includes_ios_pingfang_and_selects_sc_faces() {
        assert!(CHINESE_FONTS.contains(&"/System/Library/Fonts/LanguageSupport/PingFang.ttc"));
        assert!(CHINESE_FONTS.contains(&"/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved/PingFangUI.ttc"));
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/STHeiti Light.ttc") {
            assert_eq!(ttc_face_index(&bytes, CHINESE_FACES), Some(1));
        }
        if let Ok(bytes) = std::fs::read("/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved/PingFangUI.ttc") {
            assert_eq!(ttc_face_index(&bytes, CHINESE_FACES), Some(0));
        }
    }

    #[test]
    fn installed_fonts_cover_chinese_translations() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        // Only run the glyph check on hosts that actually have a Chinese system font installed.
        let has_zh = CHINESE_FONTS.iter().any(|p| std::path::Path::new(p).exists());
        if !has_zh {
            return;
        }
        let mut missing = Vec::new();
        ctx.begin_pass(egui::RawInput::default());
        for po in [include_str!("../../lang/zh_Hans.po"), include_str!("../../lang/zh_Hant.po")] {
            ctx.fonts_mut(|fonts| {
                let mut seen = std::collections::HashSet::new();
                for ch in po.chars().filter(|c| *c as u32 > 0x2E00) {
                    if !seen.insert(ch) {
                        continue;
                    }
                    let job = egui::text::LayoutJob::simple(ch.to_string(), body(14.0), egui::Color32::WHITE, f32::INFINITY);
                    let galley = fonts.layout_job(job);
                    if galley.rows.iter().flat_map(|r| r.glyphs.iter()).any(|g| g.chr == '\u{25A1}' || g.uv_rect.size.x == 0.0) {
                        missing.push(ch);
                    }
                }
            });
        }
        ctx.end_pass().textures_delta.clear();
        assert!(missing.is_empty(), "missing {} Chinese glyphs: {:?}", missing.len(), &missing[..missing.len().min(20)]);
    }

    /// #262: the characters of a label stand on one line, whichever fonts they come from, in each language.
    #[test]
    fn letters_of_different_fonts_stand_on_one_line() {
        for language in ["简体中文", "繁體中文", "日本語", "한국어", "English"] {
            let ctx = egui::Context::default();
            install_fonts_for(&ctx, language);
            ctx.begin_pass(egui::RawInput::default());
            ctx.fonts_mut(|fonts| {
                // (設 and 设, 语 and 語: some are in the Japanese font, some only in a Chinese one.)
                let job = egui::text::LayoutJob::simple("搜索设置語言语应用程序版".into(), body(40.0), egui::Color32::WHITE, f32::INFINITY);
                let galley = fonts.layout_job(job);
                let bottoms: Vec<f32> = galley.rows[0].glyphs.iter().map(|g| g.pos.y + g.uv_rect.offset.y + g.uv_rect.size.y).collect();
                let (lo, hi) = bottoms.iter().fold((f32::MAX, f32::MIN), |(l, h), y| (l.min(*y), h.max(*y)));
                // (Their shapes end up to 0.08 em apart.)
                assert!(hi - lo < 4.5, "{language}: {bottoms:?}");
            });
            ctx.end_pass().textures_delta.clear();
        }
    }
}
