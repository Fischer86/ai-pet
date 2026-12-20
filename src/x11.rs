//! Réglages X11/XWayland que winit n'expose pas : présence sur tous les bureaux
//! virtuels et suppression de l'ombre rectangulaire que KWin ajoute à la fenêtre transparente.

use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, Window};

/// Attend (en tâche de fond) que la fenêtre existe, puis applique les réglages une seule fois.
pub fn apply_window_hints(title: &'static str) {
    std::thread::spawn(move || {
        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(200));
            if try_apply(title).is_some() {
                return;
            }
        }
    });
}

fn try_apply(title: &str) -> Option<()> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    let atom = |name: &[u8]| Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom);

    let net_wm_name = atom(b"_NET_WM_NAME")?;
    let utf8 = atom(b"UTF8_STRING")?;
    let win = find_window(&conn, root, title, net_wm_name, utf8)?;

    let _ = conn.delete_property(win, atom(b"_KDE_NET_WM_SHADOW")?);
    let state = atom(b"_NET_WM_STATE")?;
    let sticky = atom(b"_NET_WM_STATE_STICKY")?;
    // _NET_WM_STATE_ADD = 1, source = application normale
    let event = ClientMessageEvent::new(32, win, state, [1, sticky, 0, 1, 0]);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )
    .ok()?;
    conn.flush().ok()
}

fn find_window<C: Connection>(
    conn: &C,
    win: Window,
    title: &str,
    net_wm_name: u32,
    utf8: u32,
) -> Option<Window> {
    for (prop, kind) in [
        (net_wm_name, utf8),
        (AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()),
    ] {
        let reply = conn
            .get_property(false, win, prop, kind, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok());
        if reply.is_some_and(|r| r.value == title.as_bytes()) {
            return Some(win);
        }
    }
    let tree = conn.query_tree(win).ok()?.reply().ok()?;
    tree.children
        .into_iter()
        .find_map(|child| find_window(conn, child, title, net_wm_name, utf8))
}
