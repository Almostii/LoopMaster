<div align="center">
  <img src="frontend/src-tauri/icons/loopmaster-logo.svg" width="120" alt="LoopMaster ロゴ">
  <h1>LoopMaster</h1>
  <p>Windows 向けビジュアルオーディオルーティング &amp; ループバックモニターツール</p>
  <p>
    <img alt="リリース" src="https://img.shields.io/badge/バージョン-v1.3.1-2E8B57">
    <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows&amp;logoColor=white">
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2.11-24C8DB?logo=tauri&amp;logoColor=white">
    <img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-000000?logo=rust&amp;logoColor=white">
    <img alt="React 19" src="https://img.shields.io/badge/React-19-61DAFB?logo=react&amp;logoColor=white">
    <a href="LICENSE"><img alt="CC BY-NC 4.0 License" src="https://img.shields.io/badge/ライセンス-CC%20BY--NC%204.0-0B7285"></a>
  </p>
  <p>
    <a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <strong>日本語</strong>
  </p>
</div>

LoopMaster は、任意のアプリ・マイク・オーディオインターフェースの音声を直感的なキャンバス上で指定の出力先へルーティングし、各接続の L/R レベルとノード FX 状態をリアルタイムで確認できる Windows デスクトップツールです。すべての処理はローカルで完結し、LAN 内の PC 間伝送（VBAN）やスマホ・ブラウザからのリモート操作とワイヤレスモニターにも対応しています。

## スクリーンショット

### デスクトップ・ルーティング画面

ソース → 出力チャンネル → 出力/モニターの 3 列キャンバスでドラッグ配線でき、上部からシーンプリセットの切り替えとエンジンの起動・停止を行えます。

<img src="docs/assets/screenshots/main-screen.png" alt="LoopMaster デスクトップ画面（ライトモード）" width="100%">

### リモート Web コンソール

同じ LAN 内で QR コードを読み取るだけで、PC・スマホ両対応のフェーダー操作、リアルタイムレベル表示、ライト/ダーク切替、ワイヤレスモニターを利用できます。

<img src="docs/assets/screenshots/remote-console.png" alt="LoopMaster リモート Web コンソール（ライトモード）" width="100%">

## 主な機能

- **アプリ別の音声キャプチャ**：ゲーム、ブラウザ、音楽、通話アプリやマイク・オーディオインターフェースの音声を個別に抽出し、他のシステム音声に影響を与えません。
- **ビジュアルなドラッグ配線**：「ソース → 出力チャンネル → 出力/モニター」の 3 列キャンバスで自由に配線でき、1 対多の分岐や多対 1 のミックス、L/R レベル表示に対応します。
- **独立ゲイン &amp; チャンネルマップ**：接続ごとにゲイン（dB）、ミュート、チャンネルマップ（ステレオ / L→両方 / R→両方 / L/R 入替）を設定できます。
- **ノード内蔵 FX チェーン**：任意のソース、出力チャンネル、出力/モニターにゼロ遅延の `Parametric EQ`（任意で `HPF`）、`Noise Gate`、`Compressor & Limiter` と、必要なときだけ有効化できる `AI Denoise (RNNoise, +10 ms)` を個別搭載。リアルタイムの `Pre/Post` スペクトラム、波形比較、`GR` メーター、テンプレート、エンジン再起動なしのホットリロードに対応します。
- **シーンプリセット**：日常・ゲーム・配信・会議などの配線・ゲイン・FX を複数保存し、キャンバス上部からワンクリックで切替（デスクトップと Web 間で同期）。
- **LAN オーディオ伝送（VBAN）**：同一 LAN 内の PC 同士で音声を双方向伝送し、別 PC のマイクやシステム音声を自分のルーティングに取り込めます。
- **リモート Web コンソール &amp; ワイヤレスモニター**：スマホ・タブレット・PC ブラウザから QR コードで接続し、タッチフェーダー、プリセット切替、WebRTC 低遅延モニターを利用可能（アプリ不要・既定で HTTP 証明書不要、任意でペアリング有効化）。
- **多言語 UI**：デスクトップ画面、タスクトレイメニュー、リモート Web コンソールすべてで `简体中文`・`English`・`日本語` に対応（既定ではシステム/ブラウザ言語に自動追従）。

