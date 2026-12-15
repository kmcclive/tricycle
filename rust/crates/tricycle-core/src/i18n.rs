//! English/French UI strings (upstream issue #118).

use std::fmt;

use serde::{Deserialize, Serialize};

/// A UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    English,
    French,
}

impl Language {
    /// The ISO 639-1 code.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
        }
    }

    /// The language's own name.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::French => "Français",
        }
    }

    /// Every language the UI ships with.
    pub const ALL: &'static [Language] = &[Language::English, Language::French];

    /// The translation table for this language.
    pub fn translations(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::English => ENGLISH,
            Self::French => FRENCH,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.native_name())
    }
}

/// Every key the UI is allowed to ask for. Tables for each language must
/// cover exactly these keys (the test suite enforces parity).
pub const UI_KEYS: &[&str] = &[
    "Start",
    "Stop",
    "Open Source",
    "Output",
    "Save Template",
    "Settings",
    "Queue",
    "Language",
    "Video Codec",
    "Quality",
    "Bitrate Limit",
    "Resolution",
    "Crop",
    "Denoise",
    "Tone Map",
    "Hardware Acceleration",
    "Subtitles",
    "Audio",
    "Tags",
    "Start Time",
    "End Time",
    "Apply",
    "Cancel",
    "Remove",
    "Retry",
    "Completed",
    "Failed",
    "Running",
    "Idle",
    "Portable Mode",
    "Add to Queue",
    "Template",
    "Probe",
    "Convert",
];

const ENGLISH: &[(&str, &str)] = &[
    ("Start", "Start"),
    ("Stop", "Stop"),
    ("Open Source", "Open Source"),
    ("Output", "Output"),
    ("Save Template", "Save Template"),
    ("Settings", "Settings"),
    ("Queue", "Queue"),
    ("Language", "Language"),
    ("Video Codec", "Video Codec"),
    ("Quality", "Quality"),
    ("Bitrate Limit", "Bitrate Limit"),
    ("Resolution", "Resolution"),
    ("Crop", "Crop"),
    ("Denoise", "Denoise"),
    ("Tone Map", "Tone Map"),
    ("Hardware Acceleration", "Hardware Acceleration"),
    ("Subtitles", "Subtitles"),
    ("Audio", "Audio"),
    ("Tags", "Tags"),
    ("Start Time", "Start Time"),
    ("End Time", "End Time"),
    ("Apply", "Apply"),
    ("Cancel", "Cancel"),
    ("Remove", "Remove"),
    ("Retry", "Retry"),
    ("Completed", "Completed"),
    ("Failed", "Failed"),
    ("Running", "Running"),
    ("Idle", "Idle"),
    ("Portable Mode", "Portable Mode"),
    ("Add to Queue", "Add to Queue"),
    ("Template", "Template"),
    ("Probe", "Probe"),
    ("Convert", "Convert"),
];

const FRENCH: &[(&str, &str)] = &[
    ("Start", "Démarrer"),
    ("Stop", "Arrêter"),
    ("Open Source", "Ouvrir la source"),
    ("Output", "Sortie"),
    ("Save Template", "Enregistrer le modèle"),
    ("Settings", "Paramètres"),
    ("Queue", "File d'attente"),
    ("Language", "Langue"),
    ("Video Codec", "Codec vidéo"),
    ("Quality", "Qualité"),
    ("Bitrate Limit", "Limite de débit"),
    ("Resolution", "Résolution"),
    ("Crop", "Recadrage"),
    ("Denoise", "Débruitage"),
    ("Tone Map", "Mappage tonal"),
    ("Hardware Acceleration", "Accélération matérielle"),
    ("Subtitles", "Sous-titres"),
    ("Audio", "Audio"),
    ("Tags", "Étiquettes"),
    ("Start Time", "Heure de début"),
    ("End Time", "Heure de fin"),
    ("Apply", "Appliquer"),
    ("Cancel", "Annuler"),
    ("Remove", "Supprimer"),
    ("Retry", "Réessayer"),
    ("Completed", "Terminé"),
    ("Failed", "Échec"),
    ("Running", "En cours"),
    ("Idle", "Inactif"),
    ("Portable Mode", "Mode portable"),
    ("Add to Queue", "Ajouter à la file d'attente"),
    ("Template", "Modèle"),
    ("Probe", "Analyser"),
    ("Convert", "Convertir"),
];

