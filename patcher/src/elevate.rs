//! Running a patch step as administrator, on demand.
//!
//! FileZilla normally lives under Program Files, which only an administrator
//! can change. Rather than making the whole patcher run elevated, the window
//! runs unelevated and, only when a change needs it, starts a hidden copy of
//! this exe through the Windows UAC prompt to do that one CLI command. The
//! copy is marked with [`CHILD_FLAG`] so it opens no console and does not
//! pause; the window reads its exit code (the CLI's documented exit codes).

use std::path::Path;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// First argument marking the hidden elevated copy started by the window.
pub const CHILD_FLAG: &str = "--elevated-child";

/// Run this exe as administrator with `args` (a CLI command), wait for it, and
/// return its exit code. Errors if the prompt was declined or could not start.
pub fn run(args: &[&str]) -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    let params = std::iter::once(CHILD_FLAG)
        .chain(args.iter().copied())
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ");
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
                "Administrator permission was declined, so nothing was changed.".to_string()
            } else {
                format!("could not start the administrator step: {e}")
            });
        }
        let process = info.hProcess;
        WaitForSingleObject(process, INFINITE);
        let mut code = 1u32;
        let got = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        got.map_err(|e| format!("could not read the result of the administrator step: {e}"))?;
        Ok(code)
    }
}

/// Convenience for a folder argument.
pub fn path_arg(p: &Path) -> String {
    p.display().to_string()
}

/// Quote one argument for the Windows command line (CommandLineToArgvW rules).
fn quote(arg: impl AsRef<str>) -> String {
    let arg = arg.as_ref();
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    // Backslashes before the closing quote must be doubled.
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn quoting() {
        assert_eq!(quote("patch"), "patch");
        assert_eq!(
            quote(r"C:\Program Files\FileZilla FTP Client"),
            r#""C:\Program Files\FileZilla FTP Client""#
        );
        assert_eq!(quote(r"C:\My Dir\"), r#""C:\My Dir\\""#);
        assert_eq!(quote(r#"a "b""#), r#""a \"b\"""#);
        assert_eq!(quote(""), r#""""#);
    }
}
