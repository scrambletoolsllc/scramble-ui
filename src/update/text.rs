//! The Updates row's text, from `i18n/LANG/update.ftl`, in the language the app sets.

use std::sync::{LazyLock, PoisonError, RwLock};

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};

macro_rules! catalogs {
    ($($tag:literal),* $(,)?) => {
        &[$(($tag, include_str!(concat!("../../i18n/", $tag, "/update.ftl")))),*]
    };
}

/// Each language's tag and file; `en` is the source the others fall back to.
pub(super) const CATALOGS: &[(&str, &str)] = catalogs![
    "ar", "bn", "ca", "cs", "da", "de", "el", "en", "en-GB", "es", "fa", "fi", "fr", "he", "hi",
    "hu", "id", "it", "ja", "ko", "ms", "nb", "nl", "pl", "pt-BR", "pt-PT", "ro", "ru", "sv", "sw",
    "ta", "th", "tr", "uk", "ur", "vi", "zh-CN", "zh-TW",
];

const RIGHT_TO_LEFT: &[&str] = &["ar", "fa", "he", "ur"];

type Bundle = FluentBundle<FluentResource>;

/// The chosen language's bundle, then English for what it lacks.
static CHAIN: LazyLock<RwLock<Vec<Bundle>>> = LazyLock::new(|| RwLock::new(chain("en")));

/// Shows the row in `tag`'s language, such as `de` or `pt-BR`, or else English.
pub fn set_language(tag: &str) {
    *CHAIN.write().unwrap_or_else(PoisonError::into_inner) = chain(tag);
}

fn find(tag: &str) -> Option<(&'static str, &'static str)> {
    let exact = CATALOGS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(&tag.replace('_', "-")));
    let base = tag.split(['-', '_']).next().unwrap_or(tag);
    exact
        .or_else(|| {
            CATALOGS
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(base))
        })
        .copied()
}

fn chain(tag: &str) -> Vec<Bundle> {
    let (found, source) = find(tag).unwrap_or(("en", english()));
    let base = found.split('-').next().unwrap_or(found);
    let right_to_left = RIGHT_TO_LEFT.contains(&base);
    let mut chain = vec![bundle(found, source, right_to_left)];
    if found != "en" {
        chain.push(bundle("en", english(), right_to_left));
    }
    chain
}

fn english() -> &'static str {
    CATALOGS
        .iter()
        .find(|(tag, _)| *tag == "en")
        .map_or("", |(_, source)| source)
}

pub(super) fn bundle(tag: &str, source: &str, right_to_left: bool) -> Bundle {
    let language = tag.parse().unwrap_or_default();
    let mut bundle = FluentBundle::new_concurrent(vec![language]);
    let resource =
        FluentResource::try_new(source.to_owned()).unwrap_or_else(|(resource, _)| resource);
    let _ = bundle.add_resource(resource);
    // Direction marks keep a Latin name or number in place inside right to left text.
    bundle.set_use_isolating(right_to_left);
    bundle
}

/// The text for `key`, with `{ $name }` values from `values`.
pub(super) fn text(key: &str, values: &[(&str, FluentValue<'_>)]) -> String {
    let chain = CHAIN.read().unwrap_or_else(PoisonError::into_inner);
    let mut args = FluentArgs::new();
    for (name, value) in values {
        args.set(*name, value.clone());
    }
    for bundle in chain.iter() {
        if let Some(pattern) = bundle.get_message(key).and_then(|message| message.value()) {
            let mut errors = Vec::new();
            return bundle
                .format_pattern(pattern, Some(&args), &mut errors)
                .into_owned();
        }
    }
    key.to_owned()
}
