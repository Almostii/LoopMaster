<div align="center">
  <img src="frontend/src-tauri/icons/loopmaster-logo.svg" width="120" alt="LoopMaster logo">
  <h1>LoopMaster</h1>
  <p>Visual audio routing, per-node FX, and loopback monitoring for Windows</p>
  <p>
    <img alt="Release" src="https://img.shields.io/badge/version-v1.3.1-2E8B57">
    <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows&amp;logoColor=white">
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2.11-24C8DB?logo=tauri&amp;logoColor=white">
    <img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-000000?logo=rust&amp;logoColor=white">
    <img alt="React 19" src="https://img.shields.io/badge/React-19-61DAFB?logo=react&amp;logoColor=white">
    <a href="LICENSE"><img alt="CC BY-NC 4.0 License" src="https://img.shields.io/badge/license-CC%20BY--NC%204.0-0B7285"></a>
  </p>
  <p>
    <a href="README.md">简体中文</a> · <strong>English</strong> · <a href="README.ja.md">日本語</a>
  </p>
</div>

LoopMaster gives you a clean visual canvas to route audio from individual Windows apps, microphones, or audio interfaces to any output device with real-time L/R metering and per-node FX. All processing stays local, with built-in VBAN LAN audio transport and a browser-based remote console for touch mixing and wireless monitoring.

## Screenshots

### Desktop Routing Workspace

A three-column visual canvas (Sources → Output Channels → Monitors) with drag-and-drop patching, one-click scene presets, and master engine control.

<img src="docs/assets/screenshots/main-screen.png" alt="LoopMaster desktop routing workspace (light mode)" width="100%">

### Remote Web Console

Scan a QR code on your LAN for responsive desktop/mobile faders, live metering, light/dark themes, and low-latency wireless monitoring.

<img src="docs/assets/screenshots/remote-console.png" alt="LoopMaster remote Web console (light mode)" width="100%">

## Key Features

- **Per-app audio capture**: Capture individual apps (games, browsers, music players, meeting tools) as well as microphones and audio interfaces without altering the rest of your system audio.
- **Visual drag-and-drop routing**: Patch freely across Sources → Output Channels → Monitors with 1-to-many fan-out, many-to-1 mixing, and real-time L/R meters.
- **Independent gain & channel mapping**: Every route supports its own gain (dB), mute toggle, and channel map (`Stereo`, `L → Both`, `R → Both`, `Swap L/R`).
- **Per-node FX chain**: Add zero-latency `Parametric EQ` (with optional `HPF`), `Noise Gate`, and `Compressor & Limiter`, plus opt-in `AI Denoise (RNNoise, +10 ms)`, independently on any Source, Output Channel, or Monitor. Includes live `Pre/Post` spectrum, waveform comparison, `GR` dynamics meters, quick templates, and glitch-free hot reload.
- **Scene presets**: Save complete routing, gain, and FX layouts (e.g. gaming, streaming, meetings) and switch from the canvas header with live desktop/web sync.
- **LAN audio via VBAN**: Stream audio between two PCs on the same LAN and bring a remote mic or system mix straight into your routing canvas.
- **Remote Web console & wireless monitoring**: Open the embedded Web console from any phone, tablet, or browser via QR code for touch faders, preset switching, and WebRTC output monitoring (no app install; pure HTTP with no certificate setup by default, optional pairing lock).
- **Multilingual UI**: `简体中文`, `English`, and `日本語` across the desktop app, system tray menu, and remote Web console, following system or browser language by default.

## Quick Start

1. Launch LoopMaster and add your audio sources, output channels, and output/monitor devices across the three columns.
2. Drag jacks to wire connections, toggle the engine switch in the title bar, and adjust gain, mute, or channel map per route.
3. **Per-node FX (optional)**: Click `FX` on any card header to open `Denoise › EQ › Compressor` or apply a quick template—changes hot-reload live without restarting the engine.
4. **Scene presets**: Save and switch setups from the top preset bar or the Presets view. When 2 or more presets exist, the remote Web console displays a preset switcher automatically.
5. **LAN & Remote Console (optional)**: Enable Networking in Devices (with an automatic firewall prompt) to share audio over VBAN or scan the QR code to open the remote console.

## Requirements & Notes

- **OS & audio**: Windows 10 / 11 (x64), built on WASAPI. Internal mixing runs at `48 kHz / 32-bit float` stereo with automatic adaptation for `44.1 / 48 kHz` devices.
- **Scope**: Routes audio between existing physical devices and virtual cables (such as VB-CABLE). LoopMaster **does not install a system-level virtual audio driver**, and full compatibility with professional ASIO drivers is not guaranteed.
- **Local privacy**: All audio processing and LAN streaming run strictly locally—no cloud service, no telemetry, and no audio uploads.

## Build from Source

Stack: `Tauri 2 · React 19 · TypeScript · Rust (WASAPI / Axum / VBAN / WebRTC)`

Prerequisites: `Windows 10/11 x64`, `Rust stable`, `Node.js 18+`, `Windows SDK (C++ Build Tools)`, and `WebView2`.

```powershell
# Development mode
cd frontend
npm install
npm run tauri dev
```

```powershell
# Build installers (clean checkouts must build the remote console first)
node scripts/build-remote.mjs
cd frontend
npm run build:installer
```

Installers are written to `dist-installer/` at the repository root:

- `LoopMaster_1.3.1_x64-setup.exe` (NSIS, recommended)
- `LoopMaster_1.3.1_x64_zh-CN.msi` (MSI)

<details>
<summary>Project structure</summary>

```text
LoopMaster/
├─ audio-core/       # Route graph model, mixer core, and per-node FX DSP
├─ audio-windows/    # Windows WASAPI capture & render backend
├─ app-service/      # Application service (state, VBAN, embedded Web & WebRTC)
├─ diagnostics/      # Audio diagnostics utility
├─ frontend/         # Tauri 2 + React desktop app
├─ frontend-remote/  # Remote Web console (React + Vite)
├─ scripts/          # Remote frontend build script
└─ docs/             # Public assets such as README screenshots
```

</details>

## Contributing & License

- Issues and pull requests are welcome—please read [CONTRIBUTING.md](CONTRIBUTING.md) first. Do not commit real audio recordings, credentials, logs, or build artifacts.
- Licensed under [CC BY-NC 4.0](LICENSE): you may share and adapt with attribution for **non-commercial purposes only**.
