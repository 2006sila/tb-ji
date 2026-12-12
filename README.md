# TB 姬桌宠（Windows 原生版）

Windows 10/11 x64 的本地桌面宠物。0.5 起使用 Rust 和 Win32 原生窗口，角色、气泡、托盘与设置窗不再依赖 WebView2；透明 VP9 Alpha WebM 由进程内 FFmpeg（`libvpx-vp9`）解码。

> 本版在**单屏 150% DPI** 的 Windows 实机上验收。干净 Windows 环境、真实注销后重新登录仍未验证，详见[验证范围](#验证范围)。

## 下载与首次运行

- 发布页：<https://github.com/2006sila/tb-ji/releases/tag/0.5.6>
- Windows x64 便携包：<https://github.com/2006sila/tb-ji/releases/download/0.5.6/TB-Ji-Pet-Windows-x64-0.5.6.zip>

完整解压 ZIP，双击 `TB-Ji-Pet.exe`。不要把 EXE 单独移出目录：程序从 EXE 旁的 `assets\motion` 读取动作清单，并从同目录加载 FFmpeg DLL。

首次运行使用独立试用配置 `%APPDATA%\com.tbji.desktop-pet.native\settings.json`，不读取或修改旧版配置，也不创建登录启动项。删除该目录即可回到初始状态。

官方包未做代码签名，SmartScreen 可能提示「未知发布者」。可先用包内 `SHA256SUMS.txt` 核对文件，或按[从源码构建](#从源码构建)自行编译。

### 便携包内容

```text
TB-Ji-Pet.exe
avcodec-62.dll
avformat-62.dll
avutil-60.dll
swscale-9.dll
assets\motion\actions.json
assets\motion\idle.webm
assets\motion\idle.png
assets\motion\wave.webm
assets\motion\eat_in.webm
assets\motion\eat.webm
assets\motion\eat_out.webm
assets\motion\stretch.webm
assets\motion\look_around.webm
assets\motion\curtsy.webm
assets\motion\sleep_in.webm
assets\motion\sleep_loop.webm
assets\motion\sleep_out.webm
使用说明.md
LICENSE
SHA256SUMS.txt
ffmpeg\                     FFmpeg/libvpx/zlib 许可、源码和构建记录
```

DLL 与 `assets` 必须和 EXE 保持相对位置。`idle.webm` 缺失时用同目录 `idle.png` 显示静态待机；动作清单缺失时会报告路径并以错误退出。

## 功能

### 角色与桌面

- 左键点按触发按压反馈，拖动移动角色。可选 Q 弹、不倒翁、组合或关闭动画，支持长按压扁、随机模式和随机次数。手动次数可设为 1–20 次。
- 角色和托盘右键菜单的「全部动作」可以点播已启用的动作。收藏的动作排在「常用动作」，最多显示四个。没有收藏时，常用区默认显示挥手、吃饭和眨眼微笑。镜像、巡游、贴底和贴边等开关在「桌宠选项」。整窗鼠标穿透同时作用于角色和独立气泡，可从托盘主菜单关闭。
- 自动贴边半隐藏：吸附到工作区边缘后鼠标移开即收起，露出宽度和唤回距离以物理像素计；鼠标碰到露出部分或靠近边缘会唤回。
- 鼠标跟随、看向/躲避/轻微移动三种靠近反应、松手吸附和回贴原边。拖拽落位后解除贴底并保存位置和吸附边，重开应用或播放不同尺寸的动作时仍保持同一条吸附边。
- 自主巡游支持预设、自定义档位和旧版档位；发呆、睡眠、专注提示和拖入回收期间按规则暂停。
- 逗猫棒模式、空闲发呆、睡眠贴边和系统输入唤醒；直接点角色也能唤醒。
- 重复启动会唤出已有角色，并把已打开的设置窗带到前台。Explorer 重建任务栏后托盘图标会自动恢复。
- 右键菜单的「桌宠选项」可开关「静默模式」。静默临时收起角色和气泡，退出静默后恢复原来的可见状态，专注计时继续。
- 「系统」页可为显示或隐藏、解除鼠标穿透、找回角色、开始或暂停专注各指定一个 Ctrl+Alt+F1–F11 组合，也可单独停用。默认依次为 F8、F9、F10、F11。「找回角色」同时可从托盘使用，会把角色移回当前工作区并保留贴底设置。

### 气泡、台词与专注

- 透明待机动画、跟随角色的对话框、点击台词和 1–120 分钟随机自言自语；隐藏和睡眠期间暂停随机台词。
- 气泡可调背景色、文字色、系统字体、宽高、左上文字偏移、透明度和常驻；可锁定尺寸或位置。关闭跟随后可单独拖动，重新开启时保留相对位置。
- 专注计时与角色、托盘菜单共用同一会话，可开始、暂停、继续和结束。到期时会关闭打开的角色或托盘菜单，方便在气泡中选择休息、再专注 5 分钟或跳过。关闭设置或隐藏角色时计时继续，重启后恢复。关闭「启用专注计时」会结束当前会话。
- 「专注计时」页可保存和切换最多 8 组专注／休息时长。切换用于下一轮，当前计时保持原时长。可设置在结束前 1–15 分钟弹出一次轻提醒。提前量达到或超过本轮时长时，本轮跳过提醒。
- 专注结束和文件回收结果使用 Windows 通知，同时显示在角色气泡中。通知按场景使用不同图标：专注结束、休息结束、回收完成、回收异常和测试通知各有一个图标。开始菜单里的同名快捷方式若已被旧版或其他程序占用，TB 姬会尝试使用带「(2)」的名称。
- 角色和托盘右键菜单的「桌宠选项 → 测试 Windows 通知」会发送一条带测试图标的通知，并在角色气泡中显示结果。通知发送失败时只记录日志并用气泡提示检查系统通知设置，桌宠继续运行。
- 「台词」页的随机台词和点击台词各保存前 50 条非空内容，编辑时会显示条数和超出上限的数量。

### 文件回收

把文件或文件夹拖到角色上会高亮并显示待处理数量。松手后角色旁出现确认卡片，只有在 30 秒内点击确认按钮才会送入 Windows 回收站。卡片打开期间可按 Esc 或 Enter 取消，即使键盘焦点仍在拖放来源。点击卡片上的「取消」或超时也会让文件留在原处。超时时，打开的角色或托盘右键菜单也会关闭。松手前移开只会结束拖放预览。单次最多处理 30 个不同项目，结果会注明超出上限而跳过的数量。等待确认期间动画和专注计时继续。「文件回收」可关闭拖入，或改为直接放入回收站。

要退出桌宠，请用角色或托盘菜单中的「退出」。

### 设置、任务栏与导入

点击角色齿轮，或从角色、托盘右键菜单打开同一个 Win32 设置窗。设置窗有独立任务栏按钮，可从任务栏切回；用 Tab / Shift+Tab 浏览可见控件，Esc 关闭。窗口记住上次大小和位置，右侧即时预览角色与气泡。

左侧有欢迎页和设置分类。「动作」页管理导入的视频、试播和动作包。

- 头像支持 PNG、JPEG、WebP、GIF；默认导入会保留透明区或去除与边缘相连的纯色背景，勾选「保留原图」可循环播放 GIF、动态 WebP 和 APNG。
- 气泡背景取图片首帧并按气泡尺寸居中裁切；字体支持 TTF、OTF、WOFF、WOFF2。
- 导入的头像、背景和字体复制到配置旁的 `settings.json.assets` 目录，旧配置中的本地路径和 `file:///` 路径可直接读取。
- 「系统」页管理当前 Windows 用户的登录启动项；试用配置下该开关不可用。
- 「系统」页可备份配置、导入动作和自定义素材。恢复前会显示内容摘要，确认后自动重启应用。重复恢复时会复用视频和设置一致的动作，含因同名冲突而改名的动作。恢复后的专注计时从空闲开始。
- 「导出诊断」会生成本地 JSON，包含版本、启动和解码耗时、错误类别及代码。报告省略用户名、完整路径和台词。

## 试用、正式接管与回退

试用版（不带参数）使用独立配置，适合先体验；不会碰旧版数据。可选用 `--settings <文件>` 指定试用配置，再用 `--import-settings <旧配置副本>` 初始化。

从 0.4 或更早的 Tauri 版升级时：

1. 从托盘退出旧版 TB 姬。
2. 在解压目录运行 `.\TB-Ji-Pet.exe --production`。
3. 程序沿用 `%APPDATA%\com.tbji.desktop-pet` 的正式配置，在同目录创建 `before-native` 快照，并按配置更新 `TBJiPet` 登录启动项；「系统」页可继续开关。自行创建的正式版快捷方式也要带 `--production`。

`--production` 不能与 `--settings` 或 `--import-settings` 同时使用。旧配置引用的头像、背景或字体已删除时，接管会提示并清除失效引用。

回退前先从托盘退出原生正式版，再指定旧版 EXE：

```powershell
.\TB-Ji-Pet.exe --rollback "D:\实际路径\旧版\TB-Ji-Pet.exe"
```

回退会恢复切换前的配置、导入素材和登录启动目标，将本次回退前的原生配置存档，并清理原生正式版为 Windows 通知创建的开始菜单快捷方式。外部素材若在接管后移走或删除，旧版设置会改用快照里的副本。看到成功提示后再启动旧版。

如果提示旧版配置已恢复、但快捷方式清理失败，排除占用或权限问题后重跑同一条回退命令，程序会继续清理并完成存档。回退收尾前，原生正式版会提示先完成上一次回退。

如果切换前没有旧配置或其备份，程序会拒绝回退并保留当前配置和登录启动项。

### 命令行

| 参数 | 用途 |
| --- | --- |
| `--manifest <路径>` | 动作清单；默认是 `<EXE 所在目录>\assets\motion\actions.json` |
| `--size <像素>` | 角色画布边长，64–1024 物理像素 |
| `--settings <路径>` | 指定试用配置 |
| `--import-settings <路径>` | 从旧配置副本初始化试用配置 |
| `--production` | 接管旧版正式配置和登录启动项 |
| `--rollback <旧版 EXE>` | 恢复切换前配置、素材和登录启动目标 |

## 动作清单与素材

动作页按顺序显示动作库、动作设置和动作预览。右上角可切换浅色或深色，设置会记住上次选用的主题。窄窗口自动调整卡片位置。

「设置 → 动作」可直接预览内置动作、调整设置或关闭单个动作。内置动作的设置随当前配置保存。吃饭的后续动作默认是 `eat`，接着播放 `eat_out`。
- 动作库支持按名称、ID 或文件名搜索，可按触发方式、收藏和最近播放筛选。选中动作后可收藏或取消收藏。
- 搜索或筛选切换动作时，设置窗口会保留各动作的编辑草稿。点击「应用修改」保存当前动作。
- 「启用此动作」即时保存。停用后，动作仍可在动作库里试播和重新启用，桌宠与托盘菜单会隐藏它，自动触发也会跳过它。接续遇到停用片段时回到待机。没有三段都启用的睡眠套组时，使用系统睡姿。
- 旧版导入的睡眠套组与内置成片一致，或使用已知的早期内置成片时，睡觉会播放新版内置视频。动作库和菜单使用内置套组的开关。原导入文件和已有接续保留，配置恢复时分配的数字后缀也能识别。

在「设置 → 动作」导入带透明通道的单视频轨 VP9 WebM。文件最多 64 MiB，画面单边最多 8192 像素，总面积最多 16,777,216 像素。首帧解码通过后，视频复制到当前配置旁的 `settings.json.actions`，动作立即出现在角色和托盘菜单。新动作默认只点播一次并回待机。同名文件需改名后再导入。

- 选择动作即可试播。进度和时间随实际播放更新，预览支持棋盘格、白底、黑底和待机对照。可在保存前试播草稿，调整显示名、脚底坐标（0–1024）和比例（50%–150%），也可保留素材原有朝向。
- 在「后续动作」下拉框选择接续。可整组试播，或点「接缝对比」查看前段尾帧和后段首帧，通过上一帧／下一帧对比脚点、地面线和轮廓。
- 已有接续缺少后段时，角色播完可用的动作就回待机。仍可调整并保存前段的缩放、脚点等设置。
- 触发方式可设为菜单点播、点击、空闲、入睡、睡眠循环或醒来。点击和空闲动作按权重挑选，有其他候选时避开上次播放的动作。空闲触发最短间隔为 30 秒。
- 睡眠只有入睡、循环、醒来各一段时会自动配套。配置多组时，用「后续动作」把入睡、循环、醒来串起来。只选择三段都启用的组。配置组中优先选择内置动作，同类组按入睡动作 ID 排序。没有可用的配置组时，尝试随软件提供的内置套组。唤醒时退出循环并播起身，起身播完后会接力到已设置的后续动作。入睡过程中唤醒则直接回待机。
- 开启「空闲与睡眠」后，可在右键菜单选「睡觉」或「叫醒」，也可按空闲时长触发。
- 「导出动作包」备份当前配置的导入视频和设置。每卷最多 256 段或 512 MiB，整批最多 64 卷。第一卷使用选定文件名，后续加 `-002`、`-003` 等后缀。导入新版动作包时，把同批次的卷放在同一目录并打开任一卷。程序会核对全批的卷号和校验值，通过后才写入动作。旧版动作包仍可逐卷导入。
- 导出中途退出后，再次选择同一个导出路径会按本次导出的恢复记录清理暂存文件和未完成的分卷，再重新导出。已完成的分卷仍受同名保护。
- 导入中途退出后，下次启动会清理暂存文件，并把找不到视频的 `.webm.json` 设置归档到动作目录的 `.orphan-action-settings`。重新导入新版动作包时，已写入且内容一致的动作会保留，缺少的动作会补齐。整包的动作都已存在时会提示无需重复导入。同名视频或设置有差异时会提示冲突。

制作视频时，建议沿用内置待机的 640 × 640 构图，首尾回到对应衔接姿势，默认站姿脚底放在画面中线、离底约 24 像素。其他画幅按比例缩放、水平居中并贴底。

`assets\motion\actions.json` 记录动作 ID、菜单标签、相对路径、源画布、脚底坐标和播放方式：

- `loop`：自身循环，适合待机。
- `once`：播完回到待机。
- `next` 是 `once` 动作可选的后继 ID。填写后播完接指定动作。

内置点播包含挥手、吃饭、点头回应、眨眼微笑、低头走神、工作完成庆祝、超大伸懒腰、东张西望和屈膝礼仪。吃饭依次播放端碗、进食和放碗，菜单只显示入口。程序会在当前片段尾帧期间尝试解码已知后继片的首帧。手动点播可以抢占预解码，切换时保留上一张有效画面。

便携包自带入睡、睡眠循环和醒来三段，朝向随待机角色的镜像设置一起切换。在「空闲与睡眠」启用空闲状态后，可从右键菜单选择「睡觉」和「叫醒」，也可由空闲计时触发。与内置套组有差异的完整导入套组仍优先播放。

### 接入睡眠、巡游、拖拽和工作完成素材

把透明 VP9 WebM 放进清单所在目录，在 `actions` 里登记各段的 `id`、`label`、`path`、`canvas`、`foot` 和 `playback`，再用清单顶层的可选 `bindings` 按 ID 绑定。用 `--manifest <路径>` 可以试用另一份清单。每种绑定可独立省略，睡眠绑定填写完整三段。

| `bindings` 字段 | 素材配置 | 播放时机 |
| --- | --- | --- |
| `sleep`，含 `start`、`loop`、`end` 三个 ID | 入睡和起身用 `once`，呼吸睡姿用 `loop`，三段都设 `hidden: true` | 使用「空闲与睡眠」的菜单或计时入口。循环中唤醒播放起身，入睡时打断直接回待机。当前配置中已配好的导入睡眠套组优先。 |
| `wander` | `loop`，`hidden: true` | 巡游实际移动期间循环，停顿或取消后回待机。 |
| `drag` | `loop`，`hidden: true` | 左键拖动超过移动阈值后循环，松手或失去鼠标捕获后回待机。 |
| `work_done` | `once`，可设 `hidden: true` | 同一 Windows 用户的脚本调用 `--action-event work_done` 后播一次，并返回可查询的播放请求编号。 |

每个绑定使用独立的动作 ID，不能指向待机。绑定动作的后继由程序控制，登记时将 `next` 留空。清单未设置某个绑定时，对应桌面功能继续使用原有表现。巡游和拖拽素材用可循环的姿势，统一脚点与画幅。沿用巡游速度和拖拽位移参数。

例如，下面的 `bindings` 适用于已经在 `actions` 里登记了这六个 ID 的清单。

```json
{
  "sleep": { "start": "sleep_in", "loop": "sleep_loop", "end": "sleep_out" },
  "wander": "step",
  "drag": "lift",
  "work_done": "done"
}
```

### 本地动作接口

使用 `--action-server` 启动桌宠后，可从同一 Windows 用户用命令行查询和点播动作。接口使用本机命名管道。服务端和客户端如有 `--settings` 或 `--production`，需选择同一配置。

```powershell
.\TB-Ji-Pet.exe --action-server
.\TB-Ji-Pet.exe --action-list
.\TB-Ji-Pet.exe --action-play wave
.\TB-Ji-Pet.exe --action-status 1
.\TB-Ji-Pet.exe --action-event work_done
```

按 `--action-list` 返回的 ID 点播。`--action-play` 返回 JSON 请求编号，查询时使用该编号。状态为 `accepted`、`playing`、`ended`、`failed` 或 `cancelled`。状态针对请求指定的片段，片段接力会按清单继续。最近 64 笔请求保留在本次进程中。

`--action-event work_done` 复用点播回执。未绑定返回 `event_unbound`，未知事件返回 `unknown_event`，默认角色隐藏或正在显示自定义头像时返回 `default_character_unavailable`。默认角色忙于其他动作或桌面交互时返回 `character_busy`，由调用方决定是否重发。

### OMP 工作完成联动

内置清单将工作完成事件绑定到「工作完成庆祝」。要在 OMP 启用，从源码仓库根目录运行下列 PowerShell 命令。先从托盘退出同配置的旧实例，确保新的桌宠实例开启了动作服务。

```powershell
$env:TBJI_EXE = (Resolve-Path '.\tb-ji-native\target\试用版\TB-Ji-Pet.exe').Path
Start-Process -FilePath $env:TBJI_EXE -ArgumentList '--action-server'
omp --extension ./.omp/extensions/tbji-work-done.js
```

使用其他便携目录时，把 `TBJI_EXE` 指到该目录的 `TB-Ji-Pet.exe`。若桌宠通过 `--settings` 指定了配置文件，在启动 OMP 前用 `TBJI_SETTINGS` 指定同一路径。

主会话至少成功执行过一次工具，并在后台工作收尾后正常结束，才会发送一次完成事件。`todo`、`ask` 和 `wait` 不计为执行任务。OMP 状态栏和日志会显示播放编号与结果。角色忙时显示 `character_busy`，该次事件不重发。

## 验证范围

本版发布包在单屏、150% DPI（工作区 2560 × 1528；默认角色 439 × 439 物理像素）的 Windows 实机上完成以下验收：

- 启动/退出、透明待机、静态 PNG 回退、缺失 WebM 和缺失清单的报错行为。
- 点按、拖拽、按压效果、镜像、托盘与右键菜单、设置窗欢迎页与 10 个分类、任务栏切回及 Tab / Shift+Tab 导航。
- 整窗穿透、贴边吸附、半隐藏、露出条唤回、鼠标跟随和靠近反应。
- 专注会话、空闲/睡眠、巡游、逗猫棒、文件拖入回收和 Windows 通知。
- 头像、背景和字体导入，以及设置保存后的重启恢复。
- 旧配置接管、切换前快照、登录启动项更新与回退；迁移和回退在隔离配置副本及测试注册表键中演练。
- 配置恢复中断后清理、重复恢复保留动作接续、动作包导出中断后重试，以及按分钟触发专注提醒。

以下项目**尚未验证，不计入本版结论**：

- 未安装 Visual Studio、VC++ 运行库和 FFmpeg 的干净 Windows 环境。
- 实际注销并重新登录后的登录启动行为。
- 从资源管理器拖入后直接按 Esc 或 Enter 取消回收。取消逻辑已用后台消息验证。
- 长期运行和不同硬件/电源模式下的性能基准。

## 已知限制

- 本版按单屏场景验收；跨屏坐标逻辑存在，但混合缩放的多屏实机仍待验证。
- 官方 ZIP 为免安装便携版，不提供自动更新或安装程序。
- FFmpeg DLL 必须与 EXE 同目录；替换为其他版本前需自行验证 ABI 兼容性。

## 从源码构建

### 工具链矩阵

| 组件 | 本版验证环境 |
| --- | --- |
| 系统 | Windows 10/11 x64，单屏 150% DPI |
| Rust | `stable-x86_64-pc-windows-msvc`，rustc / cargo 1.100.1 |
| Visual Studio | Build Tools 2026（VS 18），MSVC 14.51.36231，Windows SDK 10.0.26100.0 |
| FFmpeg | 8.1 x64 shared，`release/8.1` 提交 `945159fc5b`（`n8.1.3-1018-g945159fc5b`） |
| FFmpeg 源码构建（可选） | MSYS2 UCRT64 GCC 16.2.0、binutils 2.47、NASM 3.02、GNU Make 4.4.1 |

需要安装 Visual Studio 的「使用 C++ 的桌面开发」工作负载，并确保 `rc.exe`、`lib.exe` 和 `link.exe` 可用。请从 **Developer PowerShell for Visual Studio**（或 x64 Native Tools 命令提示符）运行构建命令；普通 PowerShell 即使能找到 `cargo`，也可能找不到 `rc.exe`。

Rust 通过 [rustup](https://rustup.rs/) 安装，默认工具链选择 `stable-x86_64-pc-windows-msvc`。

### 获取代码

```powershell
git clone https://github.com/2006sila/tb-ji.git
cd tb-ji
```

无需 Node.js、npm 或 WebView2。

### 准备 FFmpeg 8.1 SDK

`build.rs` 要求 SDK 同时提供头文件和 **MSVC 导入库**：`include\libavcodec\avcodec.h` 及 `lib\avcodec.lib`、`avformat.lib`、`avutil.lib`、`swscale.lib`。把 `FFMPEG_DIR` 指向解压后的 SDK 根目录，其下应有 `include`、`lib` 和 `bin`。

**方式一：BtbN 预编译 SDK（较快）**

下载与发布验证一致的 FFmpeg 8.1 构建：

- 资产：`ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip`
- 来源：<https://github.com/BtbN/FFmpeg-Builds/releases/tag/autobuild-2026-11-30-12-45>
- SHA-256：`ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e`

BtbN 的 `lib` 目录已包含 `avcodec.lib`、`avformat.lib`、`avutil.lib`、`swscale.lib` 和 `swresample.lib`，可直接供 MSVC 链接，不需要另行生成导入库。BtbN 为完整构建，运行时除四个应用导入的 DLL 外还需要 `swresample-6.dll`；打包时五个都要放在 EXE 旁。

**方式二：从发布包内源码构建（与官方 DLL 一致）**

Windows 发布 ZIP 的 `ffmpeg\` 目录包含 `BUILD.md`、`build-media.sh`、精确版本的 FFmpeg / libvpx / zlib 源码归档、`config.h`、`config.mak` 和 `toolchain.txt`。按 `BUILD.md` 在 MSYS2 UCRT64 中执行 `build-media.sh`，再用 `lib.exe` 从生成的 DLL 导出表建立 MSVC `.lib`。该路径产出官方包使用的四个 DLL：

```text
avcodec-62.dll  avformat-62.dll  avutil-60.dll  swscale-9.dll
```

两种方式使用同一 FFmpeg 提交和相同的 `avcodec-62` / `avformat-62` / `avutil-60` / `swscale-9` ABI。

### 编译与运行

```powershell
$env:FFMPEG_DIR = 'C:\sdk\ffmpeg-8.1-win64-shared'
cargo build --release --locked --manifest-path tb-ji-native/Cargo.toml
$env:Path = "$env:FFMPEG_DIR\bin;$env:Path"
.\tb-ji-native\target\release\tb-ji-native.exe --manifest .\assets\motion\actions.json
```

`--manifest` 是必需的，除非先把 `assets\motion` 复制到 EXE 旁；不带参数时程序只查找 `<EXE 目录>\assets\motion\actions.json`。

做便携目录时，把 `tb-ji-native\target\release\tb-ji-native.exe` 改名为 `TB-Ji-Pet.exe`，与 `assets\motion` 及所需 FFmpeg DLL 放在同一目录。运行测试（同样需要 `FFMPEG_DIR`）：

```powershell
cargo test --locked --manifest-path tb-ji-native/Cargo.toml
```

### 构建正式便携 ZIP

在仓库根目录的 x64 Native Tools 环境运行以下命令。需要 Python 3.13 和 Rust 工具链。构建脚本校验 BtbN SDK 下载和正式解码器来源包的 SHA-256。SDK 提供头文件和 MSVC 导入库，随包 DLL、对应源码和许可取自已校验的解码器来源包。

```powershell
$deps = Join-Path $env:TEMP 'tbji-deps'
$env:FFMPEG_DIR = python -B scripts/package_windows.py prepare $deps
$env:Path = "$env:FFMPEG_DIR\bin;$env:Path"
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked --manifest-path tb-ji-native/Cargo.toml
python -B scripts/package_windows.py package tb-ji-native/target/release/tb-ji-native.exe "$deps/TB-Ji-Pet-Windows-x64-0.5.2.zip" dist
$portable = Get-Item dist/TB-Ji-Pet-Windows-x64-*.zip
python -B scripts/smoke_windows.py $portable.FullName
```

实机验证需在 Windows 桌面会话中运行，并先退出同用户的试用实例。验证脚本核对 ZIP 中文件的校验值，再用临时配置启动桌宠、点播三段吃饭、确认回待机并退出。GitHub Actions 使用同一入口构建并保留 ZIP 供下载。

## 项目结构

- `tb-ji-native\`：Rust 原生桌宠 crate；Win32 窗口、托盘、设置、气泡、回收和 FFmpeg 封装均在 `src\`。
- `tb-ji-native\assets\icon.ico`：EXE 与托盘图标。
- `assets\motion\`：运行时动作清单、待机 WebM 和静态回退图。
- `assets\tb-ji-source.png`：角色源图，供后续动作素材使用。
- `LICENSE`：应用许可（MIT）。

## 许可证

应用代码采用 MIT。发布包 `ffmpeg\` 目录随附 FFmpeg（LGPLv3）、libvpx（BSD）和 zlib 的许可文本、对应源码及构建脚本；FFmpeg 以独立 DLL 动态链接，可由用户替换。细节见包内 `ffmpeg\BUILD.md`、`ffmpeg\NOTICE.md` 和 `SHA256SUMS.txt`。
