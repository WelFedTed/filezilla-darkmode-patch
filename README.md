# FileZilla Dark Mode Patcher

An open-source patcher that adds a **dark mode** option to the free
[FileZilla](https://filezilla-project.org/) FTP client on Windows.

FileZilla is built on wxWidgets 3.2, which has no native Windows dark mode, so
FileZilla cannot go dark on its own. This project ships a small add-on that
teaches it how, plus a one-click patcher that installs the add-on into your
existing FileZilla installation.

![The patcher window: dark mode is on, with Start FileZilla, the installation details and the Auto / Light / Dark choice](docs/patcher.png)

> **Not affiliated with the FileZilla project or Tim Kosse.** This is an
> independent, unofficial modification. "FileZilla" is a trademark of its
> respective owner. No FileZilla source code, binaries, or logos are
> distributed in this repository.

## What you get

- A **single `.exe`** — no installer, nothing else to download.
- It **finds your installed FileZilla** automatically (registry + default
  locations), with a **Change…** button for portable copies.
- It **checks your FileZilla version** against a list of tested versions and
  **warns you clearly** if yours is untested (you can still choose to proceed).
- **Install dark mode** and **Remove dark mode** are both one click. While
  installed, FileZilla starts dark (menu bar, toolbar, panels, lists, dialogs,
  title bar). Removing it restores FileZilla's original files exactly. If
  FileZilla is open, **Close FileZilla** closes it first, as its own close
  button would.
- **Appearance: Auto / Light / Dark** chooses how FileZilla starts. Auto follows
  Windows' app mode (Settings > Personalisation > Colours > "Choose your app
  mode"); Light leaves FileZilla's normal look untouched without removing dark
  mode. The choice applies the next time FileZilla starts.
  **Start FileZilla** opens it straight from the patcher to see the result.
- The dark theme follows the colours and flat style of **Visual Studio Code's
  "Dark 2026"** theme: quiet one-pixel outlines, a blue accent on the focused
  box and selected tab, and a blue default button. Toolbar icons keep their
  colours.
- It asks for **administrator rights only when needed**: the window runs
  normally and shows the Windows prompt when you install into or remove from
  `Program Files`.
- The same `.exe` is also a **command-line tool** (see below), for scripting
  and deployment.
- The patcher **updates itself** from GitHub releases: it checks when it opens,
  and **Check for updates** asks GitHub again at any time. A new patcher
  brings the newest dark mode with it and offers to install that too.

## Command line

Double-clicking the `.exe` opens the patcher window. Run it from a terminal
with a command to use it as a CLI instead:

```text
filezilla-darkmode-patcher                     open the patcher window
filezilla-darkmode-patcher status [--json]     show the detected FileZilla and patch state
filezilla-darkmode-patcher patch [--force]     install the dark mode add-on
filezilla-darkmode-patcher unpatch             remove it
filezilla-darkmode-patcher update [--check]    update the patcher to the latest release
filezilla-darkmode-patcher theme [auto|light|dark]  show or choose the appearance FileZilla starts in
filezilla-darkmode-patcher gui                 open the patcher window
filezilla-darkmode-patcher --help
```

`status`, `patch` and `unpatch` accept `--path <folder>` to use a specific
FileZilla folder (for example a portable copy) instead of the detected install.
`patch` refuses an untested FileZilla version unless you pass `--force`.

`update` checks this project's GitHub releases; if a newer one exists it
downloads the new `filezilla-darkmode-patcher.exe`, verifies it against the published
`.sha256`, and replaces itself in place (the new version runs the next time you
start it). Pass `--check` to only report whether an update is available. When a
newer release is out, the window offers an **Update patcher** button that does
the same and restarts into the new version.

`theme` with no argument shows the current choice; with one it saves it for
the current user (no administrator rights needed). It applies the next time
FileZilla starts. Nothing saved means dark.

From the command line, patching a FileZilla in `Program Files` needs an
**administrator terminal** (`status` tells you whether you have write access).
The window doesn't: it asks through the Windows prompt instead.

| Exit code | Meaning |
|---|---|
| 0 | Success (including "not patched, nothing to remove") |
| 1 | Other error |
| 2 | Invalid arguments |
| 3 | FileZilla not found |
| 4 | Untested FileZilla version (re-run with `--force`) |
| 5 | FileZilla is running; close it first |
| 6 | No write access to the FileZilla folder (run as administrator) |
| 7 | The add-on is not included in this build |

One `.exe` serves both: it is a console program, so terminals wait for it and
receive its output and exit code. On Windows 11 24H2 and later it opens no
console window when double-clicked. On older Windows a console window may
flash briefly before the patcher window appears.

## How it works

The patcher does **not** modify `filezilla.exe`. Editing the executable would
break on every FileZilla release and invalidate its digital signature.

Instead, the patcher installs a small companion library into the FileZilla
program folder. When FileZilla starts, the add-on applies Windows' dark theme
to the application's windows and controls, supplies dark colors where
FileZilla asks the system for them, and draws the parts Windows draws through
its theme engine (tabs, buttons, text-box outlines, column headers, menu items)
flat and dark itself. All of this happens in the memory of the running
FileZilla. To remove the patch, the add-on file is deleted — nothing about
FileZilla itself is changed.

To see what the add-on is doing, set the environment variable
`FILEZILLA_DARKMODE_LOG=1` before starting FileZilla. It then writes a log to
`%TEMP%\filezilla-darkmode.log`:

```powershell
$env:FILEZILLA_DARKMODE_LOG = 1; & "C:\Program Files\FileZilla FTP Client\filezilla.exe"
```

If anything inside the add-on fails, it does nothing rather than risk the host
application.

## Compatibility

Tested versions are tracked in [`compatibility.json`](compatibility.json). The
patcher fetches the latest copy at startup, so newly tested versions are picked
up without shipping a new patcher. Running on an untested version shows a
warning and offers **Patch anyway** or **Cancel**.

## Building from source

Requirements: Windows, PowerShell 7, a recent stable Rust toolchain (MSVC) and
Visual Studio 2022 build tools (for the Windows SDK resource compiler).

Everything is built and tested locally; there is no CI. To check formatting,
run the tests, build the release exe and smoke-test it:

```powershell
./scripts/build.ps1
```

The result is `dist\filezilla-darkmode-patcher.exe` plus a `.sha256` checksum file.

The exe's icon is `patcher/resources/app.ico`, drawn by `scripts/make-icon.ps1`
(re-run it only to change the design): an original amber contrast symbol (a
half-filled circle, for light and dark) on a tile with the perforated
postage-stamp outline of FileZilla's own icon. Its version details (Properties >
Details) are generated from `Cargo.toml` at build time.

To publish a release, bump `version` in `Cargo.toml`, rename the `## Unreleased`
heading in [`CHANGELOG.md`](CHANGELOG.md) to `## <version> — <date>`, commit and
push, then:

```powershell
./scripts/release.ps1 -DryRun
```

```powershell
./scripts/release.ps1
```

The release script refuses to run unless `main` is clean and in sync with
GitHub, the version's tag is new, and the changelog has notes for it. It then
builds, tags the commit and creates the GitHub release with
[`gh`](https://cli.github.com/), using that changelog section as the release
notes.
`-DryRun` does every check and the build but publishes nothing.

The patcher is built with [GPUI](https://www.gpui.rs/), the GPU-accelerated UI
framework from the Zed editor.

## Safety notes

- Writing into `Program Files` needs administrator rights. The patcher does
  not ask for them up front: the window will ask when you patch, and the CLI
  tells you to use an administrator terminal.
- Because an unsigned executable that writes to `Program Files` and updates
  itself looks suspicious, SmartScreen and antivirus may warn on first run.
  Each release includes a `.sha256` file so you can check the download.

## License

[MIT](LICENSE).
