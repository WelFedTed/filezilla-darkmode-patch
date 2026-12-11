# Changelog

What changed in each release, in plain terms. `scripts/release.ps1` publishes
the section for the version being released as that release's notes on GitHub,
so add a section here before releasing.

## Unreleased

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
