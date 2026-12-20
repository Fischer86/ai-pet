//! Actions que Kaze peut accomplir sur l'ordinateur.

use crate::platform::{self, capture, command, run, spawn_detached};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SHELL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TEXT: usize = 8000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub action: String,
    pub arg: String,
}

/// Quand une action proposée par le modèle peut-elle partir sans confirmation ?
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Consent {
    /// Sans conséquence, ou ne touche que les données de Kaze.
    Free,
    /// Selon les réglages de l'utilisateur.
    System,
    Media,
    Files,
    Apps,
    /// Toujours confirmée, quels que soient les réglages.
    Always,
}

impl Task {
    pub fn new(action: &str, arg: &str) -> Self {
        Self {
            action: action.to_string(),
            arg: arg.trim().to_string(),
        }
    }

    pub fn consent(&self) -> Consent {
        match self.action.as_str() {
            "start_timer" | "start_pomodoro" | "cancel_timer" | "list_timers" | "write_note"
            | "read_notes" | "remember" | "copy_text" => Consent::Free,
            "system_status" => Consent::System,
            "set_volume" | "media" | "screenshot" => Consent::Media,
            "list_files" | "find_files" | "read_file" | "read_clipboard" => Consent::Files,
            "open_app" | "open_url" => Consent::Apps,
            _ => Consent::Always,
        }
    }

    /// Le résultat est une matière première : le modèle doit le lire pour répondre.
    pub fn needs_answer(&self) -> bool {
        matches!(
            self.action.as_str(),
            "system_status" | "read_file" | "find_files" | "list_files" | "read_clipboard"
                | "read_notes" | "run_command"
        )
    }

    /// Description affichée à l'utilisateur, notamment avant de confirmer.
    pub fn describe(&self) -> String {
        let a = self.arg.as_str();
        match self.action.as_str() {
            "start_timer" => format!("Minuteur : {a}"),
            "start_pomodoro" => "Session de concentration".into(),
            "cancel_timer" => "Annuler un minuteur".into(),
            "list_timers" => "Minuteurs en cours".into(),
            "system_status" => match status_kind(a) {
                "processes" => "Applications gourmandes".into(),
                "network" => "Réseau".into(),
                "battery" => "Batterie".into(),
                _ => "État de l'ordinateur".into(),
            },
            "set_volume" => format!("Volume : {a}"),
            "media" => "Lecture multimédia".into(),
            "screenshot" => "Capture d'écran".into(),
            "lock_screen" => "Verrouiller la session".into(),
            "open_app" => format!("Ouvrir {a}"),
            "open_url" => format!("Ouvrir dans le navigateur : {a}"),
            "list_files" => format!("Lister {}", if a.is_empty() { "~" } else { a }),
            "find_files" => format!("Chercher « {a} » dans tes fichiers"),
            "read_file" => format!("Lire {a}"),
            "read_clipboard" => "Lire le presse-papiers".into(),
            "copy_text" => "Copier dans le presse-papiers".into(),
            "write_note" => "Nouvelle note".into(),
            "read_notes" => "Notes".into(),
            "clear_notes" => "Effacer toutes les notes".into(),
            "remember" => "Mémoire".into(),
            "run_command" => format!("Exécuter : {a}"),
            other => other.to_string(),
        }
    }

    /// Exécute l'action. Peut bloquer : à appeler hors du thread d'interface.
    /// Minuteurs, notes, mémoire et copie sont traités directement par l'application.
    pub fn execute(&self) -> String {
        let arg = self.arg.as_str();
        match self.action.as_str() {
            "system_status" => match status_kind(arg) {
                "processes" => platform::top_processes(),
                "network" => platform::network_info(),
                "battery" => platform::battery_info(),
                _ => platform::system_overview(),
            },
            "set_volume" => set_volume(arg),
            "media" => media(arg),
            "screenshot" => screenshot(),
            "lock_screen" => lock_screen(),
            "open_app" => open_app(arg),
            "open_url" => open_url(arg),
            "list_files" => list_files(arg),
            "find_files" => find_files(arg),
            "read_file" => read_file(arg),
            "read_clipboard" => platform::clipboard_text()
                .map_or_else(|| "Le presse-papiers ne contient pas de texte.".into(), truncate),
            "run_command" => run_command(arg),
            other => format!("Action inconnue : {other}"),
        }
    }
}

