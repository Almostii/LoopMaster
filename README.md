<div align="center">
  <img src="frontend/src-tauri/icons/loopmaster-logo.svg" width="120" alt="LoopMaster 图标">
  <h1>LoopMaster</h1>
  <p>Windows 桌面端可视化音频路由与回环监听工具</p>
  <p>
    <img alt="正式版状态" src="https://img.shields.io/badge/状态-v1.3.2-2E8B57">
    <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows&amp;logoColor=white">
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2.11-24C8DB?logo=tauri&amp;logoColor=white">
    <img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-000000?logo=rust&amp;logoColor=white">
    <img alt="React 19" src="https://img.shields.io/badge/React-19-61DAFB?logo=react&amp;logoColor=white">
    <a href="LICENSE"><img alt="CC BY-NC 4.0 License" src="https://img.shields.io/badge/许可证-CC%20BY--NC%204.0-0B7285"></a>
  </p>
  <p>
    <strong>简体中文</strong> · <a href="README.en.md">English</a> · <a href="README.ja.md">日本語</a>
  </p>
</div>

LoopMaster 让你在一张直观的画布上，把任意软件进程、麦克风或声卡的音频自由路由到指定输出设备，并实时查看每条连线的 L/R 电平与节点 FX 状态。所有处理都在本机完成，同时支持局域网跨机传声与手机/浏览器远程调音监听。

## 界面预览

### 桌面端路由工作区

三列可视化画布（音源 → 输出通道 → 输出/监听设备），拖拽插孔即可连线，顶部可一键切换场景预设与启停引擎。

<img src="docs/assets/screenshots/main-screen.png" alt="LoopMaster 桌面端路由工作区（亮色模式）" width="100%">

### 远程 Web 控制台

局域网扫码直连，支持桌面与移动端自适应布局、实时电平显示、亮/暗主题切换与无线监听。

<img src="docs/assets/screenshots/remote-console.png" alt="LoopMaster 远程 Web 控制台（亮色模式）" width="100%">

## 核心功能

- **按软件独立捕获**：单独提取指定应用（游戏、浏览器、音乐、会议等）以及麦克风/声卡的音频，不影响系统其他声音。
- **可视化自由连线**：在「音源 → 输出通道 → 输出/监听设备」三列画布上自由拖拽连线，支持一对多扇出与多对一混音，实时查看 L/R 电平。
- **独立调音与声道映射**：每条连线支持独立增益（dB）、静音与声道映射（立体声 / 左→双声道 / 右→双声道 / 交换 L/R）。
- **节点内置 FX 效果链**：任意音源、输出通道或输出/监听设备均可独立挂载零延迟 `Parametric EQ`（含可选 `HPF`）、`Noise Gate`、`Compressor & Limiter`，以及按需开启的 `AI Denoise (RNNoise, +10 ms)`；提供实时 `Pre/Post` 频谱、波形对比与 `GR` 动态表头，支持快捷模板与运行中无爆音热更新。
- **多场景预设**：保存多套路由、增益与 FX 方案（如日常、游戏、会议），画布顶部一键切换，桌面端与网页端实时同步。
- **局域网跨机传声（VBAN）**：局域网内两台电脑互传音频流，把一台电脑的麦克风或系统声接入另一台电脑的路由画布。
- **网页远程调音与无线监听**：手机/平板/电脑浏览器扫码打开内置 Web 控制台，支持触控调音、切换预设与低延迟无线监听输出通道（免装 App、默认纯 HTTP 免证书，按需开启配对控制）。
- **多语言界面**：桌面端、系统托盘菜单与远程 Web 控制台均支持 `简体中文`、`English`、`日本語`，默认跟随系统或浏览器语言。

## 快速上手

1. 启动 LoopMaster，在三列画布中分别添加音频来源、输出通道与目标输出/监听设备。
2. 拖拽插孔完成连线，打开顶部引擎开关，即可查看 L/R 电平并调节各连线的增益、静音与声道映射。
3. **节点 FX 调音（可选）**：点击任意卡片顶部的 `FX` 按钮，在 `Denoise › EQ › Compressor` 工作台调整参数或套用模板，运行中改动即时生效、无需重启引擎。
4. **多场景预设**：通过画布顶部预设条或侧边栏「预设」页保存和切换不同路由方案；预设数量 ≥ 2 时，网页端会自动显示切换入口。
5. **局域网与远程控制台（可选）**：在侧边栏「设备」页开启「网络功能」（首次开启会提示放行防火墙），即可与同局域网电脑通过 VBAN 互通音频，或用手机扫码打开远程控制台。

## 系统要求与说明

- **系统与音频**：Windows 10 / 11（x64），基于 WASAPI；内部统一 `48 kHz / 32-bit float` 立体声，自动适配常见 `44.1 / 48 kHz` 设备。
- **产品边界**：仅在已有物理设备或虚拟声卡（如 VB-CABLE）之间做音频路由，**不创建系统级虚拟声卡驱动**；暂不承诺完整兼容专业 ASIO 设备。
- **本地隐私**：所有音频处理与局域网传输均在本地完成，不联网、不收集遥测、不上传任何音频数据。

## 从源码构建

技术栈：`Tauri 2 · React 19 · TypeScript · Rust (WASAPI / Axum / VBAN / WebRTC)`

环境要求：`Windows 10/11 x64`、`Rust stable`、`Node.js 18+`、`Windows SDK (C++ 生成工具)`、`WebView2`。

```powershell
# 开发模式
cd frontend
npm install
npm run tauri dev
```

```powershell
# 构建安装包（干净检出需先构建远程控制台前端）
node scripts/build-remote.mjs
cd frontend
npm run build:installer
```

安装包输出至根目录 `dist-installer/`：

- `LoopMaster_1.3.2_x64-setup.exe`（NSIS，推荐分发）
- `LoopMaster_1.3.2_x64_zh-CN.msi`（MSI）

<details>
<summary>项目目录结构</summary>

```text
LoopMaster/
├─ audio-core/       # 路由图模型、混音算法与节点 FX DSP 核心
├─ audio-windows/    # Windows WASAPI 捕获与渲染后端
├─ app-service/      # 应用服务层（状态、VBAN 网络、内嵌 Web 与无线监听）
├─ diagnostics/      # 音频诊断工具
├─ frontend/         # Tauri 2 + React 桌面端工程
├─ frontend-remote/  # 远程 Web 控制台（React + Vite）
├─ scripts/          # 远程前端构建脚本
└─ docs/             # README 预览截图等公开资源
```

</details>

## 参与开发与许可证

- 欢迎反馈问题或提交贡献，请先阅读 [贡献指南](CONTRIBUTING.md)。请勿提交真实音频、凭据、日志或构建产物。
- 本项目采用 [CC BY-NC 4.0](LICENSE) 许可协议：署名且非商业性使用下可自由复制、分发与演绎，**不得用于商业目的**。