## クイックスタート

1. LoopMaster を起動し、3 列キャンバスにオーディオソース、出力チャンネル、出力/モニターデバイスを追加します。
2. ジャックをドラッグして接続し、上部のエンジンスイッチをオンにして、L/R レベルを確認しながらゲイン・ミュート・チャンネルマップを調整します。
3. **ノード FX（任意）**：各カード右上の `FX` ボタンから `Denoise › EQ › Compressor` を開き、パラメータ調整やテンプレート適用を行います。動作中の変更は即座に反映されます。
4. **シーンプリセット**：上部のプリセットバーまたは「プリセット」ページで保存・切替できます。プリセットが 2 つ以上あると Web コンソールにも切替ボタンが表示されます。
5. **LAN・リモートコンソール（任意）**：「デバイス」ページでネットワーク機能を有効にすると（初回はファイアウォール許可を案内）、VBAN による PC 間伝送や QR コード経由のリモート操作が使えます。

## 動作環境と注意事項

- **OS・オーディオ**：Windows 10 / 11（x64）、WASAPI ベース。内部処理は `48 kHz / 32-bit float` ステレオで、一般的な `44.1 / 48 kHz` デバイスに自動適応します。
- **製品の境界**：既存の物理デバイスまたは仮想ケーブル（VB-CABLE など）間のルーティング専用であり、**システムレベルの仮想オーディオドライバは作成しません**。プロ向け ASIO デバイスとの完全互換は保証していません。
- **ローカルプライバシー**：音声処理と LAN 通信はすべてローカルで完結し、クラウド送信やテレメトリ収集は行いません。

## ソースからビルド

技術構成：`Tauri 2 · React 19 · TypeScript · Rust (WASAPI / Axum / VBAN / WebRTC)`

必要環境：`Windows 10/11 x64`、`Rust stable`、`Node.js 18+`、`Windows SDK (C++ ビルドツール)`、`WebView2`。

```powershell
# 開発モード
cd frontend
npm install
npm run tauri dev
```

```powershell
# インストーラ作成（初回クローン時はリモート Web コンソールを先にビルド）
node scripts/build-remote.mjs
cd frontend
npm run build:installer
```

インストーラはルート直下の `dist-installer/` に出力されます：

- `LoopMaster_1.3.1_x64-setup.exe`（NSIS、配布推奨）
- `LoopMaster_1.3.1_x64_zh-CN.msi`（MSI）

<details>
<summary>ディレクトリ構成</summary>

```text
LoopMaster/
├─ audio-core/       # ルーティンググラフ、ミキサー、ノード FX DSP コア
├─ audio-windows/    # Windows WASAPI キャプチャ / レンダリング層
├─ app-service/      # アプリサービス層（状態管理、VBAN、組込 Web / WebRTC）
├─ diagnostics/      # オーディオ診断ツール
├─ frontend/         # Tauri 2 + React デスクトップアプリ
├─ frontend-remote/  # リモート Web コンソール（React + Vite）
├─ scripts/          # リモートフロントエンド用ビルドスクリプト
└─ docs/             # README 用スクリーンショット等の公開素材
```

</details>

## コントリビュート・ライセンス

- 不具合報告やプルリクエストは歓迎します。事前に [CONTRIBUTING.md](CONTRIBUTING.md) をご確認ください（実音声、認証情報、ログ、ビルド成果物のコミットはご遠慮ください）。
- 本プロジェクトは [CC BY-NC 4.0](LICENSE) の下で公開されています。クレジット表記を条件に**非商用目的に限り**複製・配布・改変が可能です。
