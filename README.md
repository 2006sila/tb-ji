# TB 姬桌宠（Tauri 版）

Windows 10/11 本地桌面宠物，使用 Tauri 2、Rust 和 WebView2 构建。

## 环境要求

- Windows 10/11
- Rust stable 和 Visual Studio C++ Build Tools
- Node.js 24
- WebView2 Runtime

## 开发与构建

```powershell
npm ci
npm run dev
```

构建 Windows release：

```powershell
npm run build
```

运行测试：

```powershell
npm test
cd src-tauri
cargo test
```

`npm run prepare-assets` 根据 `assets/tb-ji-source.png` 生成透明角色图 `assets/tb-ji.png`。桌宠默认使用仓库内的透明待机视频 `src/assets/motion/idle.webm`，首帧就绪前显示 `src/assets/tb-ji-idle.webp`。

## 功能

- 左键互动和拖拽移动
- 右键菜单、设置窗口和托盘菜单
- 鼠标跟随、点击穿透、边缘吸附和自动窥视
- 透明 WebM 待机、对话气泡、专注计时和待机状态
- 将拖入的文件/文件夹移入 Windows 回收站（带确认）
- 自定义头像、气泡背景、字体和多项行为设置

## 项目结构

- `src/renderer/`：桌宠主界面
- `src/settings/`：设置窗口
- `src/speech/`：语音气泡窗口
- `src/shared/`：共享设置和布局逻辑
- `src-tauri/src/`：Rust/Tauri 后端
- `src-tauri/tauri.conf.json`：Tauri 窗口和构建配置
- `assets/`：源角色图片和构建输入资源
- `test/`：Node 测试

本仓库只包含 Tauri 实现，不包含 Electron 入口或 Electron 打包配置。

## 许可证

MIT
