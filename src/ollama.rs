//! Client HTTP d'Ollama : état, téléchargement de modèles et discussion en streaming.

use crate::platform;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Modèle proposé au premier lancement : léger, francophone, sait utiliser les outils.
pub const DEFAULT_MODEL: &str = "qwen2.5:3b";
pub const DEFAULT_MODEL_SIZE: &str = "1,9 Go";
pub const DOWNLOAD_URL: &str = "https://ollama.com/download";

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Première vérification en cours.
    Unknown,
    NotInstalled,
    Stopped,
    /// Ollama répond, mais aucun modèle n'est installé.
    NoModel,
    Ready(Vec<Model>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Model {
    pub name: String,
    #[serde(default)]
    pub size: u64,
}

// ---------------------------------------------------------------------------
// Connexion
// ---------------------------------------------------------------------------

/// Adresse du serveur, en respectant `OLLAMA_HOST` comme le fait Ollama.
fn base_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| parse_host(&std::env::var("OLLAMA_HOST").unwrap_or_default()))
}

fn parse_host(raw: &str) -> String {
    let host = raw
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "11434"));
    // 0.0.0.0 est une adresse d'écoute, pas une adresse à contacter.
    let name = if matches!(name, "" | "0.0.0.0") {
        "127.0.0.1"
    } else {
        name
    };
    format!("http://{name}:{port}")
}

fn agent(read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(read_timeout)
        .build()
}

#[derive(Debug)]
pub enum Error {
    Unreachable,
    Api(String),
    Cancelled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable => write!(f, "Ollama ne répond pas."),
            Self::Api(msg) => write!(f, "{msg}"),
            Self::Cancelled => write!(f, "Interrompu."),
        }
    }
}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        match e {
            ureq::Error::Status(code, resp) => {
                let msg = resp
                    .into_json::<Value>()
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_string))
                    .unwrap_or_else(|| format!("Erreur {code} d'Ollama."));
                Self::Api(msg)
            }
            ureq::Error::Transport(t) if t.kind() == ureq::ErrorKind::ConnectionFailed => {
                Self::Unreachable
            }
            ureq::Error::Transport(t) => Self::Api(format!("Connexion à Ollama perdue ({t}).")),
        }
    }
}

