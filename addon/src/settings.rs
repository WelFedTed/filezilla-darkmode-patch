//! Which look the user chose in the patcher: Auto, Light or Dark.
//!
//! The patcher saves the choice as the string value `Theme` ("auto", "light"
//! or "dark") under `HKEY_CURRENT_USER\Software\FileZilla Dark Mode`. It is
//! read once, when FileZilla starts, so a change applies from the next start.
//! With no choice saved, FileZilla is dark (the add-on's behaviour before the
//! choice existed). Auto follows Windows' app mode (Settings > Personalisation
//! > Colours > "Choose your app mode").

use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

/// The user's choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Auto,
    Light,
    Dark,
}

/// Parse a saved choice; anything unrecognised is `None`.
fn parse(s: &str) -> Option<Choice> {
    match s.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(Choice::Auto),
        "light" => Some(Choice::Light),
        "dark" => Some(Choice::Dark),
        _ => None,
    }
}

/// Whether dark mode should apply, given the choice and whether Windows' apps
/// are set to dark.
fn wants_dark(choice: Choice, windows_dark: bool) -> bool {
    match choice {
        Choice::Dark => true,
        Choice::Light => false,
        Choice::Auto => windows_dark,
    }
}

unsafe fn read_string(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 64];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        key,
        name,
        RRF_RT_REG_SZ,
        None,
        Some(buf.as_mut_ptr() as *mut c_void),
        Some(&mut size),
    );
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

unsafe fn read_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        key,
        name,
        RRF_RT_REG_DWORD,
        None,
        Some(&mut value as *mut u32 as *mut c_void),
        Some(&mut size),
    );
    (status == ERROR_SUCCESS).then_some(value)
}

/// The saved choice, or Dark when there is none.
pub fn choice() -> Choice {
    unsafe { read_string(w!("Software\\FileZilla Dark Mode"), w!("Theme")) }
        .and_then(|s| parse(&s))
        .unwrap_or(Choice::Dark)
}

/// Whether Windows' apps are set to dark (`AppsUseLightTheme` is 0). Light
/// when the setting is missing, as on a fresh Windows.
fn windows_apps_dark() -> bool {
    unsafe {
        read_dword(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
        )
    }
    .is_some_and(|v| v == 0)
}

/// The choice, and whether FileZilla should be dark this time.
pub fn use_dark() -> (Choice, bool) {
    let choice = choice();
    // Windows' own setting only matters (and is only read) for Auto.
    let windows_dark = choice == Choice::Auto && windows_apps_dark();
    (choice, wants_dark(choice, windows_dark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_choices_are_parsed() {
        assert_eq!(parse("auto"), Some(Choice::Auto));
        assert_eq!(parse(" Light "), Some(Choice::Light));
        assert_eq!(parse("DARK"), Some(Choice::Dark));
        assert_eq!(parse("blue"), None);
    }

    #[test]
    fn auto_follows_windows() {
        assert!(wants_dark(Choice::Auto, true));
        assert!(!wants_dark(Choice::Auto, false));
        assert!(wants_dark(Choice::Dark, false));
        assert!(!wants_dark(Choice::Light, true));
    }
}
