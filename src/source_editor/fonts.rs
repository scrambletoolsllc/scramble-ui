use std::collections::BTreeSet;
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
    fn a_proportional_font_does_not_measure_fixed_width() {
        let mut database = Database::new();
        database.load_font_data(include_bytes!("../../assets/fonts/RobotoFlex.ttf").to_vec());
        let face = database.faces().next().unwrap().id;
        assert!(!letters_share_a_width(&database, face));
    }
}
