# OpenStudio Windows installer (NSIS)

A standard **NSIS Modern UI 2** setup wizard — the same look and steps as regular Windows apps:

1. **Welcome**
2. **License agreement** (Open Studio License 1.1)
3. **Components** (required app files + optional Desktop shortcut)
4. **Install location** (default `%LOCALAPPDATA%\Programs\OpenStudio`, no admin rights needed)
5. **Start Menu folder**
6. **Installing** (progress bar)
7. **Finish** — *Launch OpenStudio* checkbox

The output is **`openstudio_installer.exe`** (built into `dist/`). The same binary is installed as
`uninstall.exe`: it asks whether to **keep downloaded models, runtime and settings** (default) or
remove everything, and unregisters the app from Windows *Apps & Features*.

- Upgrades / reinstalls keep `models\`, `runtimes\` and `data\`.
- The app's own **Update** button runs `openstudio_installer.exe /S /D=<app folder>` (silent):
  the wizard waits for OpenStudio to close, updates the files in place and relaunches the app.
- While the app is open, a manual install shows the classic *"OpenStudio is currently running —
  close it and click OK"* prompt.

## Build

Prerequisite: NSIS 3 (`winget install NSIS.NSIS` or `choco install nsis`; CI runners install it with
Chocolatey when missing).

```powershell
# from the repo root
cd windows\studio; cargo build --release --bin OpenStudio
Copy-Item target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe -Force
cd ..\..
.\windows\installer\build.ps1 -Version 1.9.0
# -> dist\openstudio_installer.exe
```

or directly:

```powershell
makensis.exe /DVERSION=1.9.0 /DVI_VERSION=1.9.0.0 `
  /DAPP_EXE=C:\path\to\dist\OpenStudio.exe /DOUT_FILE=C:\path\to\dist\openstudio_installer.exe `
  windows\installer\openstudio_installer.nsi
```

Files:

| File | Purpose |
|---|---|
| `openstudio_installer.nsi` | NSIS script (pages, files, shortcuts, registry, uninstaller) |
| `build.ps1` | Build helper used locally and by GitHub Actions |

The installer bundles only `OpenStudio.exe` (~17 MB) and `sana_sprint_server.py`; AI runtime and
models are downloaded later from the app's **Runtimes & Models** screen.
