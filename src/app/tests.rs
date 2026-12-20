//! Parcours complets sans écran : on simule clavier et souris, face à un faux Ollama.

use super::*;
use eframe::egui::{Event as Input, Key, Modifiers, PointerButton, RawInput, Rect};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{MutexGuard, Once};

/// Les tests partagent le dossier de données : un seul à la fois.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn environment() -> MutexGuard<'static, ()> {
    let guard = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        std::env::set_var("OLLAMA_HOST", server.local_addr().unwrap().to_string());
        let dir = std::env::temp_dir().join(format!("kaze-ui-{}", std::process::id()));
        std::env::set_var("KAZE_DATA_DIR", dir);
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                std::thread::spawn(move || fake_ollama(stream));
            }
        });
    });
    for file in std::fs::read_dir(platform::data_dir()).unwrap().flatten() {
        let _ = std::fs::remove_file(file.path());
    }
    guard
}

fn fake_ollama(stream: TcpStream) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut request = String::new();
    reader.read_line(&mut request).ok()?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();

    let say = |text: &str| json!({ "message": { "role": "assistant", "content": text } });
    let call = |name: &str, args: Value| {
        json!({ "message": { "content": "", "tool_calls": [{ "function": { "name": name, "arguments": args } }] } })
    };
    let (mut status, mut endless) = (200, false);
    let lines = if request.contains("/api/tags") {
        vec![json!({ "models": [{ "name": "qwen2.5:3b", "size": 1_900_000_000u64 }] })]
    } else {
        let messages = body["messages"].as_array()?;
        let last = messages.last()?;
        let text = last["content"].as_str()?;
        if last["role"] == "tool" {
            // Après une action, plus aucun outil ne doit être proposé au modèle.
            assert!(body.get("tools").is_none());
            vec![say(&format!("J'ai lu : {}", text.trim()))]
        } else if text.contains("terminal") {
            vec![call("run_command", json!({ "command": "echo secret" }))]
        } else if text.contains("note") {
            vec![call("write_note", json!({ "text": "acheter du riz" }))]
        } else if text.contains("panne") {
            status = 500;
            vec![json!({ "error": "modèle cassé" })]
        } else if text.contains("sans fin") {
            endless = true;
            vec![say("début")]
        } else {
            vec![say("Bon"), say("jour !")]
        }
    };
    let mut out = stream;
    write!(out, "HTTP/1.1 {status} X\r\nConnection: close\r\n\r\n").ok()?;
    for line in lines {
        writeln!(out, "{line}").ok()?;
    }
    if endless {
        // S'arrête quand l'application ferme la connexion.
        while writeln!(out, "{}", say(".")).is_ok() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Some(())
}

struct Driver {
    ctx: egui::Context,
    app: App,
    texts: Vec<(String, Rect)>,
}

impl Driver {
    fn new(view: &str) -> Self {
        let ctx = egui::Context::default();
        let cfg = Config {
            intro_done: true,
            ..Config::load()
        };
        let app = App::build(&ctx, cfg, Some(view));
        let mut driver = Self {
            ctx,
            app,
            texts: Vec::new(),
        };
        driver.until("Ollama prêt", |a| matches!(a.status, Status::Ready(_)));
        driver.step(vec![]);
        driver
    }

    fn step(&mut self, events: Vec<Input>) {
        let size = if self.app.dojo_open {
            Vec2::new(960.0, 640.0)
        } else {
            Vec2::new(440.0, 600.0)
        };
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let output = self.ctx.run(input, |ctx| app.frame(ctx));
        self.texts.clear();
        for clipped in output.shapes {
            collect(&clipped.shape, &mut self.texts);
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(
                start.elapsed().as_secs() < 15,
                "jamais arrivé : {what}\nsaisie : {:?}\nerreur : {:?}\nà l'écran : {:?}",
                self.app.input,
                self.app.error,
                self.texts.iter().map(|t| &t.0).collect::<Vec<_>>()
            );
            self.step(vec![]);
            std::thread::sleep(Duration::from_millis(5));
        }
        self.step(vec![]);
    }