/// Les modèles inventent des variantes (« memory », « cpu », « wifi ») : on les rattache.
fn status_kind(arg: &str) -> &'static str {
    let a = arg.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| a.contains(w));
    if has(&["process", "memory", "mémoire", "ram", "app"]) {
        "processes"
    } else if has(&["net", "réseau", "ip", "wifi"]) {
        "network"
    } else if has(&["bat", "power"]) {
        "battery"
    } else {
        "overview"
    }
}

fn truncate(text: String) -> String {
    if text.chars().count() <= MAX_TEXT {
        return text;
    }
    let head: String = text.chars().take(MAX_TEXT).collect();
    format!("{head}\n… (suite non affichée)")
}

// ---------------------------------------------------------------------------
// Son et multimédia
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Volume {
    Toggle,
    Unmute,
    Delta(i32),
    Set(i32),
}

fn parse_volume(arg: &str) -> Option<Volume> {
    let a = arg.trim().to_lowercase().replace(['%', ' '], "");
    Some(match a.as_str() {
        "mute" | "muet" | "toggle" => Volume::Toggle,
        "unmute" => Volume::Unmute,
        "up" | "+" | "plus" => Volume::Delta(10),
        "down" | "-" | "moins" => Volume::Delta(-10),
        _ if a.starts_with(['+', '-']) => Volume::Delta(a.parse::<i32>().ok()?.clamp(-100, 100)),
        _ => Volume::Set(a.parse::<i32>().ok()?.clamp(0, 100)),
    })
}

fn set_volume(arg: &str) -> String {
    let Some(volume) = parse_volume(arg) else {
        return format!("Volume actuel : {}", current_volume());
    };
    let ok = if cfg!(target_os = "macos") {
        let script = match volume {
            Volume::Toggle => {
                "set volume output muted (not (output muted of (get volume settings)))".to_string()
            }
            Volume::Unmute => "set volume without output muted".into(),
            Volume::Delta(d) => {
                format!("set volume output volume ((output volume of (get volume settings)) + ({d}))")
            }
            Volume::Set(n) => format!("set volume output volume {n}"),
        };
        capture("osascript", &["-e", &script]).is_some()
    } else if cfg!(windows) {
        // Touches multimédia : chacune vaut 2 %.
        let keys = |code: u32, n: i32| {
            format!("1..{} | % {{ $s.SendKeys([char]{code}) }}", (n / 2).max(1))
        };
        let body = match volume {
            Volume::Toggle | Volume::Unmute => "$s.SendKeys([char]173)".to_string(),
            Volume::Delta(d) if d < 0 => keys(174, -d),
            Volume::Delta(d) => keys(175, d),
            Volume::Set(0) => keys(174, 100),
            Volume::Set(n) => format!("{}; {}", keys(174, 100), keys(175, n)),
        };
        let script = format!("$s = New-Object -ComObject WScript.Shell; {body}");
        capture("powershell", &["-NoProfile", "-Command", &script]).is_some()
    } else {
        const SINK: &str = "@DEFAULT_AUDIO_SINK@";
        let wpctl = |args: &[&str]| capture("wpctl", args).is_some();
        match volume {
            Volume::Toggle => wpctl(&["set-mute", SINK, "toggle"]),
            Volume::Unmute => wpctl(&["set-mute", SINK, "0"]),
            Volume::Delta(d) => {
                let step = format!("{}%{}", d.abs(), if d < 0 { '-' } else { '+' });
                wpctl(&["set-volume", "-l", "1.0", SINK, &step])
            }
            Volume::Set(n) => wpctl(&["set-volume", SINK, &format!("{n}%")]),
        }
    };
    if ok {
        format!("Volume : {}", current_volume())
    } else {
        "Je n'ai pas réussi à régler le volume.".into()
    }
}

