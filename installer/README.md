# MeshPool Windows Setup Wizard (`MeshPool-Setup.exe`)

A **single double-clickable `.exe` installer** (like a printer/device driver setup wizard: **Welcome → License → Setup Mode → Install Location → Ready → Installing → Finish**) with **zero prerequisites** (no Node.js, Python, or Admin password required!).

## What It Installs
- `mesh-agent.exe` — Node daemon + local OpenAI `/v1` API (`http://localhost:8080/v1`)
- `mesh-coordinator.exe` — Control plane + E2EE WSS relay (started automatically in Owner mode)
- `MeshPool-Launcher.exe` — System Tray app + built-in static web server (`http://localhost:5173` & `/worker.html` for phones!)
- `web/` — Built React Dashboard UI + zero-install phone/browser worker
- `docs/MANUAL.md` & `docs/lab-admin-guide.md`
- `config.json`, Desktop/Start Menu shortcuts, and `Uninstall-MeshPool.cmd`

## Build It
```powershell
cd F:\Meshpool
cargo build --release --bins
powershell -ExecutionPolicy Bypass -File .\installer\build-installer.ps1
```
Output: **`F:\Meshpool\dist-installer\MeshPool-Setup.exe`**

## Automated / Lab Deployment (Silent Flags)
```powershell
# Silent install as Lab Node (Lab Admin Mode: 21:00-07:00, idle/AC only)
.\MeshPool-Setup.exe /S /D="C:\Program Files\MeshPool" /ROLE=lab /COORD=https://mesh.example.edu /POOL=cs-pool /ZONE=lab-cs1

# Clean silent uninstall
.\MeshPool-Setup.exe /UNINSTALL /D="C:\Program Files\MeshPool"
```
