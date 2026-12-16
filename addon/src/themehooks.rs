//! Dark drawing for the parts that wxWidgets and the Windows common controls
//! draw through the theme API (uxtheme), which ignores system colours entirely:
//! notebook tabs and pages, column headers, push buttons, text and combo box
//! outlines, group-box frames, and wxWidgets' owner-drawn menu items (the ones
//! with icons, whose text colour comes from the theme too).
//!
//! [`crate::syscolor`] points these uxtheme imports at the hooks below, in
//! FileZilla's own modules and the common-controls library only, so shell and
//! file dialogs keep their own drawing:
//!   - `OpenThemeData` / `Ex` / `ForDpi` and `CloseThemeData` record which theme
//!     class (TAB, EDIT, MENU, ...) each theme handle belongs to;
//!   - `DrawThemeBackground` / `Ex` draw the parts listed in [`draw_dark`] flat,
//!     in the VS Code colours of [`crate::palette`], and pass every other part
//!     to the real function;
//!   - `DrawThemeText` / `Ex` draw the labels of tabs, check boxes, radio
//!     buttons and group boxes in light text (see [`text_color`]);
//!   - in the common controls, `GetThemeColor` makes the task dialog's text
//!     light (wxWidgets shows its message boxes as task dialogs);
//!   - in FileZilla's modules only, `GetThemeColor` makes theme text colours
//!     readable and light fills and outlines dark, `GetThemeSysColor` /
//!     `GetThemeSysColorBrush` return the same dark system colours as the
//!     GetSysColor hook, and `GetCurrentThemeName` stops wxWidgets choosing
//!     hard-coded white notebook pages (see [`hook_theme_name`]).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{s, w, HRESULT, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, S_OK};
use windows::Win32::Graphics::Gdi::{
    CreatePen, DeleteObject, DrawTextW, Ellipse, FillRect, FrameRect, IntersectClipRect, Polyline,
    RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode, SetTextColor, BACKGROUND_MODE,
    DRAW_TEXT_FORMAT, HBRUSH, HDC, HGDIOBJ, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::chrome::brush;
use crate::log::dlog;
use crate::palette::*;
use crate::syscolor::{dark_brush, dark_color};

type OpenFn = unsafe extern "system" fn(HWND, PCWSTR) -> isize;
type OpenExFn = unsafe extern "system" fn(HWND, PCWSTR, u32) -> isize;
type CloseFn = unsafe extern "system" fn(isize) -> HRESULT;
type DrawFn = unsafe extern "system" fn(isize, HDC, i32, i32, *const RECT, *const RECT) -> HRESULT;
type DrawExFn =
    unsafe extern "system" fn(isize, HDC, i32, i32, *const RECT, *const DtbgOpts) -> HRESULT;
type TextFn =
    unsafe extern "system" fn(isize, HDC, i32, i32, PCWSTR, i32, u32, u32, *const RECT) -> HRESULT;
type TextExFn = unsafe extern "system" fn(
    isize,
    HDC,
    i32,
    i32,
    PCWSTR,
    i32,
    u32,
    *mut RECT,
    *const DttOpts,
) -> HRESULT;
type ColorFn = unsafe extern "system" fn(isize, i32, i32, i32, *mut COLORREF) -> HRESULT;
type SysColorFn = unsafe extern "system" fn(isize, i32) -> u32;
type SysBrushFn = unsafe extern "system" fn(isize, i32) -> HBRUSH;
type ThemeNameFn =
    unsafe extern "system" fn(*mut u16, i32, *mut u16, i32, *mut u16, i32) -> HRESULT;

/// DTBGOPTS (uxtheme.h).
#[repr(C)]
pub struct DtbgOpts {
    size: u32,
    flags: u32,
    clip: RECT,
}
const DTBG_CLIPRECT: u32 = 0x1;

/// The start of DTTOPTS (uxtheme.h): enough to read its flags.
#[repr(C)]
pub struct DttOpts {
    size: u32,
    flags: u32,
}
const DTT_CALCRECT: u32 = 0x200;

static OPEN: AtomicUsize = AtomicUsize::new(0);
static OPEN_EX: AtomicUsize = AtomicUsize::new(0);
static OPEN_DPI: AtomicUsize = AtomicUsize::new(0);
static CLOSE: AtomicUsize = AtomicUsize::new(0);
static DRAW: AtomicUsize = AtomicUsize::new(0);
static DRAW_EX: AtomicUsize = AtomicUsize::new(0);
static TEXT_FN: AtomicUsize = AtomicUsize::new(0);
static TEXT_EX: AtomicUsize = AtomicUsize::new(0);
static COLOR: AtomicUsize = AtomicUsize::new(0);
static SYS_COLOR: AtomicUsize = AtomicUsize::new(0);
static SYS_BRUSH: AtomicUsize = AtomicUsize::new(0);
static THEME_NAME: AtomicUsize = AtomicUsize::new(0);

/// Theme classes we draw parts of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Tab,
    Edit,
    ComboBox,
    Button,
    Header,
    Menu,
    TaskDialog,
    Other,
}