    fn say(&mut self, text: &str) {
        self.step(vec![Input::Text(text.into())]);
        let key = |pressed| Input::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.step(vec![key(true)]);
        self.step(vec![key(false)]);
    }

    fn click(&mut self, label: &str) {
        self.step(vec![]);
        let found = self.texts.iter().rev().find(|t| t.0 == label);
        let pos = found
            .unwrap_or_else(|| panic!("« {label} » absent de {:?}", self.texts))
            .1
            .center();
        self.step(vec![Input::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.step(vec![Input::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.step(vec![]);
    }

    fn last(&self) -> (Role, &str) {
        let e = self.app.entries.last().expect("conversation vide");
        (e.role, &e.text)
    }
}

fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
        egui::Shape::Vec(list) => list.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

#[test]
fn conversation_streams_and_survives_restart() {
    let _alone = environment();
    let mut d = Driver::new("chat");
    d.say("Salut");
    d.until("réponse", |a| !a.busy() && a.entries.len() == 2);
    assert_eq!(d.last(), (Role::Kaze, "Bonjour !"));
    // Le champ garde le focus : on enchaîne sans la souris.
    d.say("Encore");
    d.until("seconde réponse", |a| a.entries.len() == 4);
    drop(d);
    assert_eq!(Driver::new("chat").app.entries.len(), 4);
}

#[test]
fn commands_never_run_without_consent() {
    let _alone = environment();
    let mut d = Driver::new("chat");
    d.say("ouvre le terminal");
    d.until("demande d'accord", |a| a.confirm.is_some());
    assert!(d.texts.iter().any(|t| t.0 == "Exécuter : echo secret"));
    d.click("Refuser");
    assert!(d.app.confirm.is_none() && !d.app.busy());
    assert_eq!(d.last(), (Role::Action, "Refusé, rien n'a été fait."));

    d.say("ouvre le terminal");
    d.until("demande d'accord", |a| a.confirm.is_some());
    d.click("Autoriser");
    d.until("commentaire", |a| !a.busy() && a.entries.last().unwrap().role == Role::Kaze);
    assert_eq!(d.last().1, "J'ai lu : secret");
}

#[test]
fn harmless_actions_run_directly() {
    let _alone = environment();
    let mut d = Driver::new("chat");
    d.say("prends une note");
    d.until("note", |a| !a.busy() && a.entries.len() == 2);
    assert!(memory::read_notes().contains("acheter du riz"));
}

#[test]
fn stop_keeps_partial_text_and_errors_can_be_retried() {
    let _alone = environment();
    let mut d = Driver::new("chat");
    d.say("sans fin");
    d.until("début", |a| matches!(&a.activity, Activity::Thinking { text, .. } if !text.is_empty()));
    d.click("Stop");
    assert!(!d.app.busy());
    assert!(d.last().1.starts_with("début"));

    d.say("panne");
    d.until("erreur", |a| a.error.is_some());
    assert_eq!(d.app.error.as_deref(), Some("modèle cassé"));
    assert!(!d.app.busy());
    d.click("Réessayer");
    d.until("nouvel échec", |a| a.error.is_some());
}

#[test]
fn timers_ring_even_after_restart() {
    let _alone = environment();
    let mut d = Driver::new("chat");
    d.say("Mets un minuteur de 1 s pour le thé");
    assert_eq!(d.app.timers.active.len(), 1);
    drop(d);
    let mut d = Driver::new("chat");
    d.until("sonnerie", |a| a.timers.active.is_empty());
    assert_eq!(d.last(), (Role::Kaze, "thé : c'est l'heure !"));
}

#[test]
fn every_screen_draws_at_minimum_size() {
    let _alone = environment();
    for view in ["accueil", "discussion", "zazen", "enigmes", "actions", "reglages"] {
        let mut d = Driver::new("menu");
        let app = &mut d.app;
        app.tab = Tab::from_name(view).unwrap();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 480.0))),
            ..Default::default()
        };
        let _ = d.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.dojo_ui(ui));
        });
    }
}
