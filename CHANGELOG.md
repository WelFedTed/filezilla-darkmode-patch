# Changelog

What changed in each release, in plain terms. `scripts/release.ps1` publishes
the section for the version being released as that release's notes on GitHub,
so add a section here before releasing.

## 0.1.10 — 2026-12-16

- Message boxes, such as the confirmation before deleting files on the
  server, show their text in light grey instead of black.

## 0.1.9 — 2026-12-13

- **Remove dark mode** and **Update dark mode** are safe after FileZilla itself
  has been updated: they keep FileZilla's new zlib1.dll instead of putting
  back the older copy saved when dark mode was installed. The patcher now says
  when an update of FileZilla has switched dark mode off, and offers to
  install it again.
- Removing dark mode no longer deletes zlib1.dll when FileZilla's own copy
  is missing; it stops and says so, changing nothing.
- Fixes in the add-on: toolbar icon lists are no longer read while wxWidgets
  rebuilds a toolbar (a possible crash, e.g. when moving FileZilla to a
  screen with different scaling), the image lists it makes are freed, and a
  DLL that unloads while the add-on checks it can no longer crash FileZilla.
- The command line accepts paths like `.` or `C:/...` and still notices a
  running FileZilla. After installing with Appearance set to Light, the
  patcher no longer says to start FileZilla to see dark mode.

## 0.1.8 — 2026-12-12

- When the patcher window has more to show than fits (an untested FileZilla's
  warning with a message under it), the middle of the window scrolls instead
  of the Appearance row slipping under the bottom bar.

## 0.1.7 — 2026-12-12

- New icon: an amber contrast symbol (a half-filled circle, for light and
  dark) in place of the moon, still on the stamp-shaped tile.

## 0.1.6 — 2026-12-12

- While FileZilla is open, the patcher offers **Close FileZilla**, so you can
  install, update or remove dark mode without switching windows. It closes
  FileZilla the same way its own close button does, so FileZilla can still
  ask about queued transfers first.
- The patcher window keeps one size: it can no longer be resized or
  maximised.

## 0.1.5 — 2026-12-12

- The patcher window has a new design. A status card at the top says whether
  dark mode is installed and offers the one thing to do next: install it,
  update it, or start FileZilla. Before installing on a FileZilla version
  that hasn't been tested, an amber warning explains what that means.
- Below it, the FileZilla folder (with **Change…** for portable copies), its
  version, the add-on and whether FileZilla is running are listed together,
  and Appearance is a three-way Auto / Light / Dark switch.
- While the patcher works, the card says what it's doing and shows a moving
  bar. A newer patcher shows as a banner across the top, and **Remove dark
  mode** and **Check for updates** sit at the bottom.

## 0.1.4 — 2026-12-12

- Choose how FileZilla looks: **Auto**, **Light** or **Dark**, from the new
  Appearance row in the patcher (or `filezilla-darkmode-patcher theme`).
  Auto follows Windows' light or dark app mode, and Light gives FileZilla its normal look
  without removing dark mode. The choice applies the next time FileZilla
  starts.

## 0.1.3 — 2026-12-12

- New look, matching Visual Studio Code's "Dark 2026" theme: its colours, and
  its flat style with thin outlines, a blue outline on the box you're typing
  in, a blue line on the selected tab and a blue default button.
- Disabled toolbar buttons are shown in dim grey so they stay visible, while
  the other toolbar icons keep their colours.
- The Synchronized browsing button no longer goes missing from the toolbar.
- Tabs no longer turn light after the mouse passes over them.
- More of FileZilla is dark: dialogs such as About, Check for Updates and
  Export settings, tab pages and the space around tabs (Site Manager,
  Settings), group boxes and their frames, drop-down lists, and scroll bars.
- The selected item in plain lists (such as the language list in Settings) is
  no longer a white bar with unreadable text.
- Menu items no longer disappear after the mouse passes over them, and the
  light line under the menu bar is gone.
- Labels no longer sit in dark boxes on top of lighter backgrounds.
- The title bar matches the window on Windows 11.
- The patcher has a **Start FileZilla** button, so you can install dark mode
  and try it from the same window. Its status (such as whether FileZilla is
  running) now stays up to date while it is open.
- The patcher has a **Check for updates** button that asks GitHub for a newer
  version at any time, so you can keep the patcher and dark mode up to date.
- The patcher's icon now has the perforated postage-stamp outline of
  FileZilla's own icon.
- For troubleshooting, setting `FILEZILLA_DARKMODE_LOG=1` before starting
  FileZilla writes a diagnostic log to `%TEMP%\filezilla-darkmode.log`.
- Borders are now dark too: the light outlines around text boxes, file lists,
  folder trees and the message log are gone, and so are the light lines under
  the toolbar and between panels.
- Status bars are redrawn dark with subtle separators between their sections.
- The text box you're typing in gets a slightly brighter border.
- Fixed a small memory leak each time a FileZilla window closed.

## 0.1.2 — 2026-12-11

- More of FileZilla is dark: the message log, the Host / Username / Password /
  Port boxes, the Local site and Remote site boxes, list column headers and
  status bars.
- After updating the patcher, an **Update dark mode** button brings the
  installed dark mode up to date in one click.
- The patcher has its own icon, and version details under
  Properties > Details.

## 0.1.1 — 2026-12-11

- The patcher window now has buttons: **Install dark mode**,
  **Remove dark mode**, **Browse…** (for portable copies of FileZilla) and
  **Update patcher**.
- It only asks for administrator rights (the Windows prompt) when it needs
  them to change FileZilla's folder.

## 0.1.0 — 2026-12-11

First release.

- One `.exe` that finds your FileZilla and gives it a dark mode: title bar,
  menu bar, toolbar, panels, file lists and folder trees.
- Warns you if your FileZilla version hasn't been tested with the patch.
- Removing dark mode puts FileZilla's original files back exactly.
- Also works from the command line (`status`, `patch`, `unpatch`, `update`).
- Updates itself from GitHub releases.
