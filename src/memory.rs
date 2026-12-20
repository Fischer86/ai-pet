//! Ce que Kaze retient : faits sur l'utilisateur (`memory.json`) et notes (`notes.txt`).

use crate::platform;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;

const MEMORY_FILE: &str = "memory.json";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MemoryBank {
    pub facts: Vec<String>,
}

impl MemoryBank {
    pub fn load() -> Self {
        platform::load_json(MEMORY_FILE).unwrap_or_default()
    }

    fn save(&self) {
        platform::save_json(MEMORY_FILE, self);
    }

    pub fn remember(&mut self, fact: &str) -> String {
        let fact = fact.trim();
        if fact.is_empty() {
            return "Rien à retenir.".into();
        }
        if !self.facts.iter().any(|f| f.eq_ignore_ascii_case(fact)) {
            self.facts.push(fact.to_string());
            self.save();
        }
        format!("Retenu : {fact}")
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.facts.len() {
            self.facts.remove(index);
            self.save();
        }
    }

    pub fn summary(&self) -> String {
        if self.facts.is_empty() {
            "Je n'ai encore rien retenu.".into()
        } else {
            self.facts
                .iter()
                .map(|f| format!("• {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}

fn notes_path() -> std::path::PathBuf {
    platform::data_dir().join("notes.txt")
}

pub fn write_note(note: &str) -> String {
    let note = note.trim();
    if note.is_empty() {
        return "La note est vide.".into();
    }
    let stamp = chrono::Local::now().format("%d/%m %H:%M");
    let line = note.replace('\n', " ");
    let res = OpenOptions::new()
        .create(true)
        .append(true)
        .open(notes_path())
        .and_then(|mut f| writeln!(f, "[{stamp}] {line}"));
    match res {
        Ok(()) => format!("Note enregistrée : {line}"),
        Err(e) => format!("Impossible d'enregistrer la note : {e}"),
    }
}

pub fn read_notes() -> String {
    match fs::read_to_string(notes_path()) {
        Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => "Aucune note pour l'instant.".into(),
    }
}

pub fn clear_notes() -> String {
    let _ = fs::write(notes_path(), "");
    "Notes effacées.".into()
}