fn current_volume() -> String {
    if cfg!(target_os = "macos") {
        // « output volume:50, input volume:75, alert volume:100, output muted:false »
        let Some(s) = capture("osascript", &["-e", "get volume settings"]) else {
            return "inconnu".into();
        };
        let field = |name: &str| s.split(", ").find_map(|p| p.strip_prefix(name));
        let muted = field("output muted:") == Some("true");
        let level = field("output volume:").unwrap_or("?");
        return format!("{level} %{}", if muted { " (muet)" } else { "" });
    }
    if cfg!(windows) {
        return "ajusté".into();
    }
    // « Volume: 0.45 [MUTED] »
    capture("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .and_then(|s| {
            let level: f64 = s.split_whitespace().nth(1)?.parse().ok()?;
            let muted = if s.contains("MUTED") { " (muet)" } else { "" };
            Some(format!("{:.0} %{muted}", level * 100.0))
        })
        .unwrap_or_else(|| "inconnu".into())
}

fn media(arg: &str) -> String {
    let method = match arg.to_lowercase().as_str() {
        "play" | "lecture" => "Play",
        "pause" | "stop" => "Pause",
        "next" | "suivant" => "Next",
        "prev" | "previous" | "précédent" => "Previous",
        _ => "PlayPause",
    };
    let none = || "Aucun lecteur multimédia en cours.".to_string();
    if cfg!(target_os = "macos") {
        let verb = match method {
            "Play" => "play",
            "Pause" => "pause",
            "Next" => "next track",
            "Previous" => "previous track",
            _ => "playpause",
        };
        for player in ["Spotify", "Music"] {
            let script = format!(
                "if application \"{player}\" is running then\n\
                 tell application \"{player}\" to {verb}\nreturn \"ok\"\nend if"
            );
            if capture("osascript", &["-e", &script]).as_deref() == Some("ok") {
                return format!("C'est fait ({player}).");
            }
        }
        return none();
    }
    if cfg!(windows) {
        let key = match method {
            "Next" => 176,
            "Previous" => 177,
            _ => 179,
        };
        let script = format!("(New-Object -ComObject WScript.Shell).SendKeys([char]{key})");
        capture("powershell", &["-NoProfile", "-Command", &script]);
        return "C'est fait.".into();
    }
    let names = capture(
        "dbus-send",
        &[
            "--session",
            "--dest=org.freedesktop.DBus",
            "--print-reply",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.ListNames",
        ],
    )
    .unwrap_or_default();
    const PREFIX: &str = "org.mpris.MediaPlayer2.";
    let Some(player) = names
        .lines()
        .filter_map(|l| l.split('"').nth(1))
        .find(|n| n.starts_with(PREFIX))
    else {
        return none();
    };
    let sent = capture(
        "dbus-send",
        &[
            "--session",
            "--print-reply",
            &format!("--dest={player}"),
            "/org/mpris/MediaPlayer2",
            &format!("org.mpris.MediaPlayer2.Player.{method}"),
        ],
    );
    let short = player[PREFIX.len()..].split('.').next().unwrap_or(player);
    match sent {
        Some(_) => format!("C'est fait ({short})."),
        None => format!("{short} n'a pas répondu."),
    }
}

// ---------------------------------------------------------------------------
// Bureau
// ---------------------------------------------------------------------------

fn screenshot() -> String {
    let dir = platform::data_dir().join("captures");
    let _ = fs::create_dir_all(&dir);
    let name = chrono::Local::now().format("kaze_%Y-%m-%d_%Hh%Mm%S.png");
    let file = dir.join(name.to_string());
    let path = file.to_string_lossy().to_string();

    let attempts: Vec<(&str, Vec<&str>)> = if cfg!(target_os = "macos") {
        vec![("screencapture", vec!["-x", &path])]
    } else if cfg!(windows) {
        vec![(
            "powershell",
            vec![
                "-NoProfile",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
                 $b = [System.Windows.Forms.SystemInformation]::VirtualScreen; \
                 $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height; \
                 $g = [System.Drawing.Graphics]::FromImage($i); \
                 $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); \
                 $i.Save($env:KAZE_SHOT)",
            ],
        )]
    } else {
        vec![
            ("spectacle", vec!["-b", "-n", "-f", "-o", &path]),
            ("gnome-screenshot", vec!["-f", &path]),
            ("grim", vec![&path]),
            ("scrot", vec![&path]),
            ("import", vec!["-window", "root", &path]),
        ]
    };
    for (program, args) in attempts {
        let mut cmd = command(program);
        cmd.args(args).env("KAZE_SHOT", &path);
        let _ = run(cmd, Duration::from_secs(10));
        if file.exists() {
            return format!("Capture enregistrée : {path}");
        }
    }
    if cfg!(target_os = "macos") {
        "macOS a refusé la capture. Autorise Kaze dans Réglages Système > Confidentialité et sécurité > Enregistrement de l'écran.".into()
    } else {
        "Je n'ai trouvé aucun outil de capture d'écran.".into()
    }
}

