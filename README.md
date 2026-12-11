# FileZilla Dark Mode Patcher

An open-source patcher that adds a **dark mode** option to the free
[FileZilla](https://filezilla-project.org/) FTP client on Windows.

FileZilla is built on wxWidgets 3.2, which has no native Windows dark mode, so
FileZilla cannot go dark on its own. This project ships a small add-on that
teaches it how, plus a one-click patcher that installs the add-on into your
existing FileZilla installation.

> **Not affiliated with the FileZilla project or Tim Kosse.** This is an
> independent, unofficial modification. "FileZilla" is a trademark of its
> respective owner. No FileZilla source code, binaries, or logos are
> distributed in this repository.

## What you get

- A **single `.exe`** — no installer, nothing else to download.
- It **finds your installed FileZilla** automatically (registry + default
  locations), with a **Browse…** button for portable copies.
- It **checks your FileZilla version** against a list of tested versions and
  **warns you clearly** if yours is untested (you can still choose to proceed).
- It **adds a "Dark mode" item to FileZilla's View menu** (Off / On / Follow
  Windows). Your choice is saved; switching may require a FileZilla restart.
- **Patch** and **Unpatch** are both one click. Unpatching removes the add-on
  and leaves FileZilla exactly as it was.
- The patcher **updates itself** from GitHub releases.

## How it works

The patcher does **not** modify `filezilla.exe`. Editing the executable would
break on every FileZilla release and invalidate its digital signature.

Instead, the patcher installs a small companion library into the FileZilla
program folder. When FileZilla starts, the add-on applies Windows' dark theme
to the application's windows and controls and supplies dark colors where
FileZilla asks the system for them. To remove the patch, the add-on file is
deleted — nothing about FileZilla itself is changed.

If anything inside the add-on fails, it does nothing rather than risk the host
application.

## Compatibility

Tested versions are tracked in [`compatibility.json`](compatibility.json). The
patcher fetches the latest copy at startup, so newly tested versions are picked
up without shipping a new patcher. Running on an untested version shows a
warning and offers **Patch anyway** or **Cancel**.

## Building from source

Requirements: a recent stable Rust toolchain (MSVC) and Visual Studio 2022
build tools.

```powershell
cargo build --release
```

The patcher is built with [GPUI](https://www.gpui.rs/), the GPU-accelerated UI
framework from the Zed editor.

## Safety notes

- The patcher needs administrator rights to write into `Program Files`, so
  Windows shows a UAC prompt at launch.
- Because an unsigned executable that writes to `Program Files` and updates
  itself looks suspicious, SmartScreen and antivirus may warn on first run.
  Releases are published from signed CI builds; see the release notes for the
  checksum of each build.

## License

[MIT](LICENSE).
