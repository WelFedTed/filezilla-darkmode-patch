//! The look FileZilla starts in: Auto (follow Windows' app mode), Light or
//! Dark.
//!
//! Saved for the current user as the string value `Theme` ("auto", "light" or
//! "dark") under `HKEY_CURRENT_USER\Software\FileZilla Dark Mode`, where the
//! add-on reads it each time FileZilla starts (see the add-on's settings.rs).
//! With nothing saved, FileZilla is dark. Saving needs no administrator rights.

use crate::engine::Error;

/// The user's choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, clap::ValueEnum)]
pub enum Look {
    /// Follow Windows' app mode (Settings > Personalisation > Colours)
    Auto,
    /// FileZilla's normal light look
    Light,
    /// Dark
    #[default]
    Dark,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Auto, Look::Light, Look::Dark];

    /// How the choice is saved.
    pub fn key(self) -> &'static str {
        match self {
            Look::Auto => "auto",
            Look::Light => "light",
            Look::Dark => "dark",
        }
    }

    /// How the choice is shown.
    pub fn label(self) -> &'static str {
        match self {
            Look::Auto => "Auto",
            Look::Light => "Light",
            Look::Dark => "Dark",
        }
    }

    fn parse(s: &str) -> Option<Look> {
        Look::ALL
            .into_iter()
            .find(|l| l.key().eq_ignore_ascii_case(s.trim()))
    }
}

/// The saved choice, or Dark when there is none.
pub fn get() -> Look {
    registry::read()
        .and_then(|s| Look::parse(&s))
        .unwrap_or_default()
}

/// Save a choice. It applies from FileZilla's next start.
pub fn set(look: Look) -> Result<(), Error> {
    registry::write(look.key())
        .map_err(|code| Error::Io(std::io::Error::from_raw_os_error(code as i32)))
}

#[cfg(windows)]
mod registry {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };

    const KEY: PCWSTR = w!("Software\\FileZilla Dark Mode");
    const VALUE: PCWSTR = w!("Theme");

    pub fn read() -> Option<String> {
        let mut buf = [0u16; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    /// Returns the Windows error code on failure.
    pub fn write(value: &str) -> Result<(), u32> {
        let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                REG_SZ.0,
                Some(data.as_ptr() as *const _),
                (data.len() * 2) as u32,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(status.0)
        }
    }
}

#[cfg(not(windows))]
mod registry {
    pub fn read() -> Option<String> {
        None
    }
    pub fn write(_value: &str) -> Result<(), u32> {
        Err(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_looks_round_trip() {
        for look in Look::ALL {
            assert_eq!(Look::parse(look.key()), Some(look));
        }
        assert_eq!(Look::parse(" DARK "), Some(Look::Dark));
        assert_eq!(Look::parse("blue"), None);
        assert_eq!(Look::default(), Look::Dark);
    }
}
