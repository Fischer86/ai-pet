//! Minuteurs et sessions Pomodoro.
//!
//! Les échéances sont stockées en heure murale : elles restent justes après une mise en
//! veille de l'ordinateur et survivent à un redémarrage de Kaze.

use crate::platform;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "timers.json";
const MAX_SECS: u64 = 24 * 3600;

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Timer {
    pub id: u32,
    pub label: String,
    pub total_secs: u64,
    pub ends_at: u64,
    pub is_pomodoro: bool,
}

impl Timer {
    pub fn remaining(&self) -> u64 {
        self.ends_at.saturating_sub(now_secs())
    }

    pub fn ratio(&self) -> f32 {
        1.0 - self.remaining() as f32 / self.total_secs.max(1) as f32
    }
}

#[derive(Debug, Default)]
pub struct Timers {
    pub active: Vec<Timer>,
}

impl Timers {
    pub fn load() -> Self {
        Self {
            active: platform::load_json(FILE).unwrap_or_default(),
        }
    }

    fn save(&self) {
        platform::save_json(FILE, &self.active);
    }

    pub fn add(&mut self, secs: u64, label: &str, is_pomodoro: bool) -> Timer {
        let secs = secs.clamp(1, MAX_SECS);
        let timer = Timer {
            id: self.active.iter().map(|t| t.id).max().unwrap_or(0) + 1,
            label: label.to_string(),
            total_secs: secs,
            ends_at: now_secs() + secs,
            is_pomodoro,
        };
        self.active.push(timer.clone());
        self.active.sort_by_key(|t| t.ends_at);
        self.save();
        timer
    }

    /// Annule par numéro (`2`, `#2`), par nom, ou tout (`""`, `tout`, `all`).
    pub fn cancel(&mut self, filter: &str) -> usize {
        let f = filter.trim().trim_start_matches('#').to_lowercase();
        let before = self.active.len();
        if matches!(f.as_str(), "" | "all" | "tout" | "tous") {
            self.active.clear();
        } else if let Ok(id) = f.parse::<u32>() {
            self.active.retain(|t| t.id != id);
        } else {
            self.active.retain(|t| !t.label.to_lowercase().contains(&f));
        }
        self.save();
        before - self.active.len()
    }

    pub fn take_expired(&mut self) -> Vec<Timer> {
        let now = now_secs();
        if !self.active.iter().any(|t| t.ends_at <= now) {
            return Vec::new();
        }
        let (done, rest) = self.active.drain(..).partition(|t| t.ends_at <= now);
        self.active = rest;
        self.save();
        done
    }

    pub fn summary(&self) -> String {
        if self.active.is_empty() {
            return "Aucun minuteur en cours.".into();
        }
        let lines: Vec<String> = self
            .active
            .iter()
            .map(|t| format!("#{} {} : reste {}", t.id, t.label, clock(t.remaining())))
            .collect();
        lines.join("\n")
    }
}

/// `75` → `01:15`, `3700` → `1:01:40`.
pub fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Durée lisible : `1 h 30 min`, `5 min`, `45 s`.
pub fn human(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut parts = Vec::new();
    for (value, unit) in [(h, "h"), (m, "min"), (s, "s")] {
        if value > 0 {
            parts.push(format!("{value} {unit}"));
        }
    }
    if parts.is_empty() {
        "0 s".into()
    } else {
        parts.join(" ")
    }
}

