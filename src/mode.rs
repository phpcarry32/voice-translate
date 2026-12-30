//! The three language modes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Speak Bangla, type the recognised Bangla unchanged.
    BnBn,
    /// Speak English, type the Bangla translation.
    #[default]
    EnBn,
    /// Speak Bangla, type the English translation.
    BnEn,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::BnBn, Mode::EnBn, Mode::BnEn];

    /// Language that is spoken.
    pub fn source(self) -> &'static str {
        match self {
            Mode::EnBn => "en",
            _ => "bn",
        }
    }

    /// Target language of the page. Bangla to Bangla only needs the recognised
    /// text, but the page always wants two different languages.
    pub fn page_target(self) -> &'static str {
        match self {
            Mode::EnBn => "bn",
            _ => "en",
        }
    }

    pub fn needs_translation(self) -> bool {
        self != Mode::BnBn
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::BnBn => "Bangla → Bangla",
            Mode::EnBn => "English → Bangla",
            Mode::BnEn => "Bangla → English",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Mode::BnBn => "BN → BN",
            Mode::EnBn => "EN → BN",
            Mode::BnEn => "BN → EN",
        }
    }

    pub fn spoken(self) -> &'static str {
        match self {
            Mode::EnBn => "English",
            _ => "Bangla",
        }
    }
}
