// Pas de console noire derrière l'application sous Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod agent;
mod app;
mod config;
#[cfg(target_os = "macos")]
mod macos;
mod memory;
mod ollama;
mod platform;
mod progress;
mod sprites;
mod tasks;
mod timers;
#[cfg(target_os = "linux")]
mod x11;
mod zen_ui;

use eframe::egui::ViewportBuilder;
use std::io::Write;

const HELP: &str = "\
Kaze — compagnon de bureau samouraï, propulsé par Ollama

USAGE
    ai-pet                    Lance Kaze
    ai-pet --open <VUE>       Lance Kaze sur une vue : chat, menu, accueil, discussion,
                              zazen, enigmes, actions, reglages
    ai-pet --cli <QUESTION>   Pose une question dans le terminal
    ai-pet --wayland          Force Wayland sous Linux (déplacement et premier plan limités)
    ai-pet --version
    ai-pet --help";

fn main() -> std::process::ExitCode {
    platform::fix_gui_path();
    #[cfg(windows)]
    attach_parent_console();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let value_of = |flag: &str| {
        let i = args.iter().position(|a| a == flag)?;
        Some(args.get(i + 1).map(String::as_str).unwrap_or(""))
    };

    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return 0.into();
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ai-pet {}", env!("CARGO_PKG_VERSION"));
        return 0.into();
    }
    let result = match value_of("--cli") {
        Some(question) => ask_in_terminal(question),
        None => run_gui(value_of("--open"), args.iter().any(|a| a == "--wayland")),
    };
    match result {
        Ok(()) => 0.into(),
        Err(e) => {
            eprintln!("{e}");
            1.into()
        }
    }
}

fn run_gui(open: Option<&str>, _wayland: bool) -> Result<(), String> {
    // Verrou libéré par le système à la fin du processus, même après un plantage.
    let lock = std::fs::File::create(platform::data_dir().join("kaze.lock")).ok();
    if lock.as_ref().is_some_and(|f| f.try_lock().is_err()) {
        platform::notify("Kaze", "Je suis déjà là, quelque part sur ton bureau !");
        return Ok(());
    }

    let config = config::Config::load();
    let size = app::IDLE_SIZE;
    let mut viewport = ViewportBuilder::default()
        .with_title(app::WINDOW_TITLE)
        .with_app_id("ai-pet")
        .with_icon(platform::window_icon())
        .with_inner_size(size)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false);
    if let Some([x, y]) = config.anchor {
        viewport = viewport.with_position([x - size.x / 2.0, y - size.y]);
    }
    if config.always_on_top {
        viewport = viewport.with_always_on_top();
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // Wayland interdit à une fenêtre de choisir sa position et de rester au premier plan :
    // on passe par XWayland quand il est disponible.
    #[cfg(target_os = "linux")]
    if !_wayland && std::env::var_os("DISPLAY").is_some() {
        options.event_loop_builder = Some(Box::new(|builder| {
            winit::platform::x11::EventLoopBuilderExtX11::with_x11(builder);
        }));
    }

    let open = open.map(str::to_string);
    let result = eframe::run_native(
        app::WINDOW_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, config, open.as_deref())))),
    );
    drop(lock);
    result.map_err(|e| format!("Impossible d'ouvrir la fenêtre : {e}"))
}

/// `--cli` : une question, la réponse en direct, et confirmation avant chaque action.
fn ask_in_terminal(question: &str) -> Result<(), String> {
    use agent::{Entry, Role};
    if question.trim().is_empty() {
        return Err("Il manque la question : ai-pet --cli \"Salut Kaze !\"".into());
    }
    ollama::ensure_running()?;
    let models = match ollama::status() {
        ollama::Status::Ready(models) => models,
        ollama::Status::NoModel => {
            return Err(format!("Aucun modèle : ollama pull {}", ollama::DEFAULT_MODEL))
        }
        _ => return Err(format!("Ollama est introuvable : {}", ollama::DOWNLOAD_URL)),
    };
    let wanted = config::Config::load().model;
    let model = ollama::pick_model(wanted.as_deref(), &models).ok_or("Aucun modèle.")?;

    let mut memory = memory::MemoryBank::load();
    let title = progress::Progress::load().display_title();
    let system = agent::system_prompt(&memory, &timers::Timers::default(), title);
    let mut history = vec![Entry::new(Role::User, question)];

    let ask = |history: &[Entry], tools: Option<&serde_json::Value>| {
        let mut shown = 0;
        let messages = agent::messages(system.clone(), history);
        let reply = ollama::chat(&model, &messages, tools, |text| {
            if let Some(new) = text.get(shown..) {
                print!("{new}");
                let _ = std::io::stdout().flush();
                shown = text.len();
            }
            true
        })
        .map_err(|e| e.to_string())?;
        if shown > 0 {
            println!();
        }
        Ok::<_, String>(reply)
    };

    let reply = ask(&history, Some(&agent::tools()))?;
    let mut needs_answer = false;
    for task in reply.calls.iter().filter_map(agent::task_from_call) {
        if task.action.contains("timer") || task.action == "start_pomodoro" {
            println!("Les minuteurs ne fonctionnent que dans la fenêtre de Kaze.");
            continue;
        }
        print!("→ {} ? [o/N] ", task.describe());
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_lowercase().as_str(), "o" | "oui" | "y" | "yes") {
            println!("Annulé.");
            continue;
        }
        let output = match task.action.as_str() {
            "write_note" => memory::write_note(&task.arg),
            "read_notes" => memory::read_notes(),
            "remember" => memory.remember(&task.arg),
            "copy_text" => task.arg.clone(),
            _ => task.execute(),
        };
        println!("{output}\n");
        needs_answer |= task.needs_answer();
        let mut entry = Entry::new(Role::Action, output);
        entry.task = Some(task);
        history.push(entry);
    }
    if needs_answer {
        ask(&history, None)?;
    }
    ollama::stop_own_server();
    Ok(())
}

/// Permet à `--help` et `--cli` d'écrire dans le terminal malgré `windows_subsystem`.
#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY : appel sans pointeur ; un échec (pas de terminal parent) est sans effet.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
