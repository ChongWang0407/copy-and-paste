use std::sync::atomic::Ordering;

use tauri::AppHandle;
use tauri_plugin_global_shortcut::GlobalShortcutExt;

use crate::global_state::*;

/// While a hotkey is being recorded the clipboard is ignored, and registered
/// shortcuts step aside so pressing one reaches the recorder.
#[tauri::command]
pub fn set_recording_mode(app_handle: AppHandle, enabled: bool) -> Result<(), String> {
    if IS_RECORDING.swap(enabled, Ordering::SeqCst) == enabled { return Ok(()); }
    if enabled {
        app_handle.global_shortcut().unregister_all().map_err(|e| e.to_string())
    } else {
        let result = crate::app::commands::sync_registered_hotkeys(&app_handle);
        use tauri::Emitter;
        let _ = app_handle.emit_to("main", "wake-hotkey-changed", ());
        result.map_err(|e| e.to_string())
    }
}
