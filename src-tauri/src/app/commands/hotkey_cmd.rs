use crate::app_state::SettingsState;
use crate::error::{AppError, AppResult};
use crate::global_state::HOTKEY_STRING;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager};
use crate::infrastructure::repository::settings_repo::SettingsRepository;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

fn is_win_v_hotkey(hotkey: &str) -> bool {
    parse_shortcut(hotkey).is_some_and(|candidate| candidate == Shortcut::new(
        Some(tauri_plugin_global_shortcut::Modifiers::SUPER), tauri_plugin_global_shortcut::Code::KeyV,
    ))
}

fn should_register_main_hotkey(hotkey: &str) -> bool {
    if hotkey.is_empty() {
        return false;
    }

    // Never turn a Win+V setting into Command+V and intercept system paste.
    !is_win_v_hotkey(hotkey)
}

pub(crate) fn parse_shortcut(hotkey: &str) -> Option<Shortcut> {
    if hotkey.is_empty()
        || hotkey.eq_ignore_ascii_case("MouseMiddle")
        || hotkey.eq_ignore_ascii_case("MButton")
    {
        return None;
    }

    hotkey.split('+').map(|part| if part.trim().eq_ignore_ascii_case("win") { "Super" } else { part.trim() })
        .collect::<Vec<_>>().join("+").parse::<Shortcut>().ok()
}





fn system_conflict(shortcut: &Shortcut) -> bool {
    use tauri_plugin_global_shortcut::Modifiers;
    extern "C" { fn cp_system_hotkey(key: *const std::ffi::c_char, mods: i32) -> bool; }
    let code = std::ffi::CString::new(format!("{:?}", shortcut.key)).unwrap();
    let mut mods = 0;
    for (flag, carbon) in [(Modifiers::SUPER, 256), (Modifiers::SHIFT, 512),
        (Modifiers::ALT, 2048), (Modifiers::CONTROL, 4096)] {
        if shortcut.mods.contains(flag) { mods |= carbon; }
    }
    unsafe { cp_system_hotkey(code.as_ptr(), mods) }
}

fn register_unique_shortcut(
    app_handle: &AppHandle,
    hotkey: &str,
    registered: &mut HashSet<String>,
) -> AppResult<()> {
    let shortcut = parse_shortcut(hotkey).ok_or_else(|| {
        AppError::Validation(format!("快捷键格式不正确，请重新设置。\n当前：{hotkey}"))
    })?;
    if system_conflict(&shortcut) { return Err(AppError::Validation("hotkey_system".into())); }
    let key = format!("{shortcut:?}");
    if registered.insert(key) {
        app_handle
            .global_shortcut()
            .register(shortcut)
            .map_err(|e| AppError::Internal(format!("快捷键设置失败，请换一组按键。\n当前：{hotkey}\n详情：{e}")))?;
    }
    Ok(())
}

pub fn sync_registered_hotkeys(app_handle: &AppHandle) -> AppResult<()> {
    sync_hotkeys(app_handle, false)
}

fn sync_hotkeys(app_handle: &AppHandle, changing_main: bool) -> AppResult<()> {
    if crate::IS_RECORDING.load(Ordering::SeqCst) { return Ok(()); }
    app_handle.global_shortcut().unregister_all().map_err(|e| AppError::Internal(e.to_string()))?;
    let settings = app_handle.state::<SettingsState>();
    let main = settings.main_hotkey.lock().unwrap().clone();
    let mut registered = HashSet::new();
    let wake_result = if should_register_main_hotkey(&main) {
        register_unique_shortcut(app_handle, &main, &mut registered)
    } else { Ok(()) };
    let secondary = if settings.sequential_mode.load(Ordering::Relaxed) {
        let key = settings.sequential_paste_hotkey.lock().unwrap().clone();
        register_unique_shortcut(app_handle, &key, &mut registered)
    } else { Ok(()) };
    if let Err(error) = &secondary { crate::error!("Sequential shortcut: {error}"); }
    if changing_main { wake_result } else { wake_result.and(secondary) }
}

/// `sync_registered_hotkeys` for background threads. The shortcut plugin
/// holds its lock while it waits for the main thread, and the main thread
/// takes that lock to deliver a hotkey press, so a press at the wrong moment
/// froze both. On the main thread the two can't overlap.
pub fn sync_registered_hotkeys_on_main_thread(app_handle: &AppHandle) {
    let handle = app_handle.clone();
    let _ = app_handle.run_on_main_thread(move || {
        let _ = sync_registered_hotkeys(&handle);
    });
}

#[tauri::command]
pub fn register_hotkey(app_handle: AppHandle, hotkey: String) -> AppResult<()> {
    let settings = app_handle.state::<SettingsState>();
    if !hotkey.is_empty() {
        validate_main(&hotkey, &settings.sequential_paste_hotkey.lock().unwrap())?;
    }
    let old = settings.main_hotkey.lock().unwrap().clone();
    crate::IS_RECORDING.store(false, Ordering::SeqCst);
    *settings.main_hotkey.lock().unwrap() = hotkey.clone();
    let db = app_handle.state::<crate::database::DbState>();
    if let Err(error) = sync_hotkeys(&app_handle, true)
        .and_then(|()| db.settings_repo.set("app.hotkey", &hotkey).map_err(AppError::from)) {
        *settings.main_hotkey.lock().unwrap() = old;
        if let Err(restore) = sync_hotkeys(&app_handle, true) {
            crate::error!("Failed to restore shortcuts: {restore}");
            return Err(AppError::Internal("hotkey_restore_failed".into()));
        }
        return Err(error);
    }
    *HOTKEY_STRING.lock().unwrap() = hotkey;
    Ok(())
}