/// Looks a key up in a language's table.
pub fn translate(language: Language, key: &str) -> Option<&'static str> {
    language
        .translations()
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, value)| *value)
}

/// A stateful translator for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Translator {
    language: Language,
}

impl Translator {
    pub fn new(language: Language) -> Self {
        Self { language }
    }

    /// The current language.
    pub fn language(&self) -> Language {
        self.language
    }

    /// Changes the language.
    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// Translates `key`, falling back to the key itself when it is unknown.
    pub fn t<'a>(&self, key: &'a str) -> &'a str {
        translate(self.language, key).unwrap_or(key)
    }

    /// Whether the current language knows `key`.
    pub fn has(&self, key: &str) -> bool {
        translate(self.language, key).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_cover_the_same_keys() {
        let english: Vec<_> = ENGLISH.iter().map(|(key, _)| *key).collect();
        let french: Vec<_> = FRENCH.iter().map(|(key, _)| *key).collect();

        assert_eq!(english.len(), french.len());
        assert_eq!(english, french);
    }

    #[test]
    fn every_ui_key_is_translated_in_every_language() {
        for language in Language::ALL {
            for key in UI_KEYS {
                assert!(
                    translate(*language, key).is_some(),
                    "{} is missing a translation for {key}",
                    language.code()
                );
            }
            assert_eq!(language.translations().len(), UI_KEYS.len());
        }
    }

    #[test]
    fn tables_have_no_duplicate_keys() {
        for language in Language::ALL {
            let mut keys: Vec<_> = language
                .translations()
                .iter()
                .map(|(key, _)| *key)
                .collect();
            keys.sort_unstable();
            let count = keys.len();
            keys.dedup();
            assert_eq!(keys.len(), count, "{} has duplicate keys", language.code());
        }
    }

    #[test]
    fn english_values_are_the_keys() {
        for (key, value) in ENGLISH {
            assert_eq!(key, value);
        }
    }

    #[test]
    fn french_translations_differ_where_expected() {
        assert_eq!(translate(Language::French, "Start"), Some("Démarrer"));
        assert_eq!(translate(Language::French, "Settings"), Some("Paramètres"));
        assert_eq!(
            translate(Language::French, "Hardware Acceleration"),
            Some("Accélération matérielle")
        );
        assert_eq!(
            translate(Language::French, "Portable Mode"),
            Some("Mode portable")
        );
    }

    #[test]
    fn translator_uses_language_and_falls_back() {
        let translator = Translator::new(Language::French);
        assert_eq!(translator.language(), Language::French);
        assert_eq!(translator.t("Cancel"), "Annuler");
        assert_eq!(translator.t("No Such Key"), "No Such Key");
        assert!(translator.has("Queue"));
        assert!(!translator.has("No Such Key"));

        let mut translator = Translator::default();
        assert_eq!(translator.language(), Language::English);
        assert_eq!(translator.t("Queue"), "Queue");
        translator.set_language(Language::French);
        assert_eq!(translator.t("Queue"), "File d'attente");
    }

    #[test]
    fn language_serializes_as_its_code() {
        assert_eq!(
            serde_json::to_string(&Language::French).unwrap(),
            "\"french\""
        );
        let parsed: Language = serde_json::from_str("\"english\"").unwrap();
        assert_eq!(parsed, Language::English);
        assert_eq!(Language::French.code(), "fr");
        assert_eq!(Language::French.to_string(), "Français");
        assert_eq!(Language::ALL.len(), 2);
    }
}