/// Envoie une requête et appelle `on_line` pour chaque objet JSON reçu.
/// `on_line` renvoie `false` pour interrompre : la connexion fermée arrête aussi Ollama.
fn stream(
    path: &str,
    body: &Value,
    mut on_line: impl FnMut(&Value) -> Result<bool, Error>,
) -> Result<(), Error> {
    // Charger un gros modèle depuis le disque peut prendre plusieurs minutes.
    let resp = agent(Duration::from_secs(600))
        .post(&format!("{}{path}", base_url()))
        .send_json(body)?;
    for line in BufReader::new(resp.into_reader()).lines() {
        let line = line.map_err(|e| Error::Api(format!("Connexion à Ollama perdue ({e}).")))?;
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(&line)
            .map_err(|e| Error::Api(format!("Réponse illisible d'Ollama ({e}).")))?;
        if let Some(err) = value["error"].as_str() {
            return Err(Error::Api(err.to_string()));
        }
        if !on_line(&value)? {
            return Err(Error::Cancelled);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Serveur
// ---------------------------------------------------------------------------

/// Serveur démarré par Kaze lui-même. On n'arrête jamais celui de l'utilisateur.
static OWN_SERVER: Mutex<Option<Child>> = Mutex::new(None);

fn find_binary() -> Option<PathBuf> {
    platform::which("ollama").or_else(|| {
        let candidates = [
            PathBuf::from("/Applications/Ollama.app/Contents/Resources/ollama"),
            platform::home_dir().join("Applications/Ollama.app/Contents/Resources/ollama"),
            platform::home_dir().join("AppData/Local/Programs/Ollama/ollama.exe"),
        ];
        candidates.into_iter().find(|p| p.is_file())
    })
}

pub fn status() -> Status {
    #[derive(Deserialize)]
    struct Tags {
        #[serde(default)]
        models: Vec<Model>,
    }
    let tags = agent(Duration::from_secs(5))
        .get(&format!("{}/api/tags", base_url()))
        .call()
        .ok()
        .and_then(|r| r.into_json::<Tags>().ok());
    match tags {
        Some(tags) => {
            // Les modèles d'embedding ne savent pas discuter.
            let models: Vec<Model> = tags
                .models
                .into_iter()
                .filter(|m| !m.name.contains("embed"))
                .collect();
            if models.is_empty() {
                Status::NoModel
            } else {
                Status::Ready(models)
            }
        }
        None if find_binary().is_some() => Status::Stopped,
        None => Status::NotInstalled,
    }
}

/// Démarre `ollama serve` si nécessaire et attend qu'il réponde.
pub fn ensure_running() -> Result<(), String> {
    let mut own = OWN_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(status(), Status::Stopped) {
        return Ok(());
    }
    let binary = find_binary().ok_or("Ollama n'est pas installé.")?;
    let child = platform::command(binary)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Impossible de démarrer Ollama : {e}"))?;
    *own = Some(child);
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(250));
        if !matches!(status(), Status::Stopped) {
            return Ok(());
        }
    }
    Err("Ollama a démarré mais ne répond pas.".into())
}

/// À la fermeture : arrête Ollama uniquement si c'est Kaze qui l'a lancé.
pub fn stop_own_server() {
    // `try_lock` : ne pas retarder la fermeture si un démarrage est en cours.
    if let Ok(mut own) = OWN_SERVER.try_lock() {
        if let Some(mut child) = own.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Choisit le modèle : celui de l'utilisateur s'il existe encore, sinon le plus adapté.
pub fn pick_model(wanted: Option<&str>, models: &[Model]) -> Option<String> {
    let find = |prefix: &str| models.iter().find(|m| m.name.starts_with(prefix));
    wanted
        .and_then(|w| models.iter().find(|m| m.name == w))
        .or_else(|| find(DEFAULT_MODEL))
        .or_else(|| {
            ["qwen2.5", "qwen3", "llama3", "mistral", "gemma"]
                .into_iter()
                .find_map(find)
        })
        .or_else(|| models.iter().min_by_key(|m| m.size))
        .map(|m| m.name.clone())
}

/// Télécharge un modèle. `progress` reçoit l'avancement (0 à 1) et renvoie `false` pour annuler.
pub fn pull(model: &str, mut progress: impl FnMut(f32) -> bool) -> Result<(), Error> {
    // Un modèle = plusieurs fichiers ; on cumule pour que la barre ne recule pas.
    let mut layers = std::collections::HashMap::<String, (f64, f64)>::new();
    let body = json!({ "model": model, "stream": true });
    stream("/api/pull", &body, |line| {
        if let (Some(digest), Some(total)) = (line["digest"].as_str(), line["total"].as_f64()) {
            let done = line["completed"].as_f64().unwrap_or(0.0);
            layers.insert(digest.to_string(), (done, total));
        }
        let (done, total) = layers
            .values()
            .fold((0.0, 0.0), |acc, l| (acc.0 + l.0, acc.1 + l.1));
        Ok(progress(if total > 0.0 { (done / total) as f32 } else { 0.0 }))
    })
}

// ---------------------------------------------------------------------------
// Discussion
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Default)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
}

/// Discute en streaming. `on_text` reçoit le texte complet affichable à chaque étape
/// et renvoie `false` pour interrompre.
pub fn chat(
    model: &str,
    messages: &[Value],
    tools: Option<&Value>,
    mut on_text: impl FnMut(&str) -> bool,
) -> Result<Reply, Error> {
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "think": false,
        "options": { "temperature": 0.4, "num_ctx": 8192 },
    });
    if let Some(tools) = tools {
        body["tools"] = tools.clone();
    }

    let mut raw = String::new();
    let mut calls = Vec::new();
    let result = stream("/api/chat", &body, |line| {
        let message = &line["message"];
        if let Some(part) = message["content"].as_str().filter(|s| !s.is_empty()) {
            raw.push_str(part);
        }
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            let function = &call["function"];
            if let Some(name) = function["name"].as_str() {
                calls.push(ToolCall {
                    name: name.to_string(),
                    args: function["arguments"].clone(),
                });
            }
        }
        Ok(on_text(visible_text(&raw)))
    });

    match result {
        Ok(()) => Ok(Reply {
            text: visible_text(&raw).to_string(),
            calls,
        }),
        // Tous les modèles ne gèrent pas les outils : on discute alors sans eux.
        Err(Error::Api(msg)) if tools.is_some() && msg.contains("does not support tools") => {
            chat(model, messages, None, on_text)
        }
        Err(e) => Err(e),
    }
}

/// Masque le raisonnement `<think>…</think>` que certains modèles écrivent quand même.
fn visible_text(raw: &str) -> &str {
    let text = raw.trim_start();
    if let Some(end) = text.rfind("</think>") {
        return text[end + "</think>".len()..].trim();
    }
    if text.starts_with("<think>") || (!text.is_empty() && "<think>".starts_with(text)) {
        return "";
    }
    text.trim_end()
}

