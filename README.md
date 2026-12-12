<div align="center">
  <img src="frontend/src-tauri/icons/loopmaster-logo.svg" width="132" alt="LoopMaster 图标">
  <h1>LoopMaster 音频路由</h1>
  <p>Windows 桌面端音频路由与回环监听工具</p>
  <p>
    <img alt="正式版状态" src="https://img.shields.io/badge/状态-v1.2.2-2E8B57">
    <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows&amp;logoColor=white">
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2.11-24C8DB?logo=tauri&amp;logoColor=white">
    <img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-000000?logo=rust&amp;logoColor=white">
    <img alt="React 19" src="https://img.shields.io/badge/React-19-61DAFB?logo=react&amp;logoColor=white">
    <a href="LICENSE"><img alt="CC BY-NC 4.0 License" src="https://img.shields.io/badge/许可证-CC%20BY--NC%204.0-0B7285"></a>
  </p>
</div>

LoopMaster 是一个 Windows 桌面应用，核心能力是**把任意软件进程的音频自由路由到任意输出**：以直观的三列可视化画布，把「音频来源（含指定程序的播放声）→ 输出通道 → 外部输出/监听」灵活连线，并实时显示每条连线的 L/R 电平。

## 软件简介

在 Windows 上，把某个应用的声音、麦克风或声卡输入「引到」另一个输出设备（扬声器、耳机、虚拟声卡、录音软件）并不是一件开箱即用的小事。系统自带的音量混合器只能调节音量，无法自由地把一条音源接到另一条输出链路；而专业 DAW 又过于庞杂。LoopMaster 的出发点就是：**用一张看得懂的画布，把音频「从哪里来、经过什么、到哪里去」连起来**。

- **它解决什么**：把任意音频来源路由到任意输出，尤其是**按进程路由**——可以单独捕获某一个软件的播放声（例如浏览器、游戏、音乐播放器、会议软件），而不影响系统其他声音；再把它送到扬声器、耳机、虚拟声卡（如 VB-CABLE）或录音/会议软件可拾取的输入，并在中间做回环监听。
- **它怎么工作**：底层通过 Windows WASAPI 进行音频捕获与渲染，用 Rust 实时音频引擎维护一张路由图；前端只负责把这张图画出来、把你的操作翻译成命令，并订阅引擎推送的电平与状态。所有处理都在本机完成，没有云端、不上传任何音频。
- **它不做什么**：LoopMaster 不是虚拟声卡驱动，也不创建系统级音频设备；它做的是在「已存在的设备」之间做灵活路由与回环。

## 核心功能

- **按进程路由软件声音**：可把某一个软件的播放声作为独立音频来源单独捕获——例如只取浏览器的网页音频、或只取游戏的声音，而系统其他程序、通知声不受影响。
- **自由路由**：来源、输出通道、外部输出之间可任意连线，一条来源能扇出到多个目的地，一个目的地也能汇合多条来源；路由关系完全由你在画布上决定，不受系统混音器固定链路的限制。

- **节点增益、静音与声道映射**：每条连线支持独立增益（dB）、静音以及立体声声道映射预设（`立体声` / `左→双声道` / `右→双声道` / `交换 L/R`），单声道麦克风一键变双声道输出，无需改动系统混音器。
- **硬件设备自动重绑与手动更换**：针对 USB / Thesycon 等声卡驱动在系统重启后重建 WASAPI `endpoint_id`（GUID）的问题，启动与开引擎时按 `(原始硬件名, 流向)` 严格唯一匹配自动迁移并保留全部连线参数；设备拔出或出现歧义时可在卡片内一键「重新绑定设备 / 更换设备」，无需删卡重连。
- **局域网音频互通（VBAN）**：把 LoopMaster 装在两台电脑上、打开网络功能，两机就能互传音频——把 A 机某个声卡（或 VB-CABLE）的输出经局域网实时送给 B 机，在 B 机作为音源接入画布，再路由到本地扬声器或监听设备；适合把笔记本的声卡拉到台式机、或把一台机器的麦克风远程送给另一台会议软件。底层基于自研 VBAN 协议包 + 自适应抖动缓冲 + 时钟漂移 PI 补偿；网络开启/关闭不会扰乱既有路由。
- **内嵌 Web 控制台（局域网扫码即用）**：开启网络功能后，桌面端设备页默认直接展示局域网访问二维码（支持多网卡 IP 点选切换与一键复制），手机/平板浏览器扫码打开 `http://<电脑IP>:8920` 即可触控调音，**无需安装 App、无需配对、无需安装 CA 证书**；如需限制访问，也可在设备页开启「要求配对」管理可信设备。
- **网页端无线监听（WebRTC）**：浏览器一键监听任意输出通道（总线）的混音——Opus 256 kbps 立体声、20 ms 低延迟，经 WebRTC Audio Track 传输，纯 HTTP 免证书直接可用，动态兼容不同浏览器的 Opus payload type；监听状态（连接中/监听中/网络劣化/失败）清晰可见，页面切后台回来自动恢复。