// Parts and states (vssym32.h).
const TABP_TABITEM: i32 = 1;
const TABP_TOPTABITEMBOTHEDGE: i32 = 8;
const TABP_PANE: i32 = 9;
const TABP_BODY: i32 = 10;
const TABP_AEROWIZARDBODY: i32 = 11;
const TIS_HOT: i32 = 2;
const TIS_SELECTED: i32 = 3;
const TIS_FOCUSED: i32 = 5;

const EP_BACKGROUND: i32 = 3;
const EP_BACKGROUNDWITHBORDER: i32 = 5;
const EP_EDITBORDER_HVSCROLL: i32 = 9;

const CP_DROPDOWNBUTTON: i32 = 1;
const CP_BORDER: i32 = 4;
const CP_READONLY: i32 = 5;
const CP_DROPDOWNBUTTONLEFT: i32 = 7;

const BP_PUSHBUTTON: i32 = 1;
const BP_GROUPBOX: i32 = 4;
const PBS_HOT: i32 = 2;
const PBS_PRESSED: i32 = 3;
const PBS_DISABLED: i32 = 4;
const PBS_DEFAULTED: i32 = 5;
const PBS_DEFAULTED_ANIMATING: i32 = 6;

const HP_HEADERITEMRIGHT: i32 = 3;

const MENU_POPUPBACKGROUND: i32 = 9;
const MENU_POPUPBORDERS: i32 = 10;
const MENU_POPUPCHECK: i32 = 11;
const MENU_POPUPCHECKBACKGROUND: i32 = 12;
const MENU_POPUPGUTTER: i32 = 13;
const MENU_POPUPITEM: i32 = 14;
const MENU_POPUPSEPARATOR: i32 = 15;
const MENU_POPUPSUBMENU: i32 = 16;
const MPI_HOT: i32 = 2;
const MPI_DISABLED: i32 = 3;
const MPI_DISABLEDHOT: i32 = 4;

// Theme colour properties (vssym32.h).
const TMT_BORDERCOLOR: i32 = 3801;
const TMT_TEXTCOLOR: i32 = 3803;
const TMT_FILLCOLOR: i32 = 3802;
const TMT_FILLCOLORHINT: i32 = 3821;
const TMT_BORDERCOLORHINT: i32 = 3822;

/// What we know of one open theme handle.
struct Opened {
    class: Class,
    /// The class list as opened, for the log.
    list: String,
    /// How many opens we have seen not yet closed. Windows hands back the same
    /// handle when one window opens the same class twice (wxWidgets briefly
    /// opens the tab control's own "TAB" theme to read a colour), so a close
    /// only ends the handle once every open is closed.
    opens: u32,
}

type ThemeMap = HashMap<isize, Opened>;

/// Theme handle -> what was opened.
fn themes() -> &'static Mutex<ThemeMap> {
    static T: OnceLock<Mutex<ThemeMap>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

fn class_of(theme: isize) -> Option<(Class, String)> {
    themes()
        .lock()
        .unwrap()
        .get(&theme)
        .map(|o| (o.class, o.list.clone()))
}

fn note_open(map: &mut ThemeMap, theme: isize, list: String) {
    map.entry(theme)
        .and_modify(|o| o.opens += 1)
        .or_insert_with(|| Opened {
            class: parse_class(&list),
            list,
            opens: 1,
        });
}

fn note_close(map: &mut ThemeMap, theme: isize) {
    if let Some(o) = map.get_mut(&theme) {
        o.opens -= 1;
        if o.opens == 0 {
            map.remove(&theme);
        }
    }
}

