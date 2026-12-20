//! Réglages AppKit que winit n'expose pas.

use objc2_app_kit::{NSView, NSWindowCollectionBehavior};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Rend Kaze visible sur tous les Spaces, y compris à côté d'une app en plein écran, et
/// retire l'ombre que macOS dessinerait autour de la fenêtre transparente.
pub fn configure_window(window: &impl HasWindowHandle) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY : winit garantit que `ns_view` est une NSView valide tant que le handle est emprunté,
    // et eframe crée l'application sur le thread principal.
    let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    if let Some(ns_window) = view.window() {
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        ns_window.setHasShadow(false);
    }
}