// ---------------------------------------------------------------------------
// Énigmes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct Quiz {
    pub question: String,
    pub options: Vec<String>,
    pub correct_idx: usize,
    pub explanation: String,
}

/// Génère une question à quatre choix. `avoid` : questions récentes à ne pas reposer.
pub fn quiz(model: &str, topic: &str, avoid: &[String], seed: u64) -> Result<Quiz, String> {
    ensure_running()?;
    let mut prompt = format!(
        "Écris en français une question de culture sur le sujet « {topic} ». \
         Donne exactement 4 réponses courtes et différentes dont une seule est juste, \
         l'index de la bonne réponse (0 à 3), puis une explication d'une ou deux phrases."
    );
    if !avoid.is_empty() {
        prompt.push_str("\nNe repose pas ces questions : ");
        prompt.push_str(&avoid.join(" / "));
    }
    let body = json!({
        "model": model,
        "stream": true,
        "think": false,
        "options": { "temperature": 0.8, "seed": seed },
        "messages": [{ "role": "user", "content": prompt }],
        "format": {
            "type": "object",
            "properties": {
                "question": { "type": "string" },
                "options": { "type": "array", "items": { "type": "string" }, "minItems": 4, "maxItems": 4 },
                "correct_idx": { "type": "integer", "minimum": 0, "maximum": 3 },
                "explanation": { "type": "string" }
            },
            "required": ["question", "options", "correct_idx", "explanation"]
        }
    });
    let mut raw = String::new();
    stream("/api/chat", &body, |line| {
        raw.push_str(line["message"]["content"].as_str().unwrap_or(""));
        Ok(true)
    })
    .map_err(|e| e.to_string())?;
    parse_quiz(visible_text(&raw), seed)
}

fn parse_quiz(raw: &str, seed: u64) -> Result<Quiz, String> {
    let retry = "Kaze a mal formulé sa question. Réessaie.";
    let mut quiz: Quiz = serde_json::from_str(raw).map_err(|_| retry.to_string())?;
    if quiz.question.trim().is_empty() || quiz.options.len() != 4 || quiz.correct_idx > 3 {
        return Err(retry.into());
    }
    for option in &mut quiz.options {
        // « A) réponse » : la lettre est déjà dessinée par l'interface.
        let mut chars = option.chars();
        let letter = chars.next().is_some_and(|c| ('A'..='D').contains(&c));
        if letter && matches!(chars.next(), Some(')' | '.' | ':')) {
            *option = option[2..].trim().to_string();
        }
    }
    // Les petits modèles placent presque toujours la bonne réponse au même endroit.
    let shift = (seed % 4) as usize;
    quiz.options.rotate_left(shift);
    quiz.correct_idx = (quiz.correct_idx + 4 - shift) % 4;
    Ok(quiz)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, size: u64) -> Model {
        Model {
            name: name.into(),
            size,
        }
    }

    #[test]
    fn host_variable_is_understood() {
        assert_eq!(parse_host(""), "http://127.0.0.1:11434");
        assert_eq!(parse_host("0.0.0.0:11434"), "http://127.0.0.1:11434");
        assert_eq!(parse_host("http://nas:8080/"), "http://nas:8080");
        assert_eq!(parse_host("nas"), "http://nas:11434");
    }

    #[test]
    fn model_choice() {
        let models = [model("flint:40b", 22), model("qwen2.5:3b", 2), model("phi4", 3)];
        assert_eq!(pick_model(Some("phi4"), &models).unwrap(), "phi4");
        assert_eq!(pick_model(Some("supprimé"), &models).unwrap(), "qwen2.5:3b");
        assert_eq!(pick_model(None, &models[..1]).unwrap(), "flint:40b");
        assert_eq!(pick_model(None, &[]), None);
    }

    #[test]
    fn reasoning_is_hidden() {
        assert_eq!(visible_text("<thi"), "");
        assert_eq!(visible_text("<think>hmm"), "");
        assert_eq!(visible_text("<think>hmm</think>\nSalut"), "Salut");
        assert_eq!(visible_text("Salut "), "Salut");
    }

    #[test]
    fn quiz_rotation_keeps_the_right_answer() {
        let raw = r#"{"question":"Q ?","options":["A) oui","B. non","c","d"],"correct_idx":0,"explanation":"e"}"#;
        for seed in 0..8 {
            let quiz = parse_quiz(raw, seed).unwrap();
            assert_eq!(quiz.options[quiz.correct_idx], "oui");
        }
        assert!(parse_quiz(r#"{"question":"Q"}"#, 0).is_err());
        assert!(parse_quiz(&raw.replace(":0,", ":7,"), 0).is_err());
    }
}
