//! Préférences de l'utilisateur, conservées entre deux lancements (`config.json`).

use crate::platform;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Modèle Ollama choisi explicitement (`None` : Kaze choisit le plus adapté).
    pub model: Option<String>,
    /// Point d'ancrage de Kaze : milieu du bas de sa fenêtre, en points écran.
    pub anchor: Option<[f32; 2]>,
    /// Échelle de l'interface (texte et dessins).
    pub scale: f32,
    pub always_on_top: bool,
    pub roaming: bool,
    /// Police classique à la place de la police pixel.
    pub readable_font: bool,
    /// L'aide « clic / clic droit » a été vue.
    pub intro_done: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: None,
            anchor: None,
            scale: 1.0,
            always_on_top: true,
            roaming: false,
            readable_font: true,
            intro_done: false,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let mut cfg: Self = platform::load_json("config.json").unwrap_or_default();
        cfg.scale = cfg.scale.clamp(0.8, 2.0);
        cfg
    }

    pub fn save(&self) {
        platform::save_json("config.json", self);
    }
}