## 界面预览

路由工作区是主界面：左侧边栏切换「音频路由 / 设备 / 设置」；主画布分左列「Sources（进程/麦克风/声卡/网络节点）」、中列「Output Channels」、右列「Monitors（物理输出/网络输出）」，拖拽两侧插孔即可连线并实时显示 L/R 电平；顶部标题栏提供引擎总开关与状态，底部栏用于删除选中卡片或连线。

| 路由工作区 |
| --- |
| <img src="docs/assets/screenshots/main-screen.png" alt="LoopMaster 路由工作区" width="100%"> |


## 音频支持

LoopMaster 在 Windows 上通过 WASAPI 处理音频，目前面向常见的消费级设备与回环场景。

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 音频来源捕获 | 已支持 | 通过 WASAPI 捕获系统、指定进程/应用的播放声、麦克风或物理输入 |
| 输出通道渲染 | 已支持 | 渲染到系统输出或监听设备 |
| 逐通道 L/R 电平 | 已支持 | 每条 send 独立显示左右声道峰值 |
| 增益 / 静音 / 声道映射 | 已支持 | 连线级独立增益、静音与立体声声道映射预设（立体声 / 左→双 / 右→双 / 交换 L/R） |
| 硬件端点自动重绑 | 已支持 | 重启后声卡 GUID 变化时按唯一匹配自动迁移，卡片内支持不删连线手动重绑/更换设备 |
| 采样率/位深适配 | 已支持 | 内部统一 48 kHz / 32-bit float 立体声，边界自动完成 44.1/48 kHz 与位深/声道转换 |
| 局域网音频互通 | 已支持 | 基于 VBAN 的跨机收发（含抖动缓冲与时钟漂移补偿），需双机均开启网络功能 |
| 远程 Web 控制台 | 已支持 | 局域网扫码直连免安装调音（默认纯 HTTP 免证书、多网卡 IP 切换，可选配对模式） |
| 网页端无线监听 | 已支持 | 手机/平板/电脑浏览器纯 HTTP 经 WebRTC（Opus 立体声）实时监听任意输出通道混音 |

当前不承诺完整兼容所有厂商音频驱动、虚拟声卡私有实现或专业 ASIO 设备。

## 技术栈

| 层级 | 技术 |
| --- | --- |
| 桌面前端 | Tauri 2.11、React 19、TypeScript、Vite |
| 远程 Web 控制台 | React 19 + Vite（`frontend-remote`，由 `rust-embed` 编译期内联进 `app-service`） |
| 应用服务 | Rust 2021（`app-service`：业务服务边界 + 内嵌 Axum Web 服务器 + 自研 VBAN 协议包 + WebSocket 广播） |
| 音频核心 | Rust 2021（`audio-core`，路由图、FIFO、rubato 重采样） |
| 音频后端 | Rust 2021（`audio-windows`，WASAPI 捕获/渲染、设备重连） |
| 网络传输 | Rust 2021（`app-service/network`：VBAN UDP 收发、mDNS 服务发现、自适应抖动缓冲、时钟漂移 PI 补偿） |
| 无线监听 | Rust 2021（`app-service/web_server/monitor`：Opus 编码、webrtc-rs 推流、丢旧 FIFO） |
| 诊断工具 | Rust 2021（`diagnostics`） |
| 构建与打包 | Cargo、npm、NSIS、WiX |

React 负责界面、交互与状态展示：桌面端通过 Tauri command/event 与 `app-service` 通信，远程 Web 控制台通过 `/ws` 双向 RPC 与同一套 `StateHub` 对接；**两种前端都不直接接触 WASAPI、音频 FIFO 或实时线程**。

## 使用方式

1. 从源码构建安装包（见下文），或运行开发版。
2. 启动应用后点击「启动引擎」；首次启动需至少添加一个音频来源和一个输出目标。
3. 在三列画布中拖拽连线建立路由，使用开关、增益/静音控制节点。
4. 观察每条连线的 L/R 电平表，确认路由按预期工作。
5. **局域网音频互通（可选）**：打开左侧边栏「设备」页 → 开启「网络功能」（首次开启会自动请求一次 UAC 放行 VBAN UDP 6980、Web TCP 8920 与 WebRTC UDP 三条防火墙规则）→ 同局域网的另一台电脑也开启网络功能后，节点会自动出现在 Sources/Monitors 的「网络节点 (VBAN)」分组下。
6. **手机 / 平板扫码调音与无线监听（可选）**：开启网络功能后，直接用手机扫描「设备」页的直连二维码（多网卡时可点击「本机 IP」切换同网段地址）打开远程控制台，无需安装 App 或 CA 证书；点击顶部「监听」即可实时收听对应输出通道的混音（如需访问控制，可勾选「要求配对才能访问控制台」）。
7. 拓扑变更（增删节点/连线、重绑设备、切换声道映射）在引擎运行中会自动平滑重启生效并落盘。

