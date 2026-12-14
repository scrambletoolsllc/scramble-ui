use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use iced::Font;
use iced::advanced::graphics::text::cosmic_text::fontdb::{Database, ID};
use iced::advanced::graphics::text::cosmic_text::skrifa::prelude::{
    FontRef, LocationRef, MetadataProvider, Size,
};
use iced::advanced::graphics::text::font_system;

/// Family names leaked so far, each once.
static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// The families of the fixed width fonts installed, sorted.
pub fn families() -> Vec<String> {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(fixed_width_families).clone()
}

fn fixed_width_families() -> Vec<String> {
    let Ok(mut system) = font_system().write() else {
        return Vec::new();
    };
    let database = system.raw().db();
    let flagged: BTreeSet<&str> = database
        .faces()
        .filter(|face| face.monospaced)
        .filter_map(|face| face.families.first().map(|(name, _)| name.as_str()))
        .collect();
    let mut measured = BTreeSet::new();
    let mut checked = BTreeSet::new();
    for face in database.faces() {
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        if flagged.contains(name.as_str()) || !checked.insert(name.as_str()) {
            continue;
        }
        if letters_share_a_width(database, face.id) {
            measured.insert(name.as_str());
        }
    }
    let mut families: Vec<String> = flagged
        .union(&measured)
        .filter(|name| !pictures(name))
        .map(|name| (*name).to_owned())
        .collect();
    families.sort_by_key(|name| name.to_lowercase());
    families
}

/// The families of the fonts installed that draw text, sorted: not icon, emoji or logo fonts.
pub fn all_families() -> Vec<String> {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(every_family).clone()
}

fn every_family() -> Vec<String> {
    let Ok(mut system) = font_system().write() else {
        return Vec::new();
    };
    let database = system.raw().db();
    // Each family's first face stands for it.
    let mut faces: BTreeMap<&str, ID> = BTreeMap::new();
    for face in database.faces() {
        if let Some((name, _)) = face.families.first() {
            faces.entry(name.as_str()).or_insert(face.id);
        }
    }
    let mut families: Vec<String> = faces
        .into_iter()
        .filter(|(name, id)| !pictures(name) && draws_letters(database, *id))
        .map(|(name, _)| name.to_owned())
        .collect();
    families.sort_by_key(|name| name.to_lowercase());
    families
}

/// `family` when it is installed, otherwise `fallback`.
pub fn any_font(family: Option<&str>, fallback: Font) -> Font {
    family
        .filter(|family| !family.is_empty())
        .filter(|family| all_families().iter().any(|known| known == family))
        .map_or(fallback, |family| Font::with_name(leaked(family)))
}

/// How far below the middle of a line of `font` its letters' middle sits, in ems: halfway between the middles of its
/// lowercase and capital letters, as the text is laid out, in a font that stands in for it where it has no letters.
pub fn letters_middle(font: Font) -> f32 {
    static FOUND: Mutex<Vec<(Font, f32)>> = Mutex::new(Vec::new());
    let mut found = FOUND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, middle)) = found.iter().find(|(known, _)| *known == font) {
        return *middle;
    }
    let middle = measured_middle(font).unwrap_or(0.0);
    found.push((font, middle));
    middle
}

fn measured_middle(font: Font) -> Option<f32> {
    use iced::advanced::graphics::text::cosmic_text::skrifa::GlyphId;
    use iced::advanced::graphics::text::cosmic_text::{Buffer, Metrics, Shaping};
    const SIZE: f32 = 100.0;
    let mut system = font_system().write().ok()?;
    let raw = system.raw();
    let mut buffer = Buffer::new(raw, Metrics::new(SIZE, SIZE * 1.3));
    // Common letters, so the line is as high as one of text, with the two whose ink is measured.
    let attributes = iced::advanced::graphics::text::to_attributes(font);
    buffer.set_text(raw, "xHaeo", &attributes, Shaping::Advanced, None);
    buffer.shape_until_scroll(raw, false);
    let run = buffer.layout_runs().next()?;
    let database = raw.db();
    let middles: Vec<f32> = run
        .glyphs
        .iter()
        .filter(|glyph| matches!(run.text.get(glyph.start..glyph.end), Some("x" | "H")))
        .filter_map(|glyph| {
            let ink = database
                .with_face_data(glyph.font_id, |data, index| {
                    let face = FontRef::from_index(data, index).ok()?;
                    face.glyph_metrics(Size::new(glyph.font_size), LocationRef::default())
                        .bounds(GlyphId::new(u32::from(glyph.glyph_id)))
                })
                .flatten()?;
            // The font's heights go up from the baseline; the line's go down from its top.
            Some(run.line_y + glyph.y - (ink.y_min + ink.y_max) / 2.0)
        })
        .collect();
    if middles.is_empty() {
        return None;
    }
    let ink = middles.iter().sum::<f32>() / middles.len() as f32;
    Some((ink - (run.line_top + run.line_height / 2.0)) / SIZE)
}