/// Resolve the real uxtheme functions once. Returns false without uxtheme.
pub unsafe fn resolve_reals() -> bool {
    if DRAW.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else {
        return false;
    };
    let set = |slot: &AtomicUsize, p: Option<unsafe extern "system" fn() -> isize>| {
        if let Some(p) = p {
            slot.store(p as usize, Ordering::Relaxed);
        }
    };
    set(&OPEN, GetProcAddress(ux, s!("OpenThemeData")));
    set(&OPEN_EX, GetProcAddress(ux, s!("OpenThemeDataEx")));
    set(&OPEN_DPI, GetProcAddress(ux, s!("OpenThemeDataForDpi")));
    set(&CLOSE, GetProcAddress(ux, s!("CloseThemeData")));
    set(&DRAW_EX, GetProcAddress(ux, s!("DrawThemeBackgroundEx")));
    set(&TEXT_FN, GetProcAddress(ux, s!("DrawThemeText")));
    set(&TEXT_EX, GetProcAddress(ux, s!("DrawThemeTextEx")));
    set(&COLOR, GetProcAddress(ux, s!("GetThemeColor")));
    set(&SYS_COLOR, GetProcAddress(ux, s!("GetThemeSysColor")));
    set(&SYS_BRUSH, GetProcAddress(ux, s!("GetThemeSysColorBrush")));
    set(&THEME_NAME, GetProcAddress(ux, s!("GetCurrentThemeName")));
    // Last: its being set is what marks the others as resolved.
    set(&DRAW, GetProcAddress(ux, s!("DrawThemeBackground")));
    DRAW.load(Ordering::Relaxed) != 0
}

/// The hook for an imported uxtheme function, if we hook it in this kind of
/// module (`app`: FileZilla's own, else the common controls) and its real
/// counterpart was found, so the hook always has something to call.
pub fn replacement(name: &str, app: bool) -> Option<usize> {
    let (real, hook) = match name {
        "OpenThemeData" => (&OPEN, hook_open as OpenFn as usize),
        "OpenThemeDataEx" => (&OPEN_EX, hook_open_ex as OpenExFn as usize),
        "OpenThemeDataForDpi" => (&OPEN_DPI, hook_open_dpi as OpenExFn as usize),
        "CloseThemeData" => (&CLOSE, hook_close as CloseFn as usize),
        "DrawThemeBackground" => (&DRAW, hook_draw as DrawFn as usize),
        "DrawThemeBackgroundEx" => (&DRAW_EX, hook_draw_ex as DrawExFn as usize),
        "DrawThemeText" => (&TEXT_FN, hook_text as TextFn as usize),
        "DrawThemeTextEx" => (&TEXT_EX, hook_text_ex as TextExFn as usize),
        "GetThemeColor" if app => (&COLOR, hook_color as ColorFn as usize),
        "GetThemeColor" => (&COLOR, hook_color_cc as ColorFn as usize),
        "GetThemeSysColor" if app => (&SYS_COLOR, hook_sys_color as SysColorFn as usize),
        "GetThemeSysColorBrush" if app => (&SYS_BRUSH, hook_sys_brush as SysBrushFn as usize),
        "GetCurrentThemeName" if app => (&THEME_NAME, hook_theme_name as ThemeNameFn as usize),
        _ => return None,
    };
    (real.load(Ordering::Relaxed) != 0).then_some(hook)
}

/// The class of a theme class list: its first entry, without any "SubApp::"
/// prefix or "-Variant" suffix ("DarkMode_Explorer::Tab;Tab" -> Tab,
/// "Button-OK;Button" -> Button, as the common controls open push buttons).
fn parse_class(list: &str) -> Class {
    let first = list.split(';').next().unwrap_or("");
    let name = first.rsplit("::").next().unwrap_or("").trim();
    let name = name.split('-').next().unwrap_or("");
    match name.to_ascii_uppercase().as_str() {
        "TAB" => Class::Tab,
        "EDIT" => Class::Edit,
        "COMBOBOX" => Class::ComboBox,
        "BUTTON" => Class::Button,
        "HEADER" => Class::Header,
        "MENU" => Class::Menu,
        "TASKDIALOGSTYLE" => Class::TaskDialog,
        _ => Class::Other,
    }
}

unsafe fn record(theme: isize, classes: PCWSTR) {
    if theme == 0 || classes.is_null() {
        return;
    }
    let list = classes.to_string().unwrap_or_default();
    note_open(&mut themes().lock().unwrap(), theme, list);
}

unsafe extern "system" fn hook_open(hwnd: HWND, classes: PCWSTR) -> isize {
    let real: OpenFn = std::mem::transmute(OPEN.load(Ordering::Relaxed));
    let t = real(hwnd, classes);
    record(t, classes);
    t
}

unsafe extern "system" fn hook_open_ex(hwnd: HWND, classes: PCWSTR, flags: u32) -> isize {
    let real: OpenExFn = std::mem::transmute(OPEN_EX.load(Ordering::Relaxed));
    let t = real(hwnd, classes, flags);
    record(t, classes);
    t
}

