# PhotoNest

本地、只读照片库和 iPhone USB 备份工具，目标平台为 macOS 与 Windows。

## 当前版本

这是第一版技术原型。

- Tauri 2 桌面应用，支持菜单栏或系统托盘运行
- macOS ImageCaptureCore 只读 USB 适配器
- Windows Portable Devices 只读 WPD 适配器
- 从普通文件夹导入，便于先验证备份引擎
- 按年月保存原始文件名
- 临时文件写入、回读 SHA-256 校验、断线后重试
- SQLite 索引、备份历史和全库完整性检查
- 照片时间线、视频预览、原始文件导出
- 设备确认后，PhotoNest 运行期间接入 USB 自动备份

## 本地开发

需要 Node.js 24 和 Rust stable。macOS 需要 Xcode Command Line Tools。Windows 需要 MSVC C++ 构建工具、Windows SDK 和 WebView2。

```bash
npm ci
npm run build
npm run desktop
```

检查 Rust 并运行临时目录测试

```bash
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```

制作 macOS 调试包

```bash
npm run tauri build -- --debug --bundles app
open src-tauri/target/debug/bundle/macos/PhotoNest.app
```

## 第一次使用

1. 打开 PhotoNest，建议先按 [安全验证说明](docs/TESTING.md) 使用临时样本。
2. 选择电脑或移动硬盘上的空目录作为照片库。
3. 在手机的照片传输设置中选择保留原片。
4. 确认目标卷可用空间，再连接并解锁 iPhone。
5. 在首页确认设备并开始备份。

照片库默认是普通文件夹，不加密。原始文件直接保留在年月目录中，索引和校验信息位于 `.photonest`。

## 当前限制

- 尚未完成 iPhone 真机传输验证。
- Windows 适配器已经通过 `x86_64-pc-windows-msvc` 交叉编译检查，尚未在 Windows 真机运行。GitHub Actions 会在 Windows Runner 上构建 NSIS 安装包，并上传为 workflow artifact。
- Live Photo 图片和视频目前作为独立文件保存和浏览，尚未完成配对播放。编辑成品、编辑描述、隐藏相簿和原片传输设置需要用测试样本逐项验收。
- 预览依赖系统 WebView 解码能力，部分 HEIC、RAW 与 HEVC 可能只能导出。
- 增量检查使用来源标识、时间和大小，完整内容校验需主动运行。日期缺失的文件夹样本归入 Unknown。未实现独立清单重建、字节级续传或系统通知。
- 照片库只读指的是 PhotoNest 的界面不会删除或改写归档文件。用户仍可通过系统文件管理器修改目录。
- Wi-Fi、手机空间清理、云端服务、跨电脑同步和整机恢复不在当前版本。

开发过程请使用 [`docs/PRD.md`](docs/PRD.md) 和 [`docs/Acceptance.md`](docs/Acceptance.md)。