fn validate_main(value: &str, sequential: &str) -> AppResult<()> {
    let shortcut = parse_shortcut(value).ok_or_else(|| AppError::Validation("hotkey_occupied".into()))?;
    if shortcut == "Command+V".parse::<Shortcut>().unwrap() {
        return Err(AppError::Validation("hotkey_reserved_paste".into()));
    }
    if Some(shortcut) == parse_shortcut(sequential) {
        return Err(AppError::Validation("hotkey_sequential".into()));
    }
    if is_typing_hotkey(value) && !is_shift_letter_hotkey(value) {
        return Err(AppError::Validation("hotkey_needs_modifier".into()));
    }
    if system_conflict(&shortcut) { return Err(AppError::Validation("hotkey_system".into())); }
    Ok(())
}

#[tauri::command]
pub fn main_hotkey_active(app: AppHandle) -> bool {
    let settings = app.state::<SettingsState>();
    let value = settings.main_hotkey.lock().unwrap();
    value.is_empty() || parse_shortcut(&value).is_some_and(|key| app.global_shortcut().is_registered(key))
}

static TEST_UNTIL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

#[tauri::command]
pub fn test_main_hotkey(enabled: bool) {
    *TEST_UNTIL.lock().unwrap() = enabled.then(|| std::time::Instant::now() + std::time::Duration::from_secs(6));
}

pub(crate) fn receive_test_hotkey(app: &AppHandle) -> bool {
    if TEST_UNTIL.lock().unwrap().take().is_some_and(|end| std::time::Instant::now() < end) {
        let _ = app.emit_to("main", "wake-hotkey-received", ());
        return true;
    }
    false
}

/// Shift alone (or no modifier) plus a key that types text: registered
/// globally it swallows that character in every app. Mirrors isTypingHotkey
/// in src/shared/lib/hotkeyKey.ts.
pub fn is_typing_hotkey(hotkey: &str) -> bool {
    let parts: Vec<String> = hotkey
        .split('+')
        .map(|p| p.trim().to_uppercase())
        .filter(|p| !p.is_empty())
        .collect();
    let Some(first) = parts.first() else { return false };
    if first == "MOUSEMIDDLE" || first == "MBUTTON" {
        return false;
    }
    const MODIFIERS: [&str; 10] =
        ["CTRL", "CONTROL", "ALT", "OPTION", "MENU", "WIN", "SUPER", "COMMAND", "CMD", "META"];
    if parts.iter().any(|p| MODIFIERS.contains(&p.as_str())) {
        return false;
    }
    let Some(key) = parts.iter().filter(|p| p.as_str() != "SHIFT").last() else { return false };
    let silent = (key.len() >= 2
        && key.starts_with('F')
        && key[1..].parse::<u8>().map_or(false, |n| (1..=24).contains(&n)))
        || matches!(
            key.as_str(),
            "ESC" | "ESCAPE" | "INSERT" | "DELETE" | "HOME" | "END" | "PAGEUP" | "PAGEDOWN"
                | "UP" | "DOWN" | "LEFT" | "RIGHT" | "ARROWUP" | "ARROWDOWN" | "ARROWLEFT"
                | "ARROWRIGHT" | "PRINTSCREEN" | "SCROLLLOCK" | "PAUSE" | "NUMLOCK"
        );
    !silent
}

/// `allow_typing`: the wake hotkey may be Shift + a letter (default ⇧Z) — the
/// user accepts that the character can't be typed while it is registered.
/// Shift plus one letter or digit, e.g. `Shift+Z`.
pub fn is_shift_letter_hotkey(hotkey: &str) -> bool {
    let parts: Vec<String> = hotkey
        .split('+')
        .map(|p| p.trim().to_uppercase())
        .filter(|p| !p.is_empty())
        .collect();
    parts.len() == 2
        && parts[0] == "SHIFT"
        && parts[1].len() == 1
        && parts[1].chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    #[test]
    fn paste_and_normalized_internal_conflicts_are_rejected() {
        assert!(super::validate_main("Super+KeyV", "").unwrap_err().to_string().contains("hotkey_reserved_paste"));
        assert!(super::validate_main("Ctrl+Shift+V", "shift+control+KeyV").unwrap_err().to_string().contains("hotkey_sequential"));
    }

    #[test]
    fn shift_letter_wake_hotkey_is_recognized() {
        assert!(super::is_shift_letter_hotkey("Shift+Z"));
        assert!(!super::is_shift_letter_hotkey("Shift+F5"));
        assert!(!super::is_shift_letter_hotkey("Alt+Z"));
    }

    #[test]
    fn typing_hotkeys_are_refused() {
        for h in ["Shift+S", "Shift+1", "C", "Space"] {
            assert!(super::is_typing_hotkey(h), "{h}");
        }
        for h in ["Alt+C", "Command+Shift+V", "Ctrl+1", "F5", "Shift+F5", "MouseMiddle", ""] {
            assert!(!super::is_typing_hotkey(h), "{h}");
        }
    }

    use super::{is_win_v_hotkey, should_register_main_hotkey};

    #[test]
    fn recognizes_win_v_aliases_without_extra_modifiers() {
        assert!(is_win_v_hotkey("Win+V"));
        assert!(is_win_v_hotkey("Super + v"));
        assert!(!is_win_v_hotkey("Ctrl+Win+V"));
        assert!(!is_win_v_hotkey("Win+C"));
    }

    #[test]
    fn registers_win_v_only_on_windows() {
        assert!(should_register_main_hotkey("Alt+C"));
        assert!(!should_register_main_hotkey(""));
        assert_eq!(
            should_register_main_hotkey("Win+V"),
            cfg!(target_os = "windows")
        );
    }
}