unsafe extern "system" fn hook_open_dpi(hwnd: HWND, classes: PCWSTR, dpi: u32) -> isize {
    let real: OpenExFn = std::mem::transmute(OPEN_DPI.load(Ordering::Relaxed));
    let t = real(hwnd, classes, dpi);
    record(t, classes);
    t
}

unsafe extern "system" fn hook_close(theme: isize) -> HRESULT {
    note_close(&mut themes().lock().unwrap(), theme);
    let real: CloseFn = std::mem::transmute(CLOSE.load(Ordering::Relaxed));
    real(theme)
}

/// Log each (class list, part, state) combination once, with what we did.
fn log_part(list: &str, part: i32, state: i32, handled: bool) {
    if !crate::log::enabled() {
        return;
    }
    static SEEN: OnceLock<Mutex<HashSet<(String, i32, i32)>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if seen.lock().unwrap().insert((list.to_string(), part, state)) {
        dlog!(
            "theme part {list} part={part} state={state} -> {}",
            if handled { "dark" } else { "system" }
        );
    }
}

// ---- Drawing helpers ----

unsafe fn fill(hdc: HDC, rc: &RECT, c: COLORREF) {
    FillRect(hdc, rc, brush(c));
}

unsafe fn frame(hdc: HDC, rc: &RECT, c: COLORREF) {
    FrameRect(hdc, rc, brush(c));
}

fn width(rc: &RECT) -> i32 {
    rc.right - rc.left
}

fn height(rc: &RECT) -> i32 {
    rc.bottom - rc.top
}