fn lock_screen() -> String {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("pmset", &["displaysleepnow"])
    } else if cfg!(windows) {
        ("rundll32.exe", &["user32.dll,LockWorkStation"])
    } else {
        ("loginctl", &["lock-session"])
    };
    match capture(program, args) {
        Some(_) => "Session verrouillée.".into(),
        None => "Je n'ai pas réussi à verrouiller la session.".into(),
    }
}

fn open_app(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return "Quelle application faut-il ouvrir ?".into();
    }
    let kind = match name.to_lowercase().as_str() {
        "fichiers" | "explorateur" | "finder" | "files" | "dossiers" => "files",
        "terminal" | "console" | "konsole" => "terminal",
        "editeur" | "éditeur" | "éditeur de texte" | "bloc-notes" | "notepad" => "editor",
        "parametres" | "paramètres" | "réglages" | "settings" => "settings",
        "calculatrice" | "calculette" | "calculator" => "calculator",
        "moniteur" | "moniteur système" | "gestionnaire de tâches" => "monitor",
        "navigateur" | "browser" => "browser",
        _ => "",
    };
    let opened = match kind {
        "files" => platform::open_path(&platform::home_dir().to_string_lossy()).is_ok(),
        "browser" => platform::open_path("https://duckduckgo.com").is_ok(),
        _ if cfg!(target_os = "macos") => open_mac_app(kind, name),
        _ if cfg!(windows) => open_windows_app(kind, name),
        _ => open_linux_app(kind, name),
    };
    if opened {
        format!("J'ouvre {name}.")
    } else {
        format!("Je ne trouve pas l'application « {name} ».")
    }
}

fn open_mac_app(kind: &str, name: &str) -> bool {
    let bundle = match kind {
        "terminal" => "com.apple.Terminal",
        "editor" => "com.apple.TextEdit",
        "settings" => "com.apple.systempreferences",
        "calculator" => "com.apple.calculator",
        "monitor" => "com.apple.ActivityMonitor",
        _ => return capture("open", &["-a", name]).is_some(),
    };
    capture("open", &["-b", bundle]).is_some()
}

fn open_windows_app(kind: &str, name: &str) -> bool {
    let target = match kind {
        "terminal" => "powershell",
        "editor" => "notepad",
        "settings" => "ms-settings:",
        "calculator" => "calc",
        "monitor" => "taskmgr",
        _ => name,
    };
    // Le nom passe par l'environnement : PowerShell ne l'interprète pas comme du code.
    let mut cmd = command("powershell");
    cmd.args([
        "-NoProfile",
        "-Command",
        "Start-Process -FilePath $env:KAZE_APP -ErrorAction Stop",
    ])
    .env("KAZE_APP", target);
    run(cmd, Duration::from_secs(10)).is_ok_and(|o| o.success)
}

fn open_linux_app(kind: &str, name: &str) -> bool {
    let candidates: &[&str] = match kind {
        "terminal" => &["xdg-terminal-exec", "konsole", "ptyxis", "gnome-terminal", "kitty", "alacritty", "xterm"],
        "editor" => &["kate", "kwrite", "gnome-text-editor", "gedit", "mousepad"],
        "settings" => &["systemsettings", "gnome-control-center", "xfce4-settings-manager"],
        "calculator" => &["kcalc", "gnome-calculator", "galculator"],
        "monitor" => &["plasma-systemmonitor", "gnome-system-monitor", "xfce4-taskmanager"],
        _ => &[],
    };
    if let Some(program) = candidates.iter().find(|c| platform::which(c).is_some()) {
        return spawn_detached(command(program)).is_ok();
    }
    if let Some(argv) = find_desktop_entry(name) {
        let mut cmd = command(&argv[0]);
        cmd.args(&argv[1..]);
        return spawn_detached(cmd).is_ok();
    }
    // Nom d'exécutable simple uniquement : pas d'arguments venus du modèle.
    let simple = name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c));
    simple && platform::which(name).is_some() && spawn_detached(command(name)).is_ok()
}

