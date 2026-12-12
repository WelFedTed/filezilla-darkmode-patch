//! Detecting whether a given FileZilla executable is currently running, and
//! asking it to close.

use std::path::Path;

/// True if any running process's image path equals `exe` (case-insensitive).
pub fn is_running(exe: &Path) -> bool {
    !matching_pids(exe).is_empty()
}

/// Ask every running copy of `exe` to close, as its own close button would:
/// FileZilla may still ask about queued transfers first. Returns how many
/// windows were asked; 0 means none could be found.
pub fn request_close(exe: &Path) -> usize {
    imp::close_windows_of(&matching_pids(exe))
}

fn matching_pids(exe: &Path) -> Vec<u32> {
    let target = exe.to_string_lossy().to_lowercase();
    imp::running_filezillas()
        .into_iter()
        .filter(|(_, path)| path.to_lowercase() == target)
        .map(|(pid, _)| pid)
        .collect()
}

#[cfg(windows)]
mod imp {
    use windows::core::{BOOL, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GW_OWNER,
        WM_CLOSE,
    };

    /// Process ids and full image paths of running processes named
    /// filezilla.exe.
    pub fn running_filezillas() -> Vec<(u32, String)> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut entry).is_ok();
            while ok {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case("filezilla.exe") {
                    if let Some(path) = image_path(entry.th32ProcessID) {
                        out.push((entry.th32ProcessID, path));
                    }
                }
                ok = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    fn image_path(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let res = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            res.ok()?;
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    struct Search<'a> {
        pids: &'a [u32],
        found: Vec<HWND>,
    }

    /// Post WM_CLOSE to the visible main (unowned top-level) windows of `pids`.
    pub fn close_windows_of(pids: &[u32]) -> usize {
        if pids.is_empty() {
            return 0;
        }
        let mut search = Search {
            pids,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut search as *mut Search as isize));
            search
                .found
                .iter()
                .filter(|&&hwnd| PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok())
                .count()
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam.0 as *mut Search);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let unowned = GetWindow(hwnd, GW_OWNER).is_err();
        if search.pids.contains(&pid) && IsWindowVisible(hwnd).as_bool() && unowned {
            search.found.push(hwnd);
        }
        true.into()
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn running_filezillas() -> Vec<(u32, String)> {
        Vec::new()
    }

    pub fn close_windows_of(_pids: &[u32]) -> usize {
        0
    }
}
