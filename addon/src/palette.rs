//! The colours of the dark theme, in one place.
//!
//! They follow Visual Studio Code's "Dark 2026" theme
//! (`extensions/theme-defaults/themes/2026-dark.json` in the VS Code
//! repository). Where VS Code uses a translucent colour, the value here is that
//! colour already blended over the background it sits on, since Win32 drawing
//! has no alpha. The VS Code key each colour comes from is noted beside it.

use windows::Win32::Foundation::COLORREF;

/// Build a COLORREF (0x00BBGGRR) from RGB components.
pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

/// Lists, trees, the message log and the queue (`editor.background`).
pub const EDITOR: COLORREF = rgb(0x12, 0x13, 0x14);
/// Window chrome: dialogs, toolbar, menu bar, status bar, notebook pages
/// (`sideBar.background`, `titleBar.activeBackground`, `panel.background`).
pub const PANEL: COLORREF = rgb(0x19, 0x1a, 0x1b);
/// Text and combo boxes (`input.background`).
pub const INPUT: COLORREF = rgb(0x19, 0x1a, 0x1b);
/// Text and combo box outlines (`input.border`).
pub const INPUT_BORDER: COLORREF = rgb(0x33, 0x35, 0x36);
/// Dividers and control outlines (`widget.border`, `panel.border`).
pub const BORDER: COLORREF = rgb(0x2a, 0x2b, 0x2c);
/// The outline of the focused control (`focusBorder`, 70% over PANEL).
pub const FOCUS: COLORREF = rgb(0x30, 0x70, 0x8c);
/// The accent line on the selected tab and menu item (`tab.activeBorderTop`).
pub const ACCENT: COLORREF = rgb(0x39, 0x94, 0xbc);
/// Tree connector lines: a little stronger than BORDER so they stay visible.
pub const TREE_LINE: COLORREF = rgb(0x40, 0x41, 0x42);

/// Normal text (`foreground`).
pub const TEXT: COLORREF = rgb(0xbf, 0xbf, 0xbf);
/// Status-bar and secondary text (`statusBar.foreground`).
pub const TEXT_MUTED: COLORREF = rgb(0x8c, 0x8c, 0x8c);
/// Disabled text. VS Code's `disabledForeground` (#555555) is too faint for
/// Windows' disabled labels, which carry real information, so slightly lighter.
pub const TEXT_DISABLED: COLORREF = rgb(0x6e, 0x6e, 0x6e);
/// Text on selections (`list.activeSelectionForeground`).
pub const TEXT_BRIGHT: COLORREF = rgb(0xed, 0xed, 0xed);
/// Hyperlinks (`textLink.foreground`).
pub const LINK: COLORREF = rgb(0x48, 0xa0, 0xc7);

/// Selected text in text boxes (`editor.selectionBackground`, over EDITOR).
pub const SELECTION: COLORREF = rgb(0x24, 0x5c, 0x73);
/// A hovered button or tab (`button.secondaryHoverBackground`, over PANEL).
pub const HOVER: COLORREF = rgb(0x27, 0x28, 0x29);
/// A hovered list header (`list.hoverBackground`, over EDITOR).
pub const LIST_HOVER: COLORREF = rgb(0x25, 0x25, 0x26);
/// A pressed button or header, an open menu-bar item (`inputOption.activeBackground`).
pub const PRESSED: COLORREF = rgb(0x31, 0x32, 0x33);

/// The default (primary) push button (`button.background`).
pub const BUTTON: COLORREF = rgb(0x29, 0x7a, 0xa0);
/// Secondary push-button outline (`button.secondaryBorder`).
pub const BUTTON_BORDER: COLORREF = rgb(0x33, 0x35, 0x36);

/// Menu bar item under the mouse (`menubar.selectionBackground`).
pub const MENUBAR_HOT: COLORREF = rgb(0x24, 0x25, 0x26);
/// Popup menus and tooltips (`menu.background`, `editorWidget.background`).
pub const MENU: COLORREF = rgb(0x20, 0x21, 0x22);
/// The highlighted popup-menu item (`menu.selectionBackground`, over MENU).
pub const MENU_SELECTION: COLORREF = rgb(0x24, 0x32, 0x39);
/// Popup-menu separators and outline (`menu.separatorBackground`, `menu.border`).
pub const MENU_SEPARATOR: COLORREF = rgb(0x2a, 0x2b, 0x2c);

/// Toolbar icons are redrawn in greys between these two (darkest and lightest
/// parts of the original), close to VS Code's `icon.foreground` (#8C8C8C) and
/// `foreground` (#BFBFBF).
pub const ICON_DARK: u8 = 0x5c;
pub const ICON_LIGHT: u8 = 0xcc;
/// The same for disabled toolbar buttons.
pub const ICON_DISABLED_DARK: u8 = 0x3c;
pub const ICON_DISABLED_LIGHT: u8 = 0x6a;