/// Cherche une application installée (paquets, Flatpak, Snap) par son nom.
fn find_desktop_entry(name: &str) -> Option<Vec<String>> {
    let wanted = name.to_lowercase();
    let home = platform::home_dir();
    let dirs = [
        home.join(".local/share/applications"),
        home.join(".local/share/flatpak/exports/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        PathBuf::from("/var/lib/snapd/desktop/applications"),
    ];
    let mut partial = None;
    for entry in dirs.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "desktop") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some((title, exec)) = parse_desktop_entry(&text) else {
            continue;
        };
        let title = title.to_lowercase();
        let id = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        if title == wanted || id == wanted || id.rsplit('.').next() == Some(wanted.as_str()) {
            return Some(exec);
        }
        if partial.is_none() && title.split_whitespace().any(|w| w == wanted) {
            partial = Some(exec);
        }
    }
    partial
}

/// Nom et commande d'un fichier `.desktop` visible dans les menus.
fn parse_desktop_entry(text: &str) -> Option<(String, Vec<String>)> {
    let section = text.split("\n[").next()?;
    let get = |key: &str| {
        section
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    if get("NoDisplay") == Some("true") || get("Type") != Some("Application") {
        return None;
    }
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = get("Exec")?.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => current.extend(chars.next()),
            ' ' if !quoted => argv.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    argv.push(current);
    // %u, %F… : emplacements pour des fichiers, sans objet ici. @@ : marqueurs Flatpak.
    argv.retain(|a| !a.is_empty() && !a.starts_with('%') && !a.starts_with("@@"));
    (!argv.is_empty()).then(|| (get("Name").unwrap_or_default().to_string(), argv))
}

fn url_for(target: &str) -> String {
    let t = target.trim();
    let lower = t.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return t.to_string();
    }
    let host = t.split('/').next().unwrap_or("");
    if host.contains('.') && !t.contains(char::is_whitespace) && !host.ends_with('.') && !t.contains(':') {
        return format!("https://{t}");
    }
    let mut query = String::new();
    for b in t.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => query.push(b as char),
            b' ' => query.push('+'),
            _ => query.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://duckduckgo.com/?q={query}")
}

fn open_url(target: &str) -> String {
    if target.trim().is_empty() {
        return "Quelle page faut-il ouvrir ?".into();
    }
    let url = url_for(target);
    match platform::open_path(&url) {
        Ok(()) => format!("J'ouvre {url}"),
        Err(e) => format!("Impossible d'ouvrir le navigateur : {e}"),
    }
}

// ---------------------------------------------------------------------------
// Fichiers et terminal
// ---------------------------------------------------------------------------

fn list_files(path: &str) -> String {
    let dir = platform::expand_tilde(path);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => return format!("Impossible de lire {} : {e}", dir.display()),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let is_dir = e.path().is_dir();
            (!name.starts_with('.')).then(|| if is_dir { format!("{name}/") } else { name })
        })
        .collect();
    names.sort_by_key(|n| (!n.ends_with('/'), n.to_lowercase()));
    let total = names.len();
    if total == 0 {
        return format!("{} est vide.", dir.display());
    }
    names.truncate(60);
    let more = match total.saturating_sub(60) {
        0 => String::new(),
        n => format!("\n… et {n} autres"),
    };
    format!("{} ({total}) :\n{}{more}", dir.display(), names.join("\n"))
}