/// Cherche la première durée d'un texte (`5m`, `1h30`, `10 minutes`, `1 h 30 min`, `2,5 min`).
/// Retourne les secondes et l'intervalle d'octets occupé. Un nombre sans unité est ignoré.
pub fn find_duration(text: &str) -> Option<(u64, std::ops::Range<usize>)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte = |i: usize| chars.get(i).map_or(text.len(), |c| c.0);
    let skip_spaces = |mut i: usize| {
        while chars.get(i).is_some_and(|c| c.1 == ' ') {
            i += 1;
        }
        i
    };
    let number = |mut i: usize| {
        let start = i;
        while chars
            .get(i)
            .is_some_and(|c| c.1.is_ascii_digit() || (i > start && matches!(c.1, '.' | ',')))
        {
            i += 1;
        }
        let value = text[byte(start)..byte(i)].replace(',', ".").parse::<f64>();
        value.ok().map(|v| (v, i))
    };
    let unit = |start: usize| {
        let mut i = start;
        while chars.get(i).is_some_and(|c| c.1.is_alphabetic()) {
            i += 1;
        }
        let factor = match text[byte(start)..byte(i)].to_lowercase().as_str() {
            "h" | "heure" | "heures" | "hour" | "hours" => 3600.0,
            "m" | "mn" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "seconde" | "secondes" | "second" | "seconds" => 1.0,
            _ => return None,
        };
        Some((factor, i))
    };

    let mut i = 0;
    while i < chars.len() {
        let starts_number =
            chars[i].1.is_ascii_digit() && (i == 0 || !chars[i - 1].1.is_alphanumeric());
        let parsed = starts_number
            .then(|| number(i))
            .flatten()
            .and_then(|(v, j)| unit(skip_spaces(j)).map(|(f, k)| (v * f, f, k)));
        let Some((mut total, mut factor, mut end)) = parsed else {
            i += 1;
            continue;
        };
        // Suites : « 1h30 », « 1 h 30 min », « 2 min 10 s »
        while let Some((v, j)) = number(skip_spaces(end)) {
            if let Some((f, k)) = unit(skip_spaces(j)).filter(|(f, _)| *f < factor) {
                total += v * f;
                factor = f;
                end = k;
            } else if factor == 3600.0 && skip_spaces(end) == end {
                total += v * 60.0;
                end = j;
                break;
            } else {
                break;
            }
        }
        let secs = total.round() as u64;
        return (secs > 0).then(|| (secs, byte(i)..byte(end)));
    }
    None
}

/// Interprète l'argument d'un minuteur : `5m Thé`, `1h30 Réunion`, `10` (minutes), `Thé 3 min`.
pub fn parse_timer_arg(arg: &str) -> Option<(u64, String)> {
    let arg = arg.trim();
    if let Some((secs, range)) = find_duration(arg) {
        let label = format!("{} {}", arg[..range.start].trim(), arg[range.end..].trim());
        return Some((secs.min(MAX_SECS), label.trim().to_string()));
    }
    let (first, rest) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
    let mins: u64 = first.parse().ok().filter(|m| *m > 0)?;
    Some((mins.saturating_mul(60).min(MAX_SECS), rest.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(text: &str) -> Option<u64> {
        find_duration(text).map(|d| d.0)
    }

    #[test]
    fn durations() {
        assert_eq!(secs("5m"), Some(300));
        assert_eq!(secs("1h"), Some(3600));
        assert_eq!(secs("1h30"), Some(5400));
        assert_eq!(secs("1 h 30 min"), Some(5400));
        assert_eq!(secs("2 min 10 s"), Some(130));
        assert_eq!(secs("2,5 min"), Some(150));
        assert_eq!(secs("dans 10 minutes, le thé"), Some(600));
        assert_eq!(secs("j'ai 3 messages"), None);
        assert_eq!(secs("0 min"), None);
        assert_eq!(secs("mp3 s"), None);
        assert_eq!(secs(""), None);
    }

    #[test]
    fn timer_arguments() {
        assert_eq!(parse_timer_arg("5m Thé vert"), Some((300, "Thé vert".into())));
        assert_eq!(parse_timer_arg("Thé 3 min"), Some((180, "Thé".into())));
        assert_eq!(parse_timer_arg("10"), Some((600, String::new())));
        assert_eq!(parse_timer_arg("99999999999999999999 h"), Some((MAX_SECS, String::new())));
        assert_eq!(parse_timer_arg("bientôt"), None);
    }

    #[test]
    fn formatting() {
        assert_eq!(clock(75), "01:15");
        assert_eq!(clock(3700), "1:01:40");
        assert_eq!(human(5400), "1 h 30 min");
    }
}