/// A filled rectangle with a 1px outline and rounded corners. The corners
/// outside the curve are left as they are (the parent background).
unsafe fn rounded(hdc: HDC, rc: &RECT, fill_color: COLORREF, line: COLORREF) {
    let r = (height(rc) / 6).clamp(2, 8);
    let pen = CreatePen(PS_SOLID, 1, line);
    let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
    let old_brush = SelectObject(hdc, HGDIOBJ(brush(fill_color).0));
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

/// An open polyline in `c`, `thickness` pixels wide.
unsafe fn lines(hdc: HDC, points: &[POINT], c: COLORREF, thickness: i32) {
    let pen = CreatePen(PS_SOLID, thickness.max(1), c);
    let old = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = Polyline(hdc, points);
    SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

/// A chevron pointing right (`down` false) or down, centred in `rc`.
unsafe fn chevron(hdc: HDC, rc: &RECT, c: COLORREF, down: bool) {
    let (cx, cy) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
    let s = (width(rc).min(height(rc)) / 5).max(2);
    let pts = if down {
        [
            POINT {
                x: cx - s,
                y: cy - s / 2,
            },
            POINT {
                x: cx,
                y: cy + s / 2,
            },
            POINT {
                x: cx + s + 1,
                y: cy - s / 2 - 1,
            },
        ]
    } else {
        [
            POINT {
                x: cx - s / 2,
                y: cy - s,
            },
            POINT {
                x: cx + s / 2,
                y: cy,
            },
            POINT {
                x: cx - s / 2 - 1,
                y: cy + s + 1,
            },
        ]
    };
    lines(hdc, &pts, c, (s / 3).max(1));
}

/// Draw a known part dark. Returns false to let the real function draw it.
unsafe fn draw_dark(class: Class, hdc: HDC, part: i32, state: i32, rc: &RECT) -> bool {
    match class {
        Class::Tab => draw_tab(hdc, part, state, rc),
        Class::Edit => match part {
            EP_BACKGROUND => {
                fill(hdc, rc, INPUT);
                true
            }
            // The border parts, with and without scroll bars. States 2 and 3
            // (hot, focused) brighten the outline; the background-with-border
            // part numbers its states differently (hot 2, focused 4).
            EP_BACKGROUNDWITHBORDER..=EP_EDITBORDER_HVSCROLL => {
                let active = if part == EP_BACKGROUNDWITHBORDER {
                    state == 4
                } else {
                    state == 3
                };
                fill(hdc, rc, INPUT);
                frame(hdc, rc, if active { FOCUS } else { INPUT_BORDER });
                true
            }
            _ => false,
        },
        Class::ComboBox => match part {
            // The outline of an editable combo box: normal, hot, focused, disabled.
            CP_BORDER => {
                fill(hdc, rc, INPUT);
                frame(hdc, rc, if state == 3 { FOCUS } else { INPUT_BORDER });
                true
            }
            // A drop-down list's whole face: normal, hot, pressed, disabled.
            CP_READONLY => {
                let bg = match state {
                    2 => HOVER,
                    3 => PRESSED,
                    _ => INPUT,
                };
                fill(hdc, rc, bg);
                frame(hdc, rc, INPUT_BORDER);
                true
            }
            // The drop-down arrow, as a quiet chevron on the field colour.
            CP_DROPDOWNBUTTON | 6 | CP_DROPDOWNBUTTONLEFT => {
                if state == 2 || state == 3 {
                    fill(hdc, rc, if state == 2 { HOVER } else { PRESSED });
                }
                let c = if state == 4 {
                    TEXT_DISABLED
                } else {
                    TEXT_MUTED
                };
                chevron(hdc, rc, c, true);
                true
            }
            _ => false,
        },
        Class::Button => match part {
            BP_PUSHBUTTON => {
                let (bg, line) = match state {
                    PBS_DEFAULTED | PBS_DEFAULTED_ANIMATING => (BUTTON, BUTTON),
                    PBS_HOT => (HOVER, BUTTON_BORDER),
                    PBS_PRESSED => (PRESSED, BUTTON_BORDER),
                    PBS_DISABLED => (PANEL, BORDER),
                    _ => (PANEL, BUTTON_BORDER),
                };
                rounded(hdc, rc, bg, line);
                true
            }
            // Group-box frame (the label is drawn over it separately).
            BP_GROUPBOX => {
                frame(hdc, rc, BORDER);
                true
            }
            _ => false,
        },
        // Column headers: flat on the list colour, a separator on the right
        // and a line along the bottom.
        Class::Header if (0..=HP_HEADERITEMRIGHT).contains(&part) => {
            let bg = match state {
                2 | 5 | 8 => LIST_HOVER,
                3 | 6 | 9 => PRESSED,
                _ => EDITOR,
            };
            fill(hdc, rc, bg);
            let inset = height(rc) / 5;
            fill(
                hdc,
                &RECT {
                    left: rc.right - 1,
                    top: rc.top + inset,
                    bottom: rc.bottom - inset,
                    ..*rc
                },
                BORDER,
            );
            fill(
                hdc,
                &RECT {
                    top: rc.bottom - 1,
                    ..*rc
                },
                BORDER,
            );
            true
        }
        Class::Menu => draw_menu(hdc, part, state, rc),
        _ => false,
    }
}

/// Notebook tabs and pages: everything on the panel colour, the selected tab
/// joined to its page and marked with the accent line, as in VS Code.
unsafe fn draw_tab(hdc: HDC, part: i32, state: i32, rc: &RECT) -> bool {
    match part {
        TABP_PANE => {
            fill(hdc, rc, PANEL);
            frame(hdc, rc, BORDER);
            true
        }
        TABP_BODY | TABP_AEROWIZARDBODY => {
            fill(hdc, rc, PANEL);
            true
        }
        TABP_TABITEM..=TABP_TOPTABITEMBOTHEDGE => {
            let selected = state == TIS_SELECTED || state == TIS_FOCUSED;
            fill(hdc, rc, if state == TIS_HOT { HOVER } else { PANEL });
            let side = |r: RECT| fill(hdc, &r, BORDER);
            if selected {
                // Sides, then the accent line along the top. (Bottom tabs are
                // drawn upside down and flipped, so it lands on their bottom.)
                side(RECT {
                    right: rc.left + 1,
                    ..*rc
                });
                side(RECT {
                    left: rc.right - 1,
                    ..*rc
                });
                let t = (height(rc) / 12).max(1);
                fill(
                    hdc,
                    &RECT {
                        bottom: rc.top + t,
                        ..*rc
                    },
                    ACCENT,
                );
            } else {
                // Unselected tabs sit on the page's top border.
                side(RECT {
                    top: rc.bottom - 1,
                    ..*rc
                });
            }
            true
        }
        _ => false,
    }
}

/// wxWidgets' owner-drawn popup-menu items (those with icons).
unsafe fn draw_menu(hdc: HDC, part: i32, state: i32, rc: &RECT) -> bool {
    match part {
        MENU_POPUPBACKGROUND | MENU_POPUPGUTTER => {
            fill(hdc, rc, MENU);
            true
        }
        MENU_POPUPBORDERS => {
            fill(hdc, rc, MENU);
            frame(hdc, rc, MENU_SEPARATOR);
            true
        }
        MENU_POPUPCHECKBACKGROUND => true,
        MENU_POPUPITEM => {
            if state == MPI_HOT {
                rounded(hdc, rc, MENU_SELECTION, ACCENT);
            } else {
                fill(hdc, rc, MENU);
            }
            true
        }
        MENU_POPUPSEPARATOR => {
            fill(hdc, rc, MENU);
            let y = (rc.top + rc.bottom) / 2;
            fill(
                hdc,
                &RECT {
                    top: y,
                    bottom: y + 1,
                    ..*rc
                },
                MENU_SEPARATOR,
            );
            true
        }
        // Check mark (states 1, 2) or radio bullet (3, 4); even states disabled.
        MENU_POPUPCHECK => {
            let c = if state % 2 == 0 { TEXT_DISABLED } else { TEXT };
            let (cx, cy) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
            let s = (width(rc).min(height(rc)) * 3 / 10).max(3);
            if state <= 2 {
                let pts = [
                    POINT { x: cx - s, y: cy },
                    POINT {
                        x: cx - s / 3,
                        y: cy + s * 2 / 3,
                    },
                    POINT {
                        x: cx + s,
                        y: cy - s * 2 / 3,
                    },
                ];
                lines(hdc, &pts, c, (s / 3).max(1));
            } else {
                let r = (s / 2).max(2);
                let pen = CreatePen(PS_SOLID, 1, c);
                let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
                let old_brush = SelectObject(hdc, HGDIOBJ(brush(c).0));
                let _ = Ellipse(hdc, cx - r, cy - r, cx + r + 1, cy + r + 1);
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                let _ = DeleteObject(HGDIOBJ(pen.0));
            }
            true
        }
        MENU_POPUPSUBMENU => {
            let c = if state == 2 { TEXT_DISABLED } else { TEXT };
            chevron(hdc, rc, c, false);
            true
        }
        _ => false,
    }
}

/// Shared body of both DrawThemeBackground hooks.
unsafe fn try_draw(
    theme: isize,
    hdc: HDC,
    part: i32,
    state: i32,
    rc: *const RECT,
    clip: Option<&RECT>,
) -> bool {
    if rc.is_null() {
        return false;
    }
    let Some((class, list)) = class_of(theme) else {
        // A theme opened somewhere we do not hook: drawn light.
        log_part(&format!("unknown theme {theme:#x}"), part, state, false);
        return false;
    };
    let saved = match clip {
        Some(c) => {
            let s = SaveDC(hdc);
            IntersectClipRect(hdc, c.left, c.top, c.right, c.bottom);
            s
        }
        None => 0,
    };
    let done = draw_dark(class, hdc, part, state, &*rc);
    if saved != 0 {
        let _ = RestoreDC(hdc, saved);
    }
    log_part(&list, part, state, done);
    done
}

unsafe extern "system" fn hook_draw(
    theme: isize,
    hdc: HDC,
    part: i32,
    state: i32,
    rc: *const RECT,
    clip: *const RECT,
) -> HRESULT {
    if try_draw(theme, hdc, part, state, rc, clip.as_ref()) {
        return S_OK;
    }
    let real: DrawFn = std::mem::transmute(DRAW.load(Ordering::Relaxed));
    real(theme, hdc, part, state, rc, clip)
}

unsafe extern "system" fn hook_draw_ex(
    theme: isize,
    hdc: HDC,
    part: i32,
    state: i32,
    rc: *const RECT,
    opts: *const DtbgOpts,
) -> HRESULT {
    let clip = opts
        .as_ref()
        .filter(|o| o.flags & DTBG_CLIPRECT != 0)
        .map(|o| &o.clip);
    if try_draw(theme, hdc, part, state, rc, clip) {
        return S_OK;
    }
    let real: DrawExFn = std::mem::transmute(DRAW_EX.load(Ordering::Relaxed));
    real(theme, hdc, part, state, rc, opts)
}

/// The colour we draw a theme part's text in, for the parts whose theme text
/// colour would be unreadable: notebook tabs, drop-down lists and the labels of
/// check boxes, radio buttons and group boxes. `None` leaves the text to the theme.
fn text_color(class: Class, part: i32, state: i32) -> Option<COLORREF> {
    match (class, part) {
        (Class::Tab, TABP_TABITEM..=TABP_TOPTABITEMBOTHEDGE) => Some(match state {
            TIS_SELECTED | TIS_FOCUSED => TEXT_BRIGHT,
            4 => TEXT_DISABLED,
            _ => TEXT,
        }),
        // Radio buttons and check boxes number their states in fours
        // (unchecked, checked, mixed, ...), each normal, hot, pressed, disabled.
        (Class::Button, 2 | 3) => Some(if state > 0 && (state - 1) % 4 == 3 {
            TEXT_DISABLED
        } else {
            TEXT
        }),
        (Class::Button, BP_GROUPBOX) => Some(if state == 2 { TEXT_DISABLED } else { TEXT }),
        // A drop-down list's face: normal, hot, pressed, disabled.
        (Class::ComboBox, CP_READONLY) => Some(if state == 4 { TEXT_DISABLED } else { TEXT }),
        _ => None,
    }
}

/// Draw a part's text ourselves in `color`, with the font and flags the caller
/// chose, as DrawThemeText would.
unsafe fn draw_text(hdc: HDC, text: PCWSTR, len: i32, flags: u32, rc: &RECT, color: COLORREF) {
    if text.is_null() {
        return;
    }
    let mut chars: Vec<u16> = if len < 0 {
        text.as_wide().to_vec()
    } else {
        std::slice::from_raw_parts(text.0, len as usize).to_vec()
    };
    let mut r = *rc;
    let old_color = SetTextColor(hdc, color);
    let old_mode = SetBkMode(hdc, TRANSPARENT);
    DrawTextW(hdc, &mut chars, &mut r, DRAW_TEXT_FORMAT(flags));
    SetBkMode(hdc, BACKGROUND_MODE(old_mode as u32));
    SetTextColor(hdc, old_color);
}

unsafe extern "system" fn hook_text(
    theme: isize,
    hdc: HDC,
    part: i32,
    state: i32,
    text: PCWSTR,
    len: i32,
    flags: u32,
    flags2: u32,
    rc: *const RECT,
) -> HRESULT {
    if let (Some(rect), Some((class, _))) = (rc.as_ref(), class_of(theme)) {
        if let Some(color) = text_color(class, part, state) {
            draw_text(hdc, text, len, flags, rect, color);
            return S_OK;
        }
    }
    let real: TextFn = std::mem::transmute(TEXT_FN.load(Ordering::Relaxed));
    real(theme, hdc, part, state, text, len, flags, flags2, rc)
}

unsafe extern "system" fn hook_text_ex(
    theme: isize,
    hdc: HDC,
    part: i32,
    state: i32,
    text: PCWSTR,
    len: i32,
    flags: u32,
    rc: *mut RECT,
    opts: *const DttOpts,
) -> HRESULT {
    // Measuring, or effects such as glow and shadow: leave those to uxtheme.
    let plain = opts
        .as_ref()
        .is_none_or(|o| o.flags & !DTT_PLAIN_FLAGS == 0);
    let measuring = opts.as_ref().is_some_and(|o| o.flags & DTT_CALCRECT != 0);
    if let (true, false, Some(rect), Some((class, _))) =
        (plain, measuring, rc.as_ref(), class_of(theme))
    {
        if let Some(color) = text_color(class, part, state) {
            draw_text(hdc, text, len, flags, rect, color);
            return S_OK;
        }
    }
    let real: TextExFn = std::mem::transmute(TEXT_EX.load(Ordering::Relaxed));
    real(theme, hdc, part, state, text, len, flags, rc, opts)
}

/// DTTOPTS flags that only choose colours (text, border, shadow) or the
/// font: safe to replace with our own colour. Anything else (glow, shadow
/// type, composited drawing, callbacks) goes to the real function.
const DTT_PLAIN_FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x2000;

/// Theme colours wxWidgets reads: menu text in the palette's text colours,
/// any other dark text made light, light outlines and fills made dark.
unsafe extern "system" fn hook_color(
    theme: isize,
    part: i32,
    state: i32,
    prop: i32,
    out: *mut COLORREF,
) -> HRESULT {
    let real: ColorFn = std::mem::transmute(COLOR.load(Ordering::Relaxed));
    let hr = real(theme, part, state, prop, out);
    if hr.is_err() || out.is_null() {
        return hr;
    }
    let class = class_of(theme).map(|(c, _)| c);
    let c = (*out).0;
    let mapped = match prop {
        TMT_TEXTCOLOR if class == Some(Class::Menu) => {
            let disabled =
                part == MENU_POPUPITEM && (state == MPI_DISABLED || state == MPI_DISABLEDHOT);
            if disabled {
                TEXT_DISABLED.0
            } else {
                TEXT.0
            }
        }
        TMT_TEXTCOLOR => crate::chrome::lighten(c),
        TMT_BORDERCOLOR | TMT_BORDERCOLORHINT if luminance(c) > 0.5 => BORDER.0,
        // wxWidgets paints a notebook (around and between its tabs, and its
        // pages) in the tab body's fill colour, which is light.
        TMT_FILLCOLOR | TMT_FILLCOLORHINT if luminance(c) > 0.5 => match class {
            Some(Class::Edit | Class::ComboBox) => INPUT.0,
            _ => PANEL.0,
        },
        _ => c,
    };
    if mapped != c {
        *out = COLORREF(mapped);
    }
    hr
}

/// Theme colours the common controls read. Only the task dialog's text is
/// changed: wxWidgets shows every message box (delete confirmations and the
/// like) as a task dialog, whose labels take their colour from the theme and
/// came out black on its dark background. Every other control keeps its own.
unsafe extern "system" fn hook_color_cc(
    theme: isize,
    part: i32,
    state: i32,
    prop: i32,
    out: *mut COLORREF,
) -> HRESULT {
    let real: ColorFn = std::mem::transmute(COLOR.load(Ordering::Relaxed));
    let hr = real(theme, part, state, prop, out);
    if hr.is_ok()
        && !out.is_null()
        && prop == TMT_TEXTCOLOR
        && class_of(theme).map(|(c, _)| c) == Some(Class::TaskDialog)
    {
        *out = COLORREF(crate::chrome::lighten((*out).0));
    }
    hr
}

/// Relative lightness (0..1) of a COLORREF, by the usual luma weights.
fn luminance(c: u32) -> f32 {
    let (r, g, b) = (c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff);
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

unsafe extern "system" fn hook_sys_color(theme: isize, index: i32) -> u32 {
    if let Some(c) = dark_color(index) {
        return c;
    }
    let real: SysColorFn = std::mem::transmute(SYS_COLOR.load(Ordering::Relaxed));
    real(theme, index)
}

unsafe extern "system" fn hook_sys_brush(theme: isize, index: i32) -> HBRUSH {
    if dark_color(index).is_some() {
        return dark_brush(index);
    }
    let real: SysBrushFn = std::mem::transmute(SYS_BRUSH.load(Ordering::Relaxed));
    real(theme, index)
}

/// wxWidgets hard-codes white notebook pages when the theme's colour scheme is
/// Aero's "NormalColor" (Windows 10 and 11 report that): report another
/// scheme name to FileZilla's modules, so the pages take the theme's (dark)
/// fill colour instead. The theme file name is left as it is.
unsafe extern "system" fn hook_theme_name(
    file: *mut u16,
    file_len: i32,
    color: *mut u16,
    color_len: i32,
    size: *mut u16,
    size_len: i32,
) -> HRESULT {
    let real: ThemeNameFn = std::mem::transmute(THEME_NAME.load(Ordering::Relaxed));
    let hr = real(file, file_len, color, color_len, size, size_len);
    if hr.is_ok() && !color.is_null() && color_len > 0 {
        let given = PCWSTR(color).to_string().unwrap_or_default();
        let dark: Vec<u16> = "DarkColor".encode_utf16().collect();
        if given == "NormalColor" && dark.len() < color_len as usize {
            std::ptr::copy_nonoverlapping(dark.as_ptr(), color, dark.len());
            *color.add(dark.len()) = 0;
        }
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_handle_opened_twice_survives_one_close() {
        let mut map = ThemeMap::new();
        note_open(&mut map, 7, "Tab".into());
        note_open(&mut map, 7, "TAB".into());
        note_close(&mut map, 7);
        assert_eq!(map.get(&7).map(|o| o.class), Some(Class::Tab));
        note_close(&mut map, 7);
        assert!(!map.contains_key(&7));
        // A close of a handle we never saw opened is ignored.
        note_close(&mut map, 9);
    }

    #[test]
    fn theme_class_lists_are_parsed() {
        assert_eq!(parse_class("TAB"), Class::Tab);
        assert_eq!(parse_class("Tab;Explorer::Tab"), Class::Tab);
        assert_eq!(parse_class("DarkMode_Explorer::Button"), Class::Button);
        assert_eq!(parse_class("Header"), Class::Header);
        assert_eq!(parse_class("menu"), Class::Menu);
        assert_eq!(parse_class("Combobox"), Class::ComboBox);
        assert_eq!(parse_class("ListView"), Class::Other);
        assert_eq!(parse_class("Button-OK;Button"), Class::Button);
        assert_eq!(parse_class("Explorer::ListView;Tab"), Class::Other);
        assert_eq!(parse_class(""), Class::Other);
        assert_eq!(parse_class("TaskDialogStyle"), Class::TaskDialog);
        assert_eq!(
            parse_class("DarkMode_Explorer::TaskDialogStyle"),
            Class::TaskDialog
        );
    }

    #[test]
    fn luminance_runs_dark_to_light() {
        assert!(luminance(0x000000) < 0.01);
        assert!(luminance(0xffffff) > 0.99);
        assert!(luminance(0xdcdcdc) > 0.5);
    }
}