音频设备可见性与稳定性受 Windows 版本、厂商驱动、设备拔插与独占模式影响。

## 从源码构建

当前构建在 Windows 环境验证。需要准备：

- Windows 10 / 11（x64）；
- Rust stable 工具链（建议 [rustup](https://rustup.rs/)）；
- Node.js 18+（含 npm）；
- C++ 生成工具（Windows SDK），Rust 与 Tauri 编译所需；
- WebView2 运行时（安装包默认在线引导安装，需联网）。

### 开发模式

```powershell
cd frontend
npm install
npm run tauri dev      # 编译 Rust + 热重载前端，打开开发窗口
```

### 构建安装包

> **干净检出必须先构建远程前端**：`app-service` 通过 `rust-embed` 在**编译期**内联 `frontend-remote/dist`，该目录不进 Git；若不先构建，构建脚本会生成一个占位页（能编译通过，但分发包里的 Web 控制台是空的）。

```powershell
node scripts/build-remote.mjs   # 1) 安装依赖并构建 frontend-remote/dist
```

安装包统一输出到仓库根目录的 `dist-installer/`（该目录已在 `.gitignore` 中被忽略）。

```powershell
cd frontend
npm run build:installer   # 2) tauri build（含桌面前端构建）+ 拷贝安装包
```

产物：

```text
dist-installer/
├── LoopMaster_1.2.2_x64-setup.exe    # NSIS 安装程序（推荐分发）
└── LoopMaster_1.2.2_x64_zh-CN.msi    # MSI 安装包
```

仅构建应用二进制（不含安装器）：

```powershell
npx tauri build --no-bundle
```

构建产物（含 `target/`、`node_modules/`、`dist/`、`dist-installer/`）均不写入仓库。

## 项目结构

```text
LoopMaster/
├─ audio-core/       # 路由图模型与音频核心算法
├─ audio-windows/    # Windows WASAPI 后端
├─ app-service/      # 业务服务边界（前端唯一 Rust 依赖）
│  ├─ network/       # VBAN 收发、mDNS 发现、抖动缓冲与时钟漂移补偿
│  ├─ rebind.rs      # 硬件音频端点安全自动重绑（应对驱动重启 GUID 变化）
│  ├─ state.rs       # StateHub：权威状态单一事实源（revision 驱动投影）
│  └─ web_server/    # 内嵌 Web 控制台（Axum、/ws、WebRTC 无线监听、配对鉴权）
├─ diagnostics/      # 诊断工具
├─ frontend/         # Tauri 2 + React 桌面前端工程
│  ├─ src/           # React 源码（api/types/lib/useLoopMaster/components）
│  ├─ src-tauri/     # Tauri 配置与模块化 Rust 适配层（dto/firewall/network/background/tray）
│  └─ scripts/       # 构建辅助脚本（如安装包拷贝）
├─ frontend-remote/  # 远程 Web 控制台（React + Vite，移动端触控调音台）
│  ├─ src/           # App.tsx（音源/输出通道视图）、Fader/Meter、协议层
│  └─ public/        # logo、PWA manifest、Service Worker
├─ scripts/          # 构建脚本（build-remote：远程前端构建入口）
├─ docs/             # 文档资源（如 README 截图）
├─ LICENSE           # CC BY-NC 4.0
└─ README.md
```

## 产品边界

LoopMaster 专注于可视化音频路由与回环监听，**不包含**以下概念：虚拟声卡创建、Pass-Thru 透传、新建虚拟设备等系统级音频设备管理能力。Output Channel 是独立的产品概念，不宣称为系统音频设备。

## 隐私与安全

- 应用所有音频处理均在本地完成，不连接任何云端服务，不上传音频数据。
- 不收集账号、遥测或用户内容；日志仅用于本地诊断。
- 公开 Issue 或诊断包前，请确认其中不含敏感路径或设备信息。

## 参与开发

欢迎提交问题反馈和代码贡献。开始前请阅读 [贡献指南](CONTRIBUTING.md)。

请勿提交真实音频、账号凭据、运行日志、构建产物或签名文件。

## 许可证

本项目采用 [知识共享署名-非商业性使用 4.0 国际许可协议（CC BY-NC 4.0）](LICENSE)。任何人在遵守协议条款（**非商业性使用**、**署名**）的前提下，可复制、再分发和创作演绎作品；**不得用于任何商业目的**。第三方依赖仍受各自许可证约束。