/// Whether a face draws the letters of a script, as a text font does, in any script: a logo or icon font draws few or
/// none, though it may map some letters.
fn draws_letters(database: &Database, id: ID) -> bool {
    const ENOUGH: usize = 16;
    database
        .with_face_data(id, |data, index| {
            let Ok(font) = FontRef::from_index(data, index) else {
                return false;
            };
            let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
            font.charmap()
                .mappings()
                .filter(|(code, _)| char::from_u32(*code).is_some_and(char::is_alphabetic))
                .filter(|(_, glyph)| {
                    metrics
                        .bounds(*glyph)
                        .is_some_and(|ink| ink.x_max > ink.x_min && ink.y_max > ink.y_min)
                })
                .take(ENOUGH)
                .count()
                == ENOUGH
        })
        .unwrap_or(false)
}

/// Whether a face's letters and digits share one width, though the font may not say so.
fn letters_share_a_width(database: &Database, id: ID) -> bool {
    database
        .with_face_data(id, |data, index| {
            let Ok(font) = FontRef::from_index(data, index) else {
                return false;
            };
            let charmap = font.charmap();
            let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
            let width = |character| {
                charmap
                    .map(character)
                    .and_then(|glyph| metrics.advance_width(glyph))
            };
            let zero = width('0');
            zero.is_some() && "ilmMW".chars().all(|character| width(character) == zero)
        })
        .unwrap_or(false)
}

/// Icon and emoji fonts, which report fixed width but have no letters.
fn pictures(family: &str) -> bool {
    family
        .split(|character: char| !character.is_alphanumeric())
        .map(str::to_lowercase)
        .any(|word| {
            matches!(
                word.as_str(),
                "emoji" | "symbol" | "symbols" | "icon" | "icons"
            )
        })
}

/// `family` when it is installed and fixed width, otherwise the system's fixed width font.
pub fn font(family: Option<&str>) -> Font {
    let installed = families();
    let known = |family: &&str| installed.iter().any(|known| known == family);
    family
        .filter(|family| !family.is_empty())
        .filter(known)
        .or_else(|| system_family().filter(known))
        .map_or(Font::MONOSPACE, |family| Font::with_name(leaked(family)))
}

/// The family fontconfig matches to `monospace`, where there is fontconfig.
fn system_family() -> Option<&'static str> {
    static FAMILY: OnceLock<Option<String>> = OnceLock::new();
    FAMILY.get_or_init(fontconfig_monospace).as_deref()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn fontconfig_monospace() -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["--format", "%{family[0]}", "monospace"])
        .output()
        .ok()?;
    let family = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && !family.is_empty()).then_some(family)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn fontconfig_monospace() -> Option<String> {
    None
}

fn leaked(family: &str) -> &'static str {
    let Ok(mut names) = NAMES.lock() else {
        return Box::leak(family.to_owned().into_boxed_str());
    };
    if let Some(name) = names.iter().find(|name| **name == family) {
        return name;
    }
    let name: &'static str = Box::leak(family.to_owned().into_boxed_str());
    names.push(name);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_and_emoji_fonts_are_left_out() {
        assert!(pictures("Material Symbols Rounded"));
        assert!(pictures("Noto Color Emoji"));
        assert!(pictures("Phosphor-Icons"));
        assert!(!pictures("CaskaydiaMono Nerd Font Mono"));
        assert!(!pictures("Liberation Mono"));
    }

    #[test]
    fn only_fonts_that_draw_letters_show_text() {
        let mut database = Database::new();
        database.load_font_data(include_bytes!("../../assets/fonts/RobotoFlex.ttf").to_vec());
        database.load_font_data(
            include_bytes!("../../assets/fonts/MaterialSymbolsRounded.ttf").to_vec(),
        );
        let faces: Vec<ID> = database.faces().map(|face| face.id).collect();
        assert!(draws_letters(&database, faces[0]));
        assert!(!draws_letters(&database, faces[1]));
    }

    #[test]
    fn a_proportional_font_does_not_measure_fixed_width() {
        let mut database = Database::new();
        database.load_font_data(include_bytes!("../../assets/fonts/RobotoFlex.ttf").to_vec());
        let face = database.faces().next().unwrap().id;
        assert!(!letters_share_a_width(&database, face));
    }
}