fn find_files(query: &str) -> String {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return "Quel fichier faut-il chercher ?".into();
    }
    let found = search(&platform::home_dir(), &query, Duration::from_secs(8));
    if found.is_empty() {
        format!("Aucun fichier trouvé pour « {query} ».")
    } else {
        found
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Parcours en largeur : les fichiers les moins enfouis sortent en premier.
fn search(root: &Path, query: &str, budget: Duration) -> Vec<PathBuf> {
    const SKIPPED: [&str; 4] = ["node_modules", "target", "AppData", "Library"];
    let start = std::time::Instant::now();
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    while let Some((dir, depth)) = queue.pop_front() {
        if start.elapsed() > budget {
            break;
        }
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || SKIPPED.contains(&name.as_str()) {
                continue;
            }
            if name.to_lowercase().contains(query) {
                found.push(entry.path());
                if found.len() >= 15 {
                    return found;
                }
            }
            // `file_type` ne suit pas les liens : pas de boucle infinie.
            if depth < 7 && entry.file_type().is_ok_and(|t| t.is_dir()) {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }
    found
}

fn read_file(path: &str) -> String {
    if path.trim().is_empty() {
        return "Quel fichier faut-il lire ?".into();
    }
    let path = platform::expand_tilde(path);
    if !path.is_file() {
        return format!("{} n'existe pas ou n'est pas un fichier.", path.display());
    }
    let mut bytes = Vec::new();
    let read = fs::File::open(&path).and_then(|f| f.take(64 * 1024).read_to_end(&mut bytes));
    if let Err(e) = read {
        return format!("Impossible de lire {} : {e}", path.display());
    }
    if bytes.contains(&0) {
        return format!("{} n'est pas un fichier texte.", path.display());
    }
    truncate(String::from_utf8_lossy(&bytes).into_owned())
}

/// Simple filet contre les accidents : la vraie protection est la confirmation,
/// toujours demandée pour une commande.
fn is_destructive(cmd: &str) -> bool {
    let normalized = cmd.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let blocked = [
        "rm -rf /", "rm -fr /", "rm -rf ~", "rm -fr ~", "rm -rf $home", "rm -rf *", "mkfs",
        "dd if=", "of=/dev/", "> /dev/sd", "> /dev/nvme", ":(){", "diskutil erase", "format c:",
        "chmod -r 777 /", "remove-item -recurse -force c:", "sudo ",
    ];
    // « rm -rf /tmp/x » reste possible : seule la racine nue est visée.
    blocked.iter().any(|b| {
        normalized.match_indices(b).any(|(i, _)| {
            let rest = &normalized[i + b.len()..];
            !b.ends_with('/') || b.contains("dev") || rest.is_empty() || rest.starts_with([' ', '*', ';', '&'])
        })
    })
}

fn run_command(cmd_line: &str) -> String {
    if cmd_line.is_empty() {
        return "La commande est vide.".into();
    }
    if is_destructive(cmd_line) {
        return "Je refuse cette commande : elle est trop dangereuse. Lance-la toi-même dans un terminal si tu es sûr.".into();
    }
    let mut cmd;
    if cfg!(windows) {
        cmd = command("powershell");
        cmd.args(["-NoProfile", "-Command", cmd_line]);
    } else {
        cmd = command("sh");
        cmd.args(["-c", cmd_line]);
    }
    cmd.current_dir(platform::home_dir());
    match run(cmd, SHELL_TIMEOUT) {
        Ok(out) if out.timed_out => {
            format!("Commande arrêtée après {} s.\n{}", SHELL_TIMEOUT.as_secs(), truncate(out.text))
        }
        Ok(out) if out.text.is_empty() && out.success => "Commande terminée, sans sortie.".into(),
        Ok(out) if out.success => truncate(out.text),
        Ok(out) => format!("La commande a échoué.\n{}", truncate(out.text)),
        Err(e) => format!("Impossible d'exécuter la commande : {e}"),
    }
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// Enregistre la conversation en Markdown dans `Documents/Kaze`.
pub fn export_markdown(entries: &[crate::agent::Entry], name: &str) -> Result<PathBuf, String> {
    use crate::agent::Role;
    let now = chrono::Local::now();
    let mut md = format!("# Conversation avec Kaze\n\n{}\n", now.format("%d/%m/%Y %H:%M"));
    for e in entries {
        let (who, text) = match (&e.role, &e.task) {
            (Role::User, _) => ("Moi".into(), e.text.clone()),
            (Role::Kaze, _) => ("Kaze".into(), e.text.clone()),
            (Role::Action, t) => (
                t.as_ref().map_or_else(|| "Action".into(), Task::describe),
                format!("```\n{}\n```", e.text),
            ),
        };
        md.push_str(&format!("\n## {who}\n\n{text}\n"));
    }
    let documents = platform::home_dir().join("Documents");
    let base = if documents.is_dir() { documents } else { platform::home_dir() };
    let dir = base.join("Kaze");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let clean: String = name
        .trim()
        .trim_end_matches(".md")
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' })
        .collect();
    let stem = if clean.is_empty() {
        now.format("%Y-%m-%d_%Hh%M").to_string()
    } else {
        clean
    };
    let path = dir.join(format!("{stem}.md"));
    fs::write(&path, md).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_arguments() {
        assert_eq!(parse_volume("+10"), Some(Volume::Delta(10)));
        assert_eq!(parse_volume("-10 %"), Some(Volume::Delta(-10)));
        assert_eq!(parse_volume("150"), Some(Volume::Set(100)));
        assert_eq!(parse_volume("mute"), Some(Volume::Toggle));
        assert_eq!(parse_volume("fort"), None);
    }

    #[test]
    fn urls() {
        assert_eq!(url_for("https://a.fr/?x=1&y=2"), "https://a.fr/?x=1&y=2");
        assert_eq!(url_for("rust-lang.org/learn"), "https://rust-lang.org/learn");
        assert_eq!(url_for("météo & pluie"), "https://duckduckgo.com/?q=m%C3%A9t%C3%A9o+%26+pluie");
        // Un fichier local ou un autre protocole devient une simple recherche.
        assert!(url_for("file:///etc/passwd").starts_with("https://duckduckgo.com/"));
        assert!(url_for("javascript:alert(1).x").starts_with("https://duckduckgo.com/"));
    }

    #[test]
    fn destructive_commands_are_refused() {
        for bad in ["rm -rf /", "rm  -rf  ~", "RM -RF /*", "sudo ls", "dd if=/dev/zero of=/dev/sda", "ls; rm -rf / ;"] {
            assert!(is_destructive(bad), "{bad}");
        }
        for ok in ["ls -la", "rm -rf /tmp/essai", "git status", "echo format"] {
            assert!(!is_destructive(ok), "{ok}");
        }
    }

    #[test]
    fn unknown_or_dangerous_actions_always_ask() {
        for action in ["run_command", "clear_notes", "lock_screen", "n'importe quoi"] {
            assert_eq!(Task::new(action, "").consent(), Consent::Always);
        }
    }

    #[test]
    fn desktop_entries() {
        let text = "[Desktop Entry]\nType=Application\nName=Mon App\nExec=\"/opt/mon app/run\" --new %U\n[Desktop Action x]\nExec=non\n";
        let (name, argv) = parse_desktop_entry(text).unwrap();
        assert_eq!(name, "Mon App");
        assert_eq!(argv, ["/opt/mon app/run", "--new"]);
        assert!(parse_desktop_entry("[Desktop Entry]\nType=Link\nExec=x").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn commands_run_from_home() {
        assert_eq!(run_command("echo bonjour"), "bonjour");
        assert!(run_command("exit 3").starts_with("La commande a échoué"));
    }

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("kaze-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("sous/dossier")).unwrap();
        fs::write(dir.join("sous/dossier/Recette.txt"), "du riz").unwrap();
        fs::write(dir.join("image.bin"), [0u8, 1, 2]).unwrap();
        let path = |p: &str| dir.join(p).to_string_lossy().to_string();
        assert_eq!(search(&dir, "recette", Duration::from_secs(5)).len(), 1);
        assert_eq!(read_file(&path("sous/dossier/Recette.txt")), "du riz");
        assert!(read_file(&path("image.bin")).contains("pas un fichier texte"));
        assert!(list_files(&path("")).contains("sous/"));
        fs::remove_dir_all(dir).unwrap();
    }
}
