# 进度（STATUS）

> 更新时间：2026-12-09 · **视频交互增强（1.15.9）**：①鼠标**左键双击**画面 = 播放/暂停（`WM_LBUTTONDBLCLK` + 窗口类样式 `CS_DBLCLKS`）；②**空格**在视频预览中改为播放/暂停（不再关窗；`on_hotkey_toggle` 视频态守卫，Esc 等也拦下，仅顶栏 `×` 可关）；③**←/→** 快退/快进步长可配（默认 **3 秒**，设置页「高级 → 视频快退/快进步长」1–60 秒）；④**↑/↓** 音量步长可配（默认 **5%**，设置页「高级 → 音量调整步长」1–100%，沿用全局音量）；⑤**滚轮**在视频预览中改为**窗口与画面等比缩放**（`input::video_zoom`，1.1^notch，clamp 工作区）；⑥底部播放条**只保留进度条**（`window::paint_progress_bar_dc`，去掉时间/键位文字）。改动：`qlr-core/src/config.rs`（`video_seek_step_sec`/`volume_step_percent`）、`qlr-app/app/{input,boot,media,session}.rs`、`qlr-platform/window/{mod,audio,bitmap}.rs`、`qlr-app/settings.rs`。**验证**：`cargo test --workspace` 全绿（app 92+1 / core 95 / platform 69+5 / render 186+9…，0 failed）；fmt/clippy(-D warnings) 干净。版本 **1.15.9**（Cargo.toml / qlrust.rc / README）。待真机验收。
>
> 更新时间：2026-12-09 · **视频预览：消频闪 + 出声（1.16.0）**：①**频闪**——视频逐帧原先走 `paint_bitmap_fit_window` 每帧两次直写窗口 DC（先 `FillRect` 白底再 `StretchDIBits`），DWM 取到半成品帧即白闪；改走 `qlr-platform/window/dbuf.rs` 新增的独立 `thread_local` 视频缓冲 + `window/bitmap.rs::paint_video_frame`（背景/帧/进度条一次性离屏合成、一次 `BitBlt`）；`VIDEO_TICK_MS` 40→15，按帧时间戳上屏并预解下一帧。②**出声**——`qlr-render/media.rs` 新增 `AudioStream`（MF 音频流→PCM16，开 `MF_SOURCE_READER_ENABLE_AUDIO_PROCESSING` 自动重采样）；`qlr-platform/audio_out.rs` 新文件（WASAPI 共享模式、专用 MTA 音频线程、工厂闭包建解码器）；`qlr-app/app/media.rs` 以**音频时钟**作播放主时钟，暂停/seek/结束与音频同步，`stop_video` 锁外 drop 防残留声音。③修末帧时间戳略大于时长导致停在 3000/3000 不结束。④**音量**：全局 `State.volume`（跨文件记忆），**↑/↓ 方向键** ±10%；视频 WASAPI `ISimpleAudioVolume` 实时生效，音频 MCI `setaudio`（waveaudio 不支持时提示不报错）。**验证**：`cargo test --workspace` **497 passed / 0 failed / 16 ignored**；fmt/clippy(-D warnings) 干净；真机 ignored 用例 AudioStream 解出 40 段 178,192 B 非零、WASAPI 600ms→position 590ms；`verify-media.ps1` **16 PASS / 0 FAIL / 0 SKIP**。版本 **1.16.0**（Cargo.toml / qlrust.rc / README）。待用户真机试听/目视验收。
>
> 更新时间：2026-12-09 · **设置页改回固定窗口 + 内容滚轮滚动（1.15.8）**：昨天给「格式后端」每类补扩展名后，该页行数暴增、把窗口撑到超出屏幕、底部够不到。修复：`crates/qlr-platform/src/window/settings.rs` 的 `paint_settings_two_pane` 增 `scroll_y` 参数——标题以下内容用 `SaveDC`/`IntersectClipRect` 裁剪并按 `scroll_y` 上移，右侧画细滚动条（轨道+滑块，按比例定位）；`crates/qlr-app/src/settings.rs` 的 `window_height()` 改回**固定 430 DIP**（原按最长分类动态算），新增 `Ui.scroll`、`on_wheel`（WM_MOUSEWHEEL，一格 3 行）、`max_scroll`/`content_viewport`/`current_rows_len` 助手；切分类/改搜索词时 scroll 归零；右侧点击命中按 scroll 补偿。版本升 **1.15.8**（Cargo.toml / qlrust.rc / README）。验证：`fmt`/`clippy -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 92+1 / core 94 / platform 68+4 / render 186+8…）；`pack.ps1 -Version 1.15.8` 出包 `dist\qlrust-1.15.8-win64.zip`（6,753,662 B，exe 4,316,160 B / 1.15.8.0）。
>

> 更新时间：2026-12-09 · **自动更新改为「下载→校验→自动覆盖安装→重启」（1.15.8）**：根因——旧逻辑只把发布包下载到 `UserData\updates\` 并打开文件夹叫用户手动解压，并非真更新。修复：`crates/qlr-core/src/ipc.rs` 新增 `WM_QLR_APPLY_UPDATE`(0x8000+0x59)；`crates/qlr-app/src/app/boot.rs` 增 wndproc 分支（UI 线程 `quit()` 优雅退出）；`crates/qlr-app/src/app/update.rs` 重写下载分支——SHA256 校验通过后 `apply_update()` 用 `zip` 解压到 `updates\staging-<ver>`，写 `apply-update.ps1` 并以 `CREATE_NO_WINDOW` 拉起（等主进程 PID 退出 → `robocopy /E` 覆盖 exe/plugins/pdfium 且**保留 UserData** → 启动新版 → 清 staging），随后 `window::post(host, WM_QLR_APPLY_UPDATE)` 让主进程退出重启；解压/覆盖失败回退旧的手动解压提示。后台静默检查仍只弹气泡、不下载不重启（避免打断使用）。版本升 **1.15.8**（Cargo.toml / qlrust.rc / README 三处）。验证：`cargo fmt`/`clippy -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 92+1，含新增 `extract_zip_writes_nested_files` / `updater_script_is_written`；core 94 / platform 68+4 / render 186+8…）；`pack.ps1 -Version 1.15.8` 出包 `dist\qlrust-1.15.8-win64.zip`（6,752,338 B，exe 4,314,112 B / 1.15.8.0）。局限：覆盖需安装目录可写（便携模式 OK；Program Files 只读会回退手动）；未做真机端到端自动重启验证。
>

> 更新时间：2026-12-08 · **设置页「格式后端」每类下方补扩展名 + 搜索支持按扩展名（1.15.7 追加）**：`crates/qlr-core/src/format.rs` 新增 `pub fn kind_from_name(name: &str) -> Option<Kind>`；`crates/qlr-app/src/settings.rs` 新增 `Row::BackendExt(&'static str)`——紧跟在每个 `Row::Backend` 下方、由 `extensions_hint()` 生成 `.png  .jpg …`（超过 12 个显示“…等 N 种”），该行纯展示不可点（`on_click` 直接 return）；搜索框过滤由“仅匹配 kind / 中文名”扩展为**同时匹配该类扩展名**（输入 `png`/`docx` 即命中对应类型）。验证：`cargo fmt`/`clippy -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 90+1、core 94、platform 68+4、render 186+8…），并新增断言“按 png 命中 image”。
>
> 更新时间：2026-12-08 · **修复 Win11 上设置窗/预览窗圆角失效（1.15.7）**：根因——1.15.6 把设置窗扩展样式由 `WS_EX_TOOLWINDOW` 改为 `WS_EX_APPWINDOW|WS_EX_TOPMOST`（为恢复任务栏按钮+置顶），而设置窗是固定尺寸（`WS_CAPTION|WS_SYSMENU`、**无 `WS_THICKFRAME`**）；Win11 只对可调整大小的顶层窗口按默认策略自动圆角，固定尺寸窗在新样式下变成直角。修复：`crates/qlr-platform/src/win11.rs` 新增 `pub fn round_corners(hwnd)->bool`，只下发 `DWMWA_WINDOW_CORNER_PREFERENCE=DWMWCP_ROUND`（不碰 backdrop，Win10 静默返回 false）；`crates/qlr-app/src/settings.rs::create` 创建设置窗后显式调用；并为保险起见 `crates/qlr-platform/src/window/mod.rs::show_at` 每次显示预览窗时重新下发一次圆角（预览窗是无边框 popup，本就靠 DWM 圆角）。版本升 **1.15.7**（`Cargo.toml` / `qlrust.rc` 的 FILEVERSION+PRODUCTVERSION+两字符串 / README 下载行三处同步）。验证：`cargo fmt/check/clippy(-D warnings)` 干净；`cargo test --workspace` 全绿 0 failed。
>
> 更新时间：2026-12-04 · **设置窗进任务栏+置顶、顶栏±改文本类真字号缩放（1.15.6 续修）**：①设置窗 `crates/qlr-platform/src/window/mod.rs::create_settings_window` 扩展样式 `WS_EX_TOOLWINDOW` → `WS_EX_APPWINDOW|WS_EX_TOPMOST`——恢复任务栏按钮并创建即置顶（用户报障"设置页打开时任务栏没有显示"，要求"设置直接置顶"）。②内置顶栏「− / +」仅对文本类（文本/Markdown/HTML/代码 = `Canvas::Text`）显示，改为**真字号缩放**：`crates/qlr-platform/src/window/text.rs` 新增 `TEXT_ZOOM_PERMILLE`（默认 1000）+ `text_zoom_permille()`/`set_text_zoom_permille()`（clamp 50%–400%），`TextStyle::height()` 与 `line_height()` 随缩放，`crates/qlr-app/src/app/chrome.rs::adjust_text_zoom` 改倍数后清折行缓存 + `fonts_invalidate` + invalidate 重排；图片/PDF/Office 不再显示该按钮（窗口尺寸用鼠标拖边）。③文本缩放仅在**真正换文件**时复位 100%（`show.rs` 比较 `last_path`），拖边改尺寸的重渲染保留缩放。④更新设置页过期说明：右键拖动不再缩放图片/PDF（仅文本按行滚动）、滚轮行为、左键拖动仅移动窗口。验证：`cargo fmt/check/clippy(-D warnings)` 干净；`cargo test --workspace` 全绿 0 failed（app 90+1、core 94、platform 68+4、render 186+8…）；`pack.ps1 -Version 1.15.6` 重出 `dist\qlrust-1.15.6-win64.zip`（6,706,688 B，exe 4,219,392 B / 1.15.6.0）。局限：文本缩放为全局单值（非按文件记忆），换文件即回 100%。
>

> 更新时间：2026-12-04 · **设置界面重构（快捷键/高级/格式后端/插件/更新与启动）+ 格式后端类型扩展 + 顶栏文本/office 缩放按钮（1.15.6）**：①设置分页由 11 组压缩为 5 组——「快捷键」= 全局/浏览 9 个动作 + 放大镜/鼠标说明；「高级」= 图片缩放 + 预渲染性能；「格式后端」= 新增搜索框按类型名实时过滤；「插件」；「更新与启动」= 更新/置顶/热键/开机自启/内容缩放/自动重载。②`crates/qlr-core/src/config.rs` `BACKEND_KINDS` 由 4 项扩为 11 项（新增 图片/文本/Markdown/SVG/HTML/音频/视频/表格/文档/演示文稿/PDF，均可原生/保真切换）。③设置窗口高度按最长分类动态计算并夹到 `window::work_area`。④内置顶栏在页码左侧新增「− / +」缩放按钮（文本/Markdown/文档/演示文稿/表格启用），调 `input::set_zoom(0.8/1.25)`。验证：`cargo fmt/check/clippy(-D warnings)` 干净，`cargo test --workspace` 全绿 0 failed（app 90+1、core 94、platform 68+4、render 186+8…）；`pack.ps1 -Version 1.15.6` 出包 `dist\qlrust-1.15.6-win64.zip`（6,705,860 B，exe 4,217,344 B / 1.15.6.0）。局限：office「放大」为整页缩放非改字号；设置页未加滚动（5 组一屏已够）；真机视觉待用户验收。
>

> 更新时间：2026-12-04 · **插件管理 UI**：`crates/qlr-core/src/plugins.rs` 新增 `plugins.disabled.txt` 禁用清单（`DISABLED_FILE`/`load_disabled`/`set_plugin_disabled`，`scan()` 启动跳过被禁用 DLL）；设置页新增「插件」分类，列出已加载插件（DLL 文件名+扩展名数+启用状态），点行切换启用/禁用（重启生效），「打开插件目录」用 `net::open_url`。验证：`cargo test --workspace` 全绿（core 92、platform 67+4、app 88+1），clippy(-D)/fmt 干净，release 构建通过。
>

> 更新时间：2026-12-04 · **开机自启开关**：`Config` 新增 `auto_start`（默认 false）；`crates/qlr-platform/src/autostart.rs` 新增 `set_auto_start(bool)`（增/删 `HKCU\...\Run\QLRust = "<exe>"`，REG_SZ，取消时不存在也算成功）；设置页「窗口与启动」加「开机自启」开关，保存即时写注册表，启动时按配置校正 exe 路径。验证：core/platform/app 测试全绿（91 / 67+4 / 88+1），clippy(-D)/fmt 干净，release 构建通过。
>

> 更新时间：2026-12-04 · **设置页视觉分组**：`crates/qlr-platform/src/window/settings.rs` 右侧列表改为“每条设置一张浅色圆角卡片”（`CARD_BG_RGB=0x00F7F8FA`/`CARD_BORDER_RGB=0x00E4E7EC`/编辑中 `CARD_EDIT_BG_RGB=0x00EAF2FE`），设置项名称用更深字色 `ITEM_TEXT_RGB=0x001F2329`，右侧“值”改为键帽胶囊（`GetTextExtentPoint32W` 量宽 + 圆角底框）；行高 28→32。验证：workspace build/test/clippy/fmt 全绿；`qlrust.exe --settings` 截图为证。
>

> 更新时间：2026-11-30 · **`.rtf` 走系统保真（带失败回退）**：`crates/qlr-app/src/app/backend.rs` 加 `legacy_fidelity_ext()`（rtf），`resolve` 在 `.rtf` 且本机 `shellpreview::has_handler` 时强制走 `SHELL`（Word/WPS 排版）；新增 `SHELL_BROKEN`+`mark_shell_unavailable()`，`show.rs` 中 `open_shell_preview` 失败则记入并回落**原生文本**（不空白）。回归：app 88 passed/1 ignored，fmt/clippy(-D warnings) 干净。局限：真实保真依赖目标机装 Office/WPS。
>

> 更新时间：2026-11-30 · **可选格式扩展插件：字体 / 文本类(字幕/邮件/种子/快捷方式) / 现代图片+RAW(WIC) / tar / 旧Office保真（版本 1.15.6，待测试发布）**：新建 5 个独立插件 crate（根 `Cargo.toml` members 追加）：`crates/qlr-plugin-font`（ttf/otf/ttc/otc，`AddFontResourceExW(FR_PRIVATE)` 私有载入 + GDI 画字号阶梯样张）、`crates/qlr-plugin-textfmt`（srt/vtt/ass/ssa/sub/smi/eml/torrent/lnk，走 `qlr_plugin_text` 文本大纲，含自写 base64/QP/MIME/bencode/SHELL_LINK 解析）、`crates/qlr-plugin-image`（heic/heif/avif/相机RAW：cr2/cr3/nef/nrw/arw/srf/sr2/dng/raf/orf/rw2/pef/raw，Windows WIC 解码→缩放→32bppRGBA）、`crates/qlr-plugin-tar`（tar/ustar/GNU/PAX 目录列表）、`crates/qlr-plugin-fidelity`（doc/dot/ppt/pot/pps/rtf/xps/oxps，只认领扩展名，交宿主 `ShellBackend` 走系统 `IPreviewHandler`）。**打包策略（2026-11-30 调整）**：不再单独发布“格式扩展包”zip；插件源码留在仓库 `crates/qlr-plugin-*`，正式发布包默认**不带**这些可选 dll，本地测试构建用 `scripts/pack.ps1 -WithOptionalPlugins` 一并打进 `plugins\`。**回归**：`cargo test --workspace` 全绿（新增 font 5+1 ignored、textfmt 10、image 3、tar 4、fidelity 2；app 87+1、core 90、platform 65+4、render 186+8…）；fmt/clippy(-D warnings) 干净；端到端装载测试（`QLR_FMT_PLUGIN_DIR` 指向 5 个 dll）`loaded=5 extensions=25 errors=[]`，字体渲染 480×480 RGBA、srt 文本大纲正常。**局限**：现代图片/相机RAW 依赖系统 HEIF/AV1 编解码与 Raw Image Extension（缺则回退不支持）；tar 只做未压缩 `.tar`（gz/rar/7z 暂缓）；旧Office保真依赖本机装 Office/WPS；woff/woff2 未做。
>

> 更新时间：2026-11-30 · **快捷键可禁用（Delete）+ 文本预览鼠标选中复制（标记 1.15.6，未发版）**：①**禁用**——`crates/qlr-core/src/keymap.rs` 加 `DISABLED="None"`+`is_disabled()`，`Hotkeys::binding` 禁用时返 `Binding::plain(0)`（`packed`→0），`sanitized` 保留禁用；`crates/qlr-app/src/settings.rs` 编辑行按 `Delete`(`VK_DELETE=0x2E`) 置禁用（Backspace 恢复默认），值显“（已禁用）”，提示加“Delete 禁用”；平台 `crates/qlr-platform/src/hotkey.rs:801 action_hits` 对 `unpack(0)` 返回 false，故 `-`/`=` 禁到“关闭”后不再缩放改窗口（feature1 commit 24e2f58）。②**复制**——新 `crates/qlr-app/src/app/textsel.rs`（可视行↔原文字符映射 `TextGeom`/`TextSel` + `click_start`/`drag_move`/`drag_end`/`copy_command`）；`crates/qlr-platform/src/window/text.rs` 加 `TextSel`+`paint_doc_with_sel`/`paint_styled_with_sel`（文字下铺高亮 `0x00FEDBBF`）；`chrome.rs` 纯文本分支建映射、绘制传选区；`boot.rs` 左键正文起选字/move 扩选/up 结束，Ctrl+C 先 `textsel::copy_command` 再回退表格；**修 panic**：`char_slice` 越界改用 `char_prefix_byte`+空区间守卫。**回归**：`cargo test --workspace` 全绿（app 87+1、core 90、platform 65+4、render 186+8…）；fmt/clippy(-D warnings) 干净；`smoke.ps1` 全 PASS（tray SKIP=管理员）；运行时 `_bench/textsel_check2.ps1` `TEXTSEL PASS`（选 clip=257 vs 整篇 5464、窗口不动）。**局限**：仅纯文本可字符选；code/HTML/docx/pptx 仅整篇 Ctrl+C；文本区左键拖改选字。
>

> 更新时间：2026-11-29 · **修复：PDF 多页滚动频闪 + PNG/图片「空白页占位」闪白（整窗双缓冲，仍 1.15.5）**：根因是两条绘制路径**没有双缓冲**——PDF 多页流式 `qlr-platform/window/pdf.rs::paint_pdf_flow` 与图片/单页贴图 `qlr-platform/window/bitmap.rs` 的 `paint_bitmap_fit/paint_bitmap_scaled/paint_bitmap_at`，都是 `BeginPaint` 直接画到窗口 DC：先 `FillRect` 整窗白、再逐页/整图 `StretchDIBits`；一帧 >~10ms 时 DWM 会在「已填白、还没贴内容」的半成品帧上取一帧 → 频闪 / 空白页占位。新增 `qlr-platform/src/window/dbuf.rs`（`DblBuffer`+`thread_local BUFFER`+`acquire(window_dc,rc)`/`blit_and_release`/`drop_buffer`，按客户区尺寸复用），把上述四条路径改为：申请内存位图 DC → 全部绘制到内存 DC → `BitBlt` 一次性 `SRCCOPY` 上屏；`mod.rs` 导出 `drop_dbuf_buffer`，`show.rs::hide_preview` 与 `drop_paint_buffer` 一起释放。**回归**：`cargo test --workspace` = **452 passed / 0 failed / 13 ignored**；`cargo check`/`clippy -D warnings`/`fmt` 干净。产物重打 `dist\qlrust-1.15.5-win64.zip`。
>
> 更新时间：2026-11-29 · **#4 pptx 尾项收尾（箭头/三角/菱形几何 + 有文字形状旋转，仍 1.15.5）**：在既有圆角/椭圆/旋转基础上补齐 `RectGeom` 的 `RightArrow/LeftArrow/UpArrow/DownArrow/Triangle/Diamond`，`qlr-platform/window/pptx.rs` 新增 `geom_points`+`fill_polygon`（`Polygon` 填充+描边，随 `begin_rotate` 一起旋转）；`TextBox` 加 `rot_deg`，`parse_sp` 从 `spPr/xfrm@rot` 取值，`draw_text_box` 先 `begin_rotate` 绕矩形中心再画填充/边框/文字，带文字形状（含组合内文字）也能整体旋转。单测：rect_geom 六个 prst 映射、文字形状旋转解析、geom_points 顶点数。**回归**：`cargo test --workspace` = **452 passed / 0 failed / 13 ignored**（app83 core88 platform63 plugin-api4 demo7 office11 render186 fuzz1 malformed9）；fmt/clippy(-D warnings) 干净。产物重打 `dist\qlrust-1.15.5-win64.zip`。**已知未做**：真多段渐变仍按平均色近似；`grpSp` 组合层级整体旋转未应用（子图形各自旋转正常）。
>

> 更新时间：2026-11-29 · **收口发版 1.15.5（正式包 + git tag）**：把 11-25 全部改动（批 A/B/C + PDF 连续纵向滚动/目录 + HTML 样式渲染 + PSD/xls/EPUB）以 **1.15.5** 收口发布。①**测试确定性**——`crates/qlr-render/src/cancel.rs` 两个用例读写进程级全局 `CANCELLED` 并行互踩（`cancel_and_reset_round_trip` 偶发 FAILED），加 `CANCEL_TEST_LOCK` 串行化；`crates/qlr-render/src/media.rs` 4 个 Media Foundation 集成用例在沙箱/低完整性会话解不出首帧，新增 `skip_if_media_unavailable()`（MF 起不来/本会话解不开→打印原因并跳过，真实桌面仍完整执行）。②**发版物料**——重写 `dist/RELEASE_NOTES.md` 为「QLRust 1.15.5」（汇总 11-23 + 11-25 两批改动）；`dist` 残留 `qlrust-1.16.0/1/2-win64` 移入 `dist/_archive-1.16-experiment/`；`scripts\pack.ps1 -Version 1.15.5` 打出 `dist\qlrust-1.15.5-win64.zip`（6,670,595 B，exe 4,147,712 B / FileVersion 1.15.5.0，含 pdfium.dll+plugins+portable.lock+README.txt+SHA256SUMS.txt）；git tag `v1.15.5`。③**验证**——`cargo test --workspace` = **450 passed / 0 failed / 13 ignored**（app83 core88 platform62 plugin-api4 demo7 office11 render185 fuzz1 malformed9）；`cargo fmt --all --check` 通过；`cargo clippy --all-targets -- -D warnings` 干净。**仍可选加深（非本次）**：#4 箭头/文字形状旋转/真多段渐变；#10 真机 xlsx 复现。
>

> 更新时间：2026-11-25 · **HTML 样式渲染（C 级：行内样式 + 盒模型近似 + 表格底色；未发版，仍 1.15.5）**：用户要求"不借用浏览器把样式渲染出来，做到 C"。①**模型**——`qlr-render/canvas.rs` 新增 `InlineStyle{fg,bg,bold,italic,underline,font_pct}`、`RichRun{text,style}`、`LineBox{align,indent,bg,border,border_top/bottom/left/right}`；`TextDoc` 加 `runs:Option<Vec<Vec<RichRun>>>`、`boxes:Option<Vec<LineBox>>`（`spans` 之后，10 处字面量已补 `..Default::default()`）。②**CSS 解析**——新模块 `qlr-render/src/html_style.rs`：`parse_color`(#rgb/#rrggbb/rgb()/命名)、`parse_len`、`Selector`（tag/.class/#id + specificity）、`Stylesheet`、`compute(parent,sheet,tag,id,class,inline)->(InlineStyle,BlockProps)`（继承+cascade，inline 最高；background/text-align/display:none/margin/padding/border→`BlockProps`）。③**Builder**——`html.rs` 改 `layout_rich` 同时产出 lines/styles/runs/boxes；维护 inline/tag 栈，逐行生成带内联样式的 RichRun 与 LineBox（align/indent/bg/边框，块首尾补 top/bottom 边）；`extract_styles` 从原始源码抽 `<style>`（因 `strip_hidden_all` 会剥 head）；表格行按 th/td 规则取底色。④**绘制**——`qlr-platform/window/text.rs` 新增 `Vis`/`RSpan`/`RRow` + `paint_rich`（动态字体、逐段 fg、行 bg 带、align 偏移、border 竖/横线、逐字符折行）+ `RICHFONTS` 缓存；`qlr-app/app/chrome.rs` 新增 `paint_rich_html`/`wrap_rich_line`/`rgb_to_colorref`，`Canvas::Text` 开头若 `t.runs` 非空走富文本通道。**修两处 bug**：空 runs 行（表格行）在富文本通道消失（改用 base 样式画纯文本）；bg/border 颜色 R/B 反（送 COLORREF 前 `rgb_to_colorref`）。**验证**：`cargo check --workspace --all-targets` 0 warning；`clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace`(skip flaky) = app 83 / core 88 / platform 61(+4 ignored) / render **185(+8 ignored)** 全绿（html_style 6 新单测）；`smoke.ps1` 16 项 PASS（缩放 1.00->1.10）；真机 `target/real-samples/styled.html` → `target/shot-out/styled3_final.png`：红色加粗标题、蓝加粗/下划线/斜体行内、浅黄底+灰边 DIV、居中、表头浅蓝底、绿色小字——C 级成立。**局限**：行内逐段背景未画（仅行/块 bg）；盒模型为近似（无 float/定位/真实宽度计算）；选择器不支持后代/伪类；不做 `<img>`。版本仍 1.15.5。
>


> 更新时间：2026-11-25 · **PDF 目录（书签大纲）支持（未发版，仍 1.15.5）**：用户要求"预览 pdf 时如果有目录就加上，没有就不加"。①**抽取**——`qlr-render/pdf.rs` 新增**可选** pdfium 书签符号（`FPDFBookmark_GetFirstChild/GetNextSibling/GetTitle/GetDest/GetAction`、`FPDFAction_GetType/GetDest`、`FPDFDest_GetDestPageIndex`，用 `Option<fn>` 加载，缺符号时 PDF 照常渲染、只是无目录）+ `pub struct OutlineEntry{level,title,page(0基)}` + `pub fn outline(path)->Vec<OutlineEntry>`（DFS 遍历书签树，GOTO 动作/直接 dest 取页号，标题按 UTF-16LE 读取）。②**状态**——`session.rs State` 加 `pdf_outline`；`show.rs` 打开 PDF 时预取大纲存 `s.pdf_outline`+`s.toc`；`set_content` 在 Bitmap 抵达时保留该大纲（不被当图片清空）。③**点击**——`chrome.rs` 目录点击对 PDF 改走 `super::input::goto_page(page+1)`（复用 PDF 连续滚动跳页）。**顺带修复**：`qlr-platform/window/pdf.rs paint_pdf_flow` 原用 `paint_chrome` 返回的整块区域覆盖了传入的内容区（已扣目录栏），导致页面画到目录栏底下、左侧被裁（"PDF"的 P 不见）；改为二者取交（`max/min`）。**验证**：`cargo test`（skip flaky）= app 83 / core 88 / platform 61(+4 ignored) / render 179(+8 ignored) 全绿；`clippy -D warnings` 干净；`smoke.ps1` 16 项 PASS（tray SKIP=管理员，缩放 1.00->1.10）；真机 `toc-3page.pdf`（pypdf 加 4 书签）→ `target/shot-out/toc_top.png`（左侧「目录」4 条含子项缩进、页面在右侧完整不裁）、`toc_jump.png`（点「第二页 数据」→ 正文跳到 `QLRust PDF test page 2`）。无书签的 PDF 不显示目录栏。**局限**：目录按 level 缩进显示；跳页按页级对齐。
>

> 更新时间：2026-11-25 · **修复：PNG（图片）预览仍露出"正在渲染…"占位页（未发版，仍 1.15.5）**：用户反馈"预览 png 还是有占位页，之前不是全部删掉了么"。根因：`qlr-app/src/app/show.rs` 打开文件时只对系统处理器（Office，`backend.id()=="shell"`）清空占位行，而所有自渲染格式（含 `Kind::Image` 的 png/jpg/gif/webp/tiff/psd…）都会 `lines.insert(2, "正在渲染…")`——大图解码要几百毫秒，这期间露出整页"QLRust 版本 / 内置支持 / 文件信息 / 正在渲染…"的文字页。修复：占位清空条件改为 `if shell || kind == format::Kind::Image { lines.clear(); }`——图片窗口已按素材比例开好，先空着，渲染帧一到直接铺满。**验证**：`cargo test --workspace`（skip flaky `minidump_of_ourselves_is_written`）= app 83 / core 88 / platform 61(+4 ignored) / render 179(+8 ignored) 全绿 0 failed；`scripts\smoke.ps1` 16 项 PASS（tray SKIP=管理员）；真机 24MP 大图（`target/real-samples/huge-24mp.png`）PrintWindow 抓帧：开图瞬间 `target/shot-out/huge2_a.png` 纯空白无文字占位 → 稳定后 `huge2_final.png` 渐变图铺满。其它自渲染格式（pdf/sheet/doc/presentation）仍保留"正在渲染…"首帧行（如需一并去掉，把条件扩到 `renderable` 即可）。
>
> 更新时间：2026-11-25 · **批 C #5 剖析收尾：多页 PDF 连续翻页实测（未发版，仍 1.15.5）**：用 60 页内容型 PDF（`target/real-samples/test-60page-rich.pdf`，由 `test-3page.pdf` 重复拼成）+ 临时脚本 `target/measure-pdf.ps1`（`--hide` 宿主发文件、`PostMessage` 发 WM_MOUSEWHEEL −120 共 90 次、PrintWindow 抓帧、按本运行时间戳过滤 `app.log`）。**实测**：90 次滚轮（70ms 间隔，总相位 9.1s）滚动到第 **13/60** 页，期间 `PAINT pdf-flow` **92 帧**（每次滚动都重绘，无丢帧/白屏卡顿）；`PAGECACHE 预取` **16 页**（相邻页在后台线程异步渲染写页缓存）；页缓存增至 **17 页/35MB**（远低于 128MB 上限）；这些低墨量页每页渲染 `elapsed` 0–1ms（重内容 A4 631×893 2× 超采样约 28ms/页，见 `qlr-render/pdf.rs` 注释），连续向前翻页始终有热页。截图 `target/shot-out/pdf60_after.png`：同屏"第 1 页页脚 + 浅灰页缝 + 第 2 页标题"、页码框显示 `13 / 60`——连续纵向滚动与滚动条同步正确。**结论**：#5「多页明显卡顿」的机制层修复（预取窗口扩到"前看三页+后一页"、`without_cancel` 隔离预取与交互取消、128MB 页缓存、#1 连续流式绘制仅在可见页缺失时异步补）已落地并实测无卡顿；真重图 PDF 逐页成本由预取覆盖。**未做**：仅可选加深——#4 箭头/文字形状旋转/真多段渐变。
>
> 更新时间：2026-11-25 · **批 C #4 深化：pptx 形状几何（圆角矩形 / 椭圆）+ 旋转（未发版，仍 1.15.5）**：在上一轮"母版装饰 + 背景"之上补形状几何与旋转。①**模型**——`qlr-core/pptx.rs` 新增 `pub enum RectGeom { Rect, RoundRect, Ellipse }`（`#[default] Rect`），`FillRect` 加 `geom: RectGeom`、`rot_deg: i32`（保留 `Eq`，未知形状兜底 Rect）。②**解析**——`qlr-render/pptx.rs` 新增 `rect_geom(spPr)`（读 `a:prstGeom@prst`：`roundRect`→圆角、`ellipse`/`oval`→椭圆、其余→矩形）与 `xfrm_rot(spPr)`（读 `a:xfrm@rot`，1/60000 度取整），`parse_sp` / `parse_cxn` 填进 `FillRect`。③**绘制**——`qlr-platform/window/pptx.rs` 重写 `draw_fill_rect`：按 `geom` 用 `RoundRect`/`Ellipse`/`Rectangle` 画填充+描边；`begin_rotate` 用 `SaveDC`+`SetGraphicsMode(GM_ADVANCED)`+`SetWorldTransform` 绕矩形中心旋转 `rot_deg` 度，画完 `RestoreDC`。新增单测 `shape_geometry_and_rotation_parsed`。**验证**：`cargo test -p qlr-core -p qlr-render -p qlr-platform` = core 88 / platform 62 / render **179（+8 ignored）** 全绿；`cargo check --workspace --all-targets` 0 warning；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`scripts\smoke.ps1` 16 项全 PASS（含缩放 1.00->1.10）；真机截图 `target/shot-out/pptx_shapes.png`（python-pptx 造 `target/real-samples/shapes.pptx`：蓝圆角矩形 / 红椭圆 / 绿旋转 30° 矩形 / 灰普通矩形）——圆角、椭圆、旋转角均正确渲染。**局限**：仅无文字形状（有文字的 `sp` 走 `TextBox`，未加几何/旋转）；箭头（`rightArrow` 等 `prst`）暂按矩形兜底、未画箭头轮廓；组合 `grpSp` 内形状的几何已随父变换缩放但未单独加旋转；真多段渐变未做。
>

> 更新时间：2026-11-25 · **#10 复核与回归锁定：列宽命中 / 行高 / 行列出选（未发版，仍 1.15.5）**：复核"点 B 列中间却落在 A"与"行高未自适应"。**结论**：绘制与命中同源同一套 `SheetSizes`（`qlr-platform/src/window/sheet.rs` 的 `Painter` 用 `sizes.col_x/row_y/col_width/row_height`，`sheet_cell_at` 用同一 `SheetSizes`），因此自动列宽"视觉加宽的列"点击能正确命中该列，当前实现下不复现"点 B 落 A"。行高自适应来自 `sheet_autofit`：非折行单行高（pass1 `need_h=min(th+pad,90)`）+ 折行多行高（pass2 仅 `wrap=true` 且跳过表头行 `row==0`，按最终列宽 `measure_wrapped_height`，`need=min(text_h+pad,90)`），只输出 need>base 的增量。列/行号点选批 A 已做。**新增回归单测** `col_row_hit_honours_autofit_extra`（基准列宽 10、第 0 列加宽 +40 → 显示 A=0..50/B=50..60/C=60..70，断言 `col_at(5/49)=A`、`col_at(55)=B`、`col_at(65)=C`；`row_extra=+25` 时 `row_at(40/44)=0`、`row_at(46)=1`），锁死"自动列宽下命中跟视觉走"。**验证**：`cargo test -p qlr-platform` = 62 passed / 4 ignored（+1）；`cargo fmt --all` 干净；`cargo clippy -p qlr-platform --all-targets -- -D warnings` 干净；`cargo test --workspace` = app 83 / core 88 / platform 62 / render 178（+8 ignored）全绿（注：`crash::tests::minidump_of_ourselves_is_written` 并行全量跑时偶发 FAILED、单跑/重跑均过，属既有环境 flaky，非本次改动）。**若真机仍见"点 B 落 A"或行高不对**：请提供该 xlsx，我按其真实列宽/合并/折行再定位（当前口径一致，暂无法复现）。
>

> 更新时间：2026-11-25 · **批 C #1 接线：PDF 真·连续纵向滚动（已实现并验证，未发版仍 1.15.5）**：把上一轮的 `pdf_flow` 纯几何接到绘制/输入/异步补页。①**平台绘制**——`qlr-platform/src/window/pdf.rs` 新增 `paint_pdf_flow(hwnd,chrome,content,page_w,page_h,total_pages,pages:&[(usize,u32,u32,&[u8])],view_y,overlay)`：`BeginPaint`→刷背景→`paint_chrome`→内容区浅灰（页缝 `0x00ECECEC`）→`SaveDC`+`IntersectClipRect`→逐页 `pdf_page_dest`+`SetStretchBltMode(HALFTONE)`+`StretchDIBits`(top-down)→`RestoreDC`→overlay→`EndPaint`。②**异步补页**——`qlr-app/render.rs` 新增 `request_flow_page(path,page,w,h)`（命中页缓存跳过，否则投 `WarmTask::Page` 到预取线程渲染并写页缓存）；`request_render` 页缓存命中与 `on_render_done` 落缓存时记 `s.pdf_page`。③**状态/判定**——`session.rs State` 加 `pdf_page`；`is_flow_view()` 扩为"多页 Bitmap 且未缩放(zoom≈1)且非 zoom_preview"也算 flow；`show.rs` 打开时 `s.pdf_page=first_page`。④**输入**——`input.rs flow_goto_page` 加 `Canvas::Bitmap` 臂走 `pdf_page_offset`（跳页顶对齐）；滚轮/PageUp/Down 复用既有 `flow_scroll_by`/`flow_scroll_screen`。⑤**绘制接入**——`chrome.rs Canvas::Bitmap` 分支对 `Kind::Pdf`（!preview 且 zoom≈1 且 n>1）改走 `paint_pdf_flow_view`：算可见页、收集当前页位图 + 页缓存里可见页位图、缺页投异步，交 `paint_pdf_flow` 一次画完（含滚动条 overlay）。**验证**：`cargo test --workspace` = app 83 / core 88 / platform 61 / render 178（+8 ignored）全绿 0 failed；`cargo check --workspace --all-targets` 0 warning；`cargo build --workspace` 绿；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP=管理员）；真机 3 页 PDF 截图（`target/shot-out/pdf_top.png` / `pdf_two.png`）：顶部第 1 页，滚轮下滚 2 格后同屏可见"第 1 页页脚 + 浅灰页缝 + 第 2 页标题/内容"——连续纵向滚动成立（此前是整页翻转）。**局限**：跳页/滚动条按页级 offset；快速拖动时未命中页短暂露浅灰直到异步补上（预期）。
>

> 更新时间：2026-11-25 · **批 C #1 铺垫：PDF 连续纵向滚动几何层**（未发版，仍 1.15.5）：新增 `qlr-platform/src/window/pdf.rs`（`mod pdf;` + `pub use pdf::*;`）——`pdf_flow_geom`/`PdfGeom`（每页按内容宽 fit、竖向堆叠的缩放/页宽/page 高/间距/总高/视口高）、`pdf_flow`/`PdfFlow`（总高/视口高/可见页 first_page..last_page/顶部页）、`pdf_page_offset`（第 page 页顶对齐视口的 view_y，clamp）、`pdf_page_dest`（第 page 页在 view_y 下的绘制矩形，越界返回 None）。坐标口径与 docx/pptx 流式一致：`content.top + pad + i*(ph+gap) - view_y`。仅纯几何，**未接入绘制/输入**（PDF 是光栅页，逐页渲染成本高，接线留后续）。新增 4 单测：`pdf_flow_geom_fits_width_and_stacks` / `pdf_flow_visible_range_tracks_scroll` / `pdf_page_offset_monotonic_and_clamped` / `pdf_page_dest_none_when_out_of_view`。**验证**：`cargo test -p qlr-platform` = 61 passed / 4 ignored；`cargo clippy -p qlr-platform --all-targets -- -D warnings` 干净；`cargo fmt --all` 全仓已格式化（顺带修批 B `xls` 遗留格式）；`cargo test --workspace` = app 83 / core 88 / platform 61 / render 178 全绿 0 failed。**未做**：#1 真正接线（chrome 逐页贴图 + 异步渲染占位、input 滚动、滚动条）。
>

> 更新时间：2026-11-25 · **批 C #5 深化：PDF 预取不再被交互取消 + 128MB 页缓存 + 前看三页**（未发版，仍 1.15.5）：上一轮 #5 只把预取窗口从 `[+1,-1]` 改为 `[+1,+2,-1]`，本轮补齐真正的机制问题。①**取消竞态**——`qlr-render/cancel.rs` 全局 `CANCELLED` 同时管交互渲染与后台预取，UI 翻页一次 `cancel()` 会把正在跑的预取一起砍掉（`render_file_at_zoom` 内的 `checkpoint()` 命中）。新增线程局部开关 `SKIP_CANCEL: Cell<bool>` + `pub fn without_cancel<R>(f)`，`checkpoint()` 在免取消区内直接 `Ok`；`qlr-app/render.rs warm_page` 用 `without_cancel` 包住 `render_file_at_zoom`，预取不再被交互取消打断，且不影响交互渲染本身可被取消。②**页缓存 64MB→128MB**（`qlr-app/pagecache.rs CACHE_LIMIT_BYTES`，~56 页），来回翻更少重新渲染。③**预取窗口** `[+1,+2,-1]`→`[+1,+2,+3,-1]`（前看三页 + 后一页），连续向前翻页始终有热页。新增单测 `without_cancel_ignores_cancel_and_restores`（取消态下免取消区通过、离开后恢复敏感）。**验证**：`cargo test --workspace` = app 83 / core 88 / platform 57 / render **178（+8 ignored）** 全绿 0 failed；`cargo check --workspace --all-targets` 0 warning；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP=管理员）。改动只涉渲染/预取内部，未动窗口绘制主路径。**未做**：#1 PDF 连续纵向滚动（真·多页竖排，需新增流式画布或 app 层多页合成，估 3–5 人日）仍未做。
>

> 更新时间：2026-11-25 · **批 C #4 pptx 母版/版式装饰图形 + 背景色（含渐变近似）**（未发版，仍 1.15.5）：①**解析层**——`qlr-render/src/pptx.rs` `parse_placeholders` 改为返回 `(Placeholders, Option<u32>, Vec<Shape>)`：遍历 `slideLayout`/`slideMaster` 的 `spTree`，带 `ph` 的元素仍记占位符几何；**非占位符顶层 `sp` 复用 `parse_sp` 抽成装饰图形**（受 `MAX_SHAPES_PER_SLIDE` 限）。`resolve_placeholders` 现收 master→layout 的 decor 一并返回；`parse_pptx` 把 `decor` 置于 `shapes` 最前（z 顺序=数组顺序，垫在幻灯片内容之下）。②**背景**——`parse_bg` 改签名带 `theme`：`solidFill` 走 `resolve_color(el, theme)`（修此前用 `Colors::new()` 导致主题色背景丢失）；`gradFill` 取各色标平均为一种代表色近似（真正的多段渐变渲染留后续）。③新增单测 `master_decor_shapes_extracted_but_placeholders_kept`、`gradient_background_averages_color_stops`。**验证**：`cargo test --workspace` = app 83 / core 88 / platform 57 / render **177（+8 ignored）** 全绿 0 failed；`cargo check --workspace --all-targets` 0 warning；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP）。**局限**：装饰只取顶层 `sp`（组合 `grpSp` 与图片装饰未纳入）；渐变仅平均成纯色；#4 更深的**形状几何(圆角/椭圆/箭头)+旋转**与 #1 PDF 连续纵向滚动未做（#3 doc 保留系统处理器）。
>

> 更新时间：2026-11-25 · **批 B（#2 PSD / #3 xls / #6 EPUB / #5 PDF 翻页预取）**（未发版，仍 1.15.5）：用户批准新增纯 Rust 依赖 `psd` + `calamine`（工作区 `Cargo.toml` 加 `psd="0.3"`、`calamine="0.38"`，`qlr-render` 引用）。①**#2 PSD**——`qlr-core/format.rs` `IMAGE_EXTS` 加 `psd/psb`、`is_image_magic` 认 `8BPS`；`qlr-render/image_view.rs` 新增 `render_psd`（`psd::Psd::from_bytes`→`.rgba()`，超 50MP 拒绝）与 `psd_dimensions`（读头 26 字节取 height[14..18]/width[18..22]），走 `render_scaled` 外层 `composite_over_black`（透明区仍按 #11 变黑）。②**#3 xls（老式 BIFF）**——新 `qlr-render/src/xls.rs`：`calamine::open_workbook_auto` 解析成 `SheetDoc`（`parse`/`layout`），`render/sheet.rs` 对 `ext=="xls"` 走该路径；`SHEET_EXTS` 加 `xls`；日期序列 1899-12-30 起还原（45000→2023-03-15）。③**#6 EPUB**——新 `qlr-render/src/epub.rs`：解 `META-INF/container.xml`→OPF→按 spine 逐章 XHTML 用 `html::layout` 排版成 `Canvas::Text`（章间空行、20k 行/64MB 上限）；`HTML_EXTS` 加 `epub`，归入 Html 族（不新增 Kind，保持 11 类不变量）。④**#5 PDF 翻页卡顿**——`qlr-app/render.rs prefetch_neighbor_pages` 预取窗口 `[+1,-1]`→`[+1,+2,-1]`（前看两页），缓解多页 PDF 连翻时跑在预取前面的冷渲染卡顿。**验证**：`cargo test --workspace` = **app 83 / core 88 / platform 57 / render 175（+8 ignored）全绿 0 failed**（新增 format 路由/PSD 合成/EPUB 解析/xls 日期等单测，EPUB 用现场 ZipWriter 造真实 mini.epub 夹具；PSD 无真实样本仅编译+单测、xls 依赖 calamine 未造真实 .xls；`cargo check --workspace --all-targets` 0 warning）。**未做（留后续）**：批 C 大工程未动——#4 pptx 形状几何(圆角/椭圆/箭头)+旋转、#1 PDF 连续纵向滚动（#3 doc 已定保留系统处理器兜底）；#5 仅预取窗口首改，多页实测剖析未完成。
>

> 更新时间：2026-11-25 · **批 A 快修：用户 11 条反馈之 #11 / #8 / #9 / #10(行列出选)**（未发版，仍 1.15.5）：用户一次性提 11 条预览器反馈（全文见 `docs/plans/feedback-2026-11-25-triage.md`）。本轮先做低风险快修四项：①**#11 PNG 透明区 0 填充**——根因 `paint_bitmap_at` 先把客户区刷白、`StretchDIBits SRCCOPY` 不看 alpha；新增 `qlr-render/image_view.rs` `composite_over_black()`，产出 BGRA 前把 A=0 像素 RGB 置 0、0<A<255 按 alpha 预乘黑底、A=255 不动（不改尺寸/不透明像素）；`render_scaled` 外包一层。实测 400×300 全透明底 PNG：透明区纯黑、红圆正常。②**#8 极端高图最小宽度**——`window/mod.rs:727` `natural_rect_raw` 加 `if width<MIN_WIDTH && ww>=MIN_WIDTH { width=MIN_WIDTH }`；`show.rs:window_size_for` 对 `Kind::Image && remembered.is_none()` 再把被 `media_window_size` 压薄的宽度抬回 `min_window_w()`（≤工作区）。实测 240×7200 长图窗口 240×1040、关闭按钮可见（旧版压成细针）。③**#9 缩放步长**——`input.rs wheel_zoom` 每档 1.25×→1.1×（右拖 `zoom_drag_target` 仍 1.25× 不变）；`scripts/smoke.ps1` 期望同步为 `1.00 -> 1.10`。④**#10 行/列号点选**——`window/sheet.rs` 新增 `pub enum HeaderHit{Row,Col}` + `pub fn sheet_header_at(...)`（与 `sheet_cell_at` 同坐标口径，把"落在表头=返回 None"改成返回点中行/列），`input.rs sheet_click` 前置：点列号条选整列、点行号条选整行（`sheet_sel` 设 0..末行/末列）。**验证**：`cargo build` dev 绿；`cargo test --workspace` = app 83 / core 87 / platform 57 / render 170 全绿 0 failed（各 +1 新单测：`image_extreme_tall_keeps_min_width`、`header_hit_selects_row_or_col`、`composite_over_black_handles_transparency`）；`scripts/smoke.ps1` 全过（tray SKIP=管理员环境）。截图 `target/shot-out/{transparent,tall}.png` 核验通过。**未做（留后续）**：#10 的"列宽命中偏差"与"非折行自适应行高"要真机复现再动。
>

> 更新时间：2026-11-23 · **修复滚动条拖动（全格式：pdf/docx/pptx/xlsx/md/toml/archive）· 1.15.5**：用户反馈上一版后"滚动还是拖不动"。真机截图+模拟鼠标定位根因——右侧滚动条仅 12px 宽，外层"拖边改窗口大小"热区有 8px（`resize_margin=max(scaled8,6)=8@96dpi`），`boot.rs` WM_LBUTTONDOWN 先判 `edges_at` 再判滚动条，致滑条中段（x=cw-6）被当成拖窗口，只有最内侧 4px 能拖。修复：新增 `chrome::scrollbar_drag_at(hwnd,lparam)`（命中区与绘制区同口径，表格用 `sheet_area` 扣标签栏），`on_chrome_click` 复用，`boot.rs` 在 `edges_at` 之前先调它（命中即 `scroll_drag`+capture+`apply_scroll_y` 并 return）。代价=可滚动格式不再支持右边缘拖宽（改左/上/下/角）。验证（`target/shot-scroll.ps1` 点击点=cw-6 滑条中点）：pdf 点轨道底→8/8、拖→6/8；md→第196514行/20万；toml→567-594/600；docx 连续流→1166-1196；xlsx 拖→200-228、点轨道中段正常。回归：`cargo build` dev 13.96s / release 33.73s 绿、clippy `-D warnings` 0、fmt 干净、`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 82/87/56 全绿 0 failed。版本 1.15.5。
>

> 更新时间：2026-11-23 · **修复+改进：设置页改两栏（左分类 + 右单页）+ 检查更新默认源（1.15.5）**：①**设置页显示问题**——旧版把所有分组拼成一张超长单栏，10 个分组把窗口撑到 1100+ 物理像素高，1080p 屏上底部（更新/窗口与启动/文件）被挤出屏幕且无法滚动。改为**左侧分类栏 + 右侧单页**两栏（参考 snow-shot / WindInput 的设置页范式，但不引它们的重 GUI 依赖，沿用本仓 `qlr-platform` 手绘）：`qlr-platform/src/window/settings.rs` 新增 `settings_sidebar_width()/settings_sidebar_item_height()/settings_sidebar_padding_top()`、`settings_title_height()`、`SidebarItem`、`paint_settings_two_pane`（整窗白底 + 左栏浅灰底 + 选中项浅蓝底+左侧品牌蓝强调条 + 右侧标题 Heading3 + 行）；`qlr-app/src/settings.rs` 由全局 `layout()` 大表改为 `Section{title,rows}` + `sections()`（全局/浏览/放大镜/鼠标/预览/性能/格式后端/更新/窗口与启动/文件 共 10 类），`Row` 去掉 Spacer/Header（改 `#[derive(Clone,Copy)]`），`Ui` 加 `section`，窗口固定 `sidebar(190dip)+560 × 430dip`（实测 766×446，1080p 屏内），`paint` 只画当前分类的行、左栏画分类，`on_click` 先判左栏切分类再判内容行。②**检查更新默认源**——原来 `update_manifest_url` 默认空（用户见到「尚未配置更新源」）；`qlr-core/src/update.rs` 加 `DEFAULT_UPDATE_URL="https://api.github.com/repos/Lovepeace-art/QuickLook-R/releases/latest"`，`Config::default().update_manifest_url` 设为它，`app/update.rs` 空值回落默认源（不再早退）。回归：`cargo build` dev/release 绿、fmt/clippy(`-D warnings`) 干净、`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 82/87/56 全绿 0 failed；截图核验默认页/切「格式后端」/切「窗口与启动」并点「窗口置顶」开关均正常。版本 1.15.5 三处同步。
>

> 更新时间：2026-11-23 · **出 1.15.5 测试包**：把 1.15.4 之后累积的新功能（滚动条修复、内置/保真后端、自动更新、崩溃诊断包、设置项补齐、自动重载）合成为 **1.15.5**，三处版本号已同步（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / README 下载文件名），`scripts\pack.ps1` 打出 `dist\qlrust-1.15.5-win64.zip`（exe 3.17 MB，FileVersion 1.15.5.0）。回归 app 84 / core 87 / platform 56 全绿、0 failed。
>

> 更新时间：2026-11-23 · **新功能：文件变更自动重载（`Config::auto_reload`，默认关）**：预览窗口可见时，每 800 ms 检查当前文件 mtime，变了就自动用 `show_preview` 重开（走完整预览管线，各格式一致）。首次看到某文件只记基线、不重载；关掉 `auto_reload` 时定时器空转。实现：`qlr-core/src/config.rs` 加 `auto_reload: bool`（默认 false，宽容反序列化）；`qlr-app/src/app/session.rs` 加 `TIMER_RELOAD=0x79`、`RELOAD_POLL_MS=800`、`State.reload_stamp: Option<(PathBuf,SystemTime)>`；`qlr-app/src/app/show.rs` 新增 `on_reload_timer()`（比对 mtime→`show_preview`）；`boot.rs` 启动 `start_timer(TIMER_RELOAD)` + WM_TIMER 分发；`settings.rs` 加「文件」分组「自动重载」开关。回归：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = **84/87/56 全绿、0 failed**（core +1）；clippy `-D warnings` 0、fmt 干净。局限：重载后回到首页（MVP，PDF 等翻页状态不保留）；800ms 轮询开销可忽略；默认关。
>

> 更新时间：2026-11-23 · **新功能：设置项补齐（窗口与启动：置顶 / 全局热键 / 内容缩放）**：把三个**早已有 `Config` 字段但设置页没暴露**的项补进设置——“窗口置顶”（`Config::topmost`，下一次打开预览起生效）、“启用全局热键”（`Config::hotkey_enabled`，重启后生效）、“内容缩放”（`Config::content_scale_percent`，点一下在 自动 / 100% / 125% / 150% / 200% 间换档，重启后生效）。纯 UI + 持久化，沿用既有行为（`show.rs` 的 `show_at(...,config.topmost)`、`boot.rs` 启动读 `hotkey_enabled` / `content_scale_percent`），不碰引擎、零渲染风险。`settings.rs` 加 `Row::Topmost/HotkeyEnabled/ContentScale` + `Ui` 三字段 + `open/create/layout/paint/on_click/save_and_close` 全套 + `content_scale_label`/`cycle_content_scale` 辅助 + 单测。回归：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = **84/86/56 全绿、0 failed**（app +1 内容缩放单测）；clippy `-D warnings` 0、fmt 干净。
>

> 更新时间：2026-11-23 · **新功能：自动更新检查（托盘提示 + 打开下载页，绝不静默自替换）**：启动时（默认开，24h 至多一次）与托盘「检查更新…」都会拉一份更新清单 JSON（`{version|tag_name, url|html_url, sha256?, notes|body?}`），发现更高版本就弹托盘气泡；用户点「检查更新」时若已发现新版本则用默认浏览器打开下载页，否则现场查一次并反馈「已是最新 / 清单解析失败 / 联网失败」。**不自动下载、不替换 exe**（in-process 渲染 + 目前无代码签名，静默自替换风险太高）。实现：`qlr-core/src/update.rs`（纯逻辑 `UpdateManifest::parse` / `is_newer` / `should_check` / `now_unix` / `ENV_UPDATE_URL`）；`qlr-core/src/config.rs` 加 `update_check`(默认 true) / `update_manifest_url` / `last_update_check` / `skipped_version`；`qlr-platform/src/net.rs`（手写 `winhttp` FFI 做 GET，1MB 上限、8s 超时；`ShellExecuteW` 打开网址——不引 `Win32_Networking_WinHttp` feature）；`qlr-app/src/app/update.rs`（后台线程查、进程内 `AVAILABLE` 缓存、`tray::notify` 提示）；`tray.rs` 菜单加 `CHECK_UPDATE`(104)「检查更新…」；`boot.rs` 启动 `startup_check` + `on_tray` 分发；`settings.rs` 加「更新」分组「自动检查更新」开关。清单地址默认空=惰性（正式发布需维护者填 `config.update_manifest_url` 或设 `QLRUST_UPDATE_URL`）。回归：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = **83/86/56 全绿、0 failed**（新增 core 5 + config 1 单测）；clippy `-D warnings` 0、fmt 干净。
>

> 更新时间：2026-11-23 · **改进：现场诊断包（崩溃 + 日志 + 配置 + 版本 + 显示/句柄 一键 zip）**：重写 `scripts/collect-diag.ps1`，除原有的显示信息/日志/GDI 句柄/7 问外，新增收集**崩溃现场**（`<data>\crashes\` 下的 `.dmp` + 同名 `.txt` 报告）、**配置文件** `config.json`（便携/安装两种位置）、**版本与系统信息**（exe FileVersion / OS / PS 版本），并把交互问答做成可选（`-NonInteractive` 跳过，适合自动化/agent 采集）。新增 `-OutDir` 参数指定输出目录（默认桌面），便于无桌面/沙盒环境测试。实测：`pwsh -File scripts\collect-diag.ps1 -NonInteractive -OutDir <dir>` 生成 zip，内含 `version.txt / display.json / app-1.log / crashes/*.dmp+*.txt / config-1.json / gdi.txt / answers.txt`。
>

> 更新时间：2026-11-23 · **新功能：格式后端「内置 / 保真」开关**（设置页新增「格式后端（内置 / 保真）」分组）：docx/pptx/xlsx/pdf 每类可单独选「内置」（QLRust 自渲染，默认、现状）或「保真」（交给系统预览处理器 `IPreviewHandler`，真排版但需装 Office、慢、占上百 MB）；另加「其他格式（未知）」开关决定无内置的长尾格式是否也试系统处理器。不新写渲染：`qlr-core/src/config.rs` 加 `BackendPref` 枚举 + `Config.backend_prefs: BTreeMap<String,BackendPref>` + `shell_for_unsupported`（`de_backend_prefs` 宽容反序列化，坏值跳过不炸配置）+ `BACKEND_KINDS` 清单 + `backend_pref/set_backend_pref/backend_summary`；`qlr-app/src/app/backend.rs` 加进程级 `PREFS: OnceLock<Mutex<RuntimePrefs>>`（`resolve` 在 UI/渲染/预热线程都会读，故不走会话锁；boot 每次 `Config::load` 后 `apply_config` 灌入），`resolve` 在该 kind 偏好 shell 且 `shellpreview::has_handler` 为真时抢在 Native 前返回 `&SHELL`（无处理器自动回退内置，无空白窗）；`boot.rs` 启动 + `on_settings_saved` 热更新两处 `apply_config`；`settings.rs` 加 `Row::Backend`/`Row::ShellUnsupported` 全套（Ui 草稿、layout、paint、on_click、save_and_close）。默认全内置=历史行为不变。回归：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = **83/80/53 全绿、0 failed**（新增 4 个单测）；clippy `-D warnings` 0、fmt 干净。注：保真是 opt-in 高保真出口，默认仍走 32ms/30MB 的内置路径。
>

> 更新时间：2026-11-23 · **修复滚动条：xlsx 拖不到底 + 全格式拖动频闪**：两处。①`crates/qlr-app/src/app/chrome.rs` `apply_scroll_y` 表格分支原用 `scroll_start_at(layout.below_chrome,…)`，而滑块长度/上限按 `sheet_area(&layout)`（扣了底部标签栏）算——口径不一致致滑块偏长、拖到底还差一截；改传 `sheet_area(&layout)` 对齐。`on_chrome_click` 的滚动条命中矩形对表格也改用 `scrollbar_rect(sheet_area(&layout))`，不再压到底部标签栏。②频闪根因=五类绘制入口 `paint_sheet`/`paint_page`/`paint_slide`/`paint_bitmap_at`/`paint_list` 原来"整窗铺底→BitBlt/直画→EndPaint，滚动条事后再用另一个 `GetDC` 补画"，两次上屏；改为给这些函数加末参 `overlay: Option<&dyn Fn(HDC,RECT)>`，把滚动条/目录叠进同一块内存 DC（或同一次 `BeginPaint`），整窗一次上屏（1.5.2 消侧栏闪的同款做法，见 CONVENTIONS #169/#179）。回归：`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 81/78/53 全绿、0 failed；clippy `-D warnings` 0、fmt 干净、`cargo build` 绿（注：qlr-render 4 个 media 用例因缺 `video-demo.mp4` 夹具环境性失败，与本改无关）。
>

> 更新时间：2026-11-22 · **修复 1.15.4 回归：图片"缩放/尺寸记忆"失效**：方案B 曾在 `window_size_for` 里对 `Kind::Image` 提前 `return`（客户区=真实像素 1:1），把后面的 `remembered` 尺寸记忆（1.0.14）与 `media_window_size` 比例锁定整个绕掉——用户放大图片、关掉再开又退回 100%。改为图片 `base` 仍用 `natural_rect_raw`（保 1:1 无白边）但不再早返回、继续走 `remembered` 夹取与比例锁定。新增单测 `image_remembers_user_zoom_size`；`cargo test -p qlr-app` **81 passed / 1 ignored**、clippy `-D warnings`/`fmt --check` 干净。
>

> 更新时间：2026-11-22 · **优化：文本重画零拷贝 + 折行缓存 LRU + 图片解码上限 50MP + PDF metadata 去重（**1.15.4 已发版**）**：`chrome.rs` 折行结果改 `Arc<Vec<String>>` + `RowText{Shared,Owned}` 逐行零拷贝（不再每帧逐行 `String::clone`、未命中不再整条克隆）；`wrapcache.rs` 满 512 由"整本 clear"改 `min_by_key(used)` 单条 LRU 淘汰（新增 `eviction_is_lru_not_whole_wipe` 单测）；`image_view.rs` `MAX_IMAGE_PIXELS` 100MP→50MP（整图解码峰值 600–800MB→300–400MB，堵住绕过 256MB budget 的缺口）；`render.rs` `request_render` 用一次 `file_stamp` 复用（新增 `frame_key_stamped`），PDF 每请求 metadata 3→1。回归：app 80 / core 78 / platform 53 / render 169 / plugin 4·7·11 全绿、clippy `-D warnings`/`fmt --check` 干净、release 47.8s。注：`crash::minidump_of_ourselves_is_written` 并行 workspace 偶发 flake、单跑必过（与本批无关）。
>

> 更新时间：2026-11-21 · **优化：表格自适应移出 UI 线程 + 极小图最小可读窗（**1.15.4 已发版**）**：`render::cached_sheet_fit` 按「表内容+字体度量」指纹缓存自动列宽/行高（LRU 8），渲染 worker 在交活前用 `PREVIEW_DPI` 预热，UI 线程只命中缓存——`real-monthly`（2.3 万格）首次 138ms→缓存命中 0.45ms、`big-20k`（16 万格截 6 万）350ms→3.2ms，打开/松手 resize 不再卡 UI。`window::natural_rect_raw` 恢复最小可读窗：极小图仍 1:1 物理像素、不 dpi 放大，但按短边等比抬到 240×160 口径（受工作区 86% 夹持），不再开成针眼/条状窗口。回归 `cargo test --workspace` 全绿（app 79 / core 78 / platform 53 / render 169）、clippy `-D warnings`/`fmt --check` 干净；新增 `image_tiny_gets_min_readable_window_preserving_aspect`。
>

> 更新时间：2026-11-21 · **图片预览白边（方案B：客户区=图片真实像素 1:1）+ 表格打开默认自适应列宽行高（**1.15.4 已发版**）**：图片不再按 DPI 放大/抬最小窗，绘制端对图片一律铺满（`paint_bitmap_at` 新增 `fill`），根治"某些图片四周白边"；表格打开时按绘制同款字体逐格量宽、只加宽不缩窄（单列上限 160px，含 wrap/表头格都参与量宽）、`wrap` 格（表头行除外）按最终列宽量高（单行上限 90px），复用 `SheetSizes.col_extra/row_extra` 通道。回归 `cargo test -p qlr-app` 78 全绿（含 2 个新图窗尺寸单测）、`clippy -D warnings`/`fmt --check` 干净、`--render` 四夹具 RENDER-CLI ok；真机 GUI e2e（`_bench/fit-check.ps1` 截图）已跑通：图片四边无白、表格数值全显无 `####`。
>

> 更新时间：2026-11-19 · **Markdown 目录栏"空白太大"根因修复 1.15.3**：真正的 bug 不是宽度参数，而是**绘制层把 `layout.toc`（已算好的面板矩形）又传回 `paint_toc`/`paint_toc_dc`，函数内部再调一次 `toc_rect` 二次收缩**——于是"预留宽度"和"实际画出的面板宽度"不一致：宽窗口下预留 30% 但只画出更窄的一块，中间就是那道空白（也解释了上一版"看着过窄/截断"，其实是二次收缩）。修法：①`chrome` 的 `paint_toc_dc`/`paint_toc` 改为传 `layout.below_chrome`（原始区域），让绘制与 `layout` 用**同一次** `toc_width_for` 求解，宽度严格一致；②`toc_width_for` 区间收紧为「约 22% 窗口宽、196..228px（`dpi::px`）」，贴着常见标题宽度、不再留大片空白。回归 `cargo test`（app 76 / platform 53）全绿、`clippy -D warnings`/`fmt --check` 干净。
>

> 更新时间：2026-11-19 · **Markdown 目录栏宽度修复 1.15.2**：用户反馈「带目录窗口的目录栏宽度定死过窄、标题被截断」。根因：上一版 `toc_width_for(area_width)=clamp(area*30%, 120, toc_width=200)` 把**上限钉死在 200px**，宽窗口下目录永远只有 200、长标题被 `…` 截断。改为**约 30% 窗口宽、下限 180、上限 360**（均 `dpi::px` 换算），宽窗口目录跟着变宽、不再定死；窄窗口仍有 180 底宽保证标题可读；`layout` 与 `toc_rect` 用同一 `toc_width_for`，正文起点与目录右边严格对齐。回归 `cargo test`（app 76 / platform 53）全绿、`clippy -D warnings`/`fmt --check` 干净。
>

> 更新时间：2026-11-19 · **连续滚动两处手感修复 1.15.1**：①**滚轮方向反了**——`qlr-app::input::flow_scroll_by` 原 `flow_y += notches*120`，而 `notches>0` 是滚轮往上（应“看上面的内容”），改为 `flow_y -= notches*120`，与文本/表格方向一致。②**顶栏悬停提示被内容遮挡**（“浮层沉底被挡”）——hint/toast 由 `paint_chrome` 画在顶栏下方、压在内容区上，连续滚动的白纸在其后绘制把它盖住；改为在 `qlr-platform::window::docx::paint_page` 与 `pptx::draw_slides_flow` **画完内容之后、BitBlt 之前**再 `paint_chrome` 补画一遍顶栏，使提示浮在内容之上。回归 `cargo test`（platform 53 / app 76）全绿、`clippy -D warnings`/`fmt --check` 干净。
>

> 更新时间：2026-11-19 · **docx / pptx 连续纵向滚动 1.15.0**：把 docx/pptx 从“整页翻转”改为**连续纵向滚动**（像 Word/PDF 那样多页上下连读）。做法：几何全在内存里、**只重画与视口相交的那几页/张**，所以内存基本持平、每帧开销与单页渲染同量级。平台层：`docx.rs` 删除 `page_transform`，新增 `docx_flow_geom(page_w,page_h,n,content)->FlowGeom`（pad=8、按内容**宽度**定单页缩放 `s=avail_w/page_w`、gap=16、`total`=页栈总高）、`pub fn docx_flow(doc,&content,view_y)->DocxFlow{total_h,view_h,first_page,last_page,top_page}`、`pub fn docx_page_offset(doc,&content,page)->i32`；`paint_page(hwnd,chrome,content,doc,view_y)` 重写为连续：把内容区裁剪后逐页 `top=pad+i*(ph+gap)-view_y`、跳过不相交页、白纸 + 裁页矩形 + 逐段/表格/图片绘制 + 页边框；pptx 同构（`pptx_flow_geom`/`pptx_flow`/`pptx_slide_offset`，`draw_slide_page`→`draw_slides_flow`，`paint_slide(...,view_y)`）。壳层：`State` 增 `flow_y/flow_total/flow_view`（像素）；`chrome::scroll_info` 对 Document/Presentation 按**像素比例**出滚动条，`repaint` 每帧算 `docx_flow/pptx_flow` 回写几何、只对可见页 `ensure_page_images/ensure_slide_images`（惰性解码只解当前页的图）；`apply_scroll_y` 按比例设 `flow_y`。输入：滚轮=像素滚动（一格约 120px）、PageUp/Down=按约一屏滚动、页码框=跳到该页顶（`flow_goto_page`）。`layout::reserves_scrollbar` 让 docx/pptx 多页时预留滚动条。回归 `cargo test`（core 78 / render 169 / platform **53** / app 76）全绿、`clippy -D warnings`/`fmt --check` 干净、`verify-docx` 24 PASS、`verify-pptx` 25 PASS。新增单测：`docx_flow_geom_fits_width_and_stacks`、`docx_flow_tracks_visible_pages`、`pptx_flow_geom_fits_width_and_stacks`、`draw_slides_flow_scroll_changes_content`（离屏 DIB：滚到第二张画面与第一张不同）。局限：docx/pptx 均为整篇一次解析（连续滚动只省绘制，不省解析）；滚轮按固定像素步进（无惯性/平滑动画）。
>

> 更新时间：2026-11-19 · **Office 优化②：pptx 原生图表（柱 / 折线 / 饼）自绘 1.14.0**：pptx 的 `p:graphicFrame` 内嵌原生图表（`ppt/charts/chartN.xml`）此前不还原（只画表），现改为进程内自绘。做法：`qlr-core::pptx` 新增 `Chart{kind,title,categories,series,number_format}` + `ChartKind{Bar,BarStacked,BarPercent,Line,Pie}` + `ChartSeries{name,values,color}` + `ChartShape`，`Shape::Chart`；`qlr-render::pptx::parse_graphic_frame` 无 `tbl` 时读 `c:chart` 的 `r:id`→slide rels→`pkg.read_optional(chartN.xml)`→`parse_chart`（按 barChart 的 `grouping` / lineChart / pieChart 分派，取 `c:ser` 的 tx 名 / cat 类目 / val 浮点 / `formatCode` / `spPr` 首色经主题解析，缺省调色板）；`qlr-platform::window::pptx::draw_chart` 画白卡片 + 标题 + 图例 + 网格坐标轴 + 分组/堆叠/百分比柱 / 折线（CreatePen+Polyline）/ 饼（GDI Pie）。真实 `real-deck-62mb.pptx`（55 页）解析出 **3 个原生图表**（如「1-7月销售额同比增幅情况」折线 4 系列 7 类目、「19年各段数销售增幅情况」柱 2 系列）。release 解析仍 ~55ms、无回归。回归 `cargo test`（core 78 / render 169 / platform 51 / app 76）全绿、`clippy -D warnings`/`fmt --check` 干净、`verify-pptx` 25 PASS。局限：只画柱/折线/饼，堆叠按正负累加，坐标轴标签与刻度简化，渐变取首色，SmartArt / 动画 / 切换仍不还原。
>

> 更新时间：2026-11-19 · **Office 优化①：图片懒解码（docx / pptx）1.13.0**：把 docx/pptx 的图片从“解析时全部解码”改为“解析时只记包内条目名 + 显示尺寸；首次绘制该页/张时才重开源 zip 读取并解码，解完缓存”。模型层 `ImageSlot` 由存 `bytes`（压缩字节）改为存 `part`（zip 条目名）+ `OnceLock<DocImage>`；`DocDoc`/`PptxDoc` 增 `source: Option<PathBuf>`（惰性解码时重开此文件）；`qlr-render::docx::ensure_page_images` / `qlr-render::pptx::ensure_slide_images` 在绘制前按“页/张”开一次 zip 批量解码（由 `qlr-app::chrome` 在 `paint_page`/`paint_slide` 前调用），平台层仍只读已解码 `DocImage`。**打开文件 = 只读元数据（≈0 图像内存 / 耗时）**；翻到某页才解该页的图，解过即缓存。release `--render`（模型占用 / 解析耗时 / 峰值常驻）实测：`image-heavy.docx` 13.8 MB·430–440 ms → **6.9 KB·1 ms**（峰值 36.4→**6.7 MB**）；`big-report.docx` 540.7 KB·7 ms；`cn-report.docx` 4.2 KB·1 ms；`real-proposal.pptx` 112 KB/8 ms → **53 KB/16 ms**（峰值 9.8 MB）；`real-deck-62mb.pptx` 417 KB/37 ms → **396 KB/52 ms**（峰值 13.1 MB，62 MB 演示不再全量驻留图像）。回归 `cargo test`（core 78 / render 168 + fuzz 1 + malformed 9 / platform 50 / app 76）全绿、`clippy --workspace --all-targets -D warnings` 与 `fmt --check` 干净、`verify-docx` 24 PASS、`verify-pptx` 25 PASS 未回归。局限：每翻到一页要临时开一次 zip（连续滚动时收益不如逐页翻明显）；PDF 不涉及。后续 Office 优化（②图表保真等）见计划 §11。
>

> 更新时间：2026-11-18 · **对比模式（多窗口 / 锁）1.12.0 落地（P0–P5）**：从“全局单窗单态”改成“按窗口会话”，忠实复刻 QuickLook 的“锁窗多开”。做法：`qlr-app::session` 去掉 `STATE/LINES/CONTENT` 三个全局单例，改 `Session{state,lines,content}` + 按窗口表 `SESSIONS` + 驱动窗 `DRIVER` + `thread_local CURRENT`；`with_state/get_content/set_content` 统一走 `resolve()`（363 个调用点零改动）；`wndproc` 入口用 `enter_session(hwnd)` 守卫，因此每个预览窗都有独立视图状态。锁 = `pin_current()`：把当前驱动窗标 `pinned`、停其“跟随选中项”，并**新建一个空驱动窗**（沿用上次位置）继续被空格驱动；旧（被锁）窗内容保留、可完整交互（滚轮/翻页/缩放/拖边/表格点选），因为它有自己的会话。输入路由：`on_wheel`/`on_hotkey` 先按 `preview_under_cursor()` 定位目标窗；热键钩子 `cursor_over_preview`/`foreground_belongs_to_preview` 改为遍历所有预览窗集合（`hotkey::set_previews`）。渲染回传：`RenderJob` 增 `target`，结果槽 `RESULT` 改按窗口分堆，worker 把结果 `PostMessage` 投给**请求它的窗口**并按窗口去重过期帧 → 被锁窗翻页/缩放的重渲染落回它自己，不串窗。关闭：`Esc`/`×` 关“光标所在预览窗”（驱动窗→隐藏复用、被锁窗→销毁注销会话）。按用户要求**先注释阴影**（`boot.rs` 不再建 shadow 窗、`State.shadow=None`）。回归 `cargo test --workspace` 全绿（app76/core77/platform50/plugin_api4/demo7/office11/render168/fuzz1/malformed9）、clippy `-D warnings`/fmt 干净；`verify-docx` 24 PASS、`verify-pptx` 25 PASS 未回归。多窗口手动验收矩阵见计划文档。新增 `scripts/verify-multiwin.ps1`（有桌面才跑 GUI 段）**9 PASS / 0 FAIL**，并新增 `--pin` CLI 入口（`ipc::Action::Pin`，GUI 无点击可脚本化）。**Office 相关优化**按用户要求排在本工作之后（见计划 §11）。方案见 [`docs/plans/compare-mode-multi-window.md`](../plans/compare-mode-multi-window.md)。
>

> 更新时间：2026-11-18 · **pptx 原生预览空白修复 1.11.1**：修复 1.11.0 交付后用户实测 `plugin-demo.pptx` 整页全白。根因是 `qlr-render::pptx` 的 `parse_xml` 返回合成 `#root`，而 `parse_rels` 在 `#root` 上直接找 `Relationship`（真正的 `<Relationships>` 是它的子结点）→ rels 恒空 → 占位符几何（slide→layout→master）与图片全部拿不到，每个 `sp` 落到兜底 1px 矩形、文字被挤成逐字竖排；另 `DEFAULT_SIZE_DPT` 误写 1800（应 180，OOXML `sz` 是百分之一磅）。已修 `parse_rels` 下钻与默认字号，并新增回归测试 `parse_rels_descends_relationships_root` 与离屏像素测试 `qlr-platform::window::pptx::draw_slide_page_renders_non_blank`。修复后 `plugin-demo.pptx` 3 页正常出字、31 页真实提案图片 19 张正常；`cargo test --workspace` 全绿、clippy/fmt 干净。
>

> 更新时间：2026-11-18 · **演示文稿（pptx）原生分页预览 1.11.0（P1 落地）**：pptx 从系统 `IPreviewHandler` 切到进程内原生渲染，做法与 docx / 表格一致。结构 = `qlr-core::pptx` 数据模型（幻灯片 + 形状：文本·图片·色块·表格，复用 docx 的 `Rect/Run/Line/Para/DocImage`）+ `qlr-render::pptx` 手写 OOXML 解析（`presentation.xml` 的 `sldSz` 定尺寸 1280×720；主题 `clrScheme` 解析 `schemeClr/srgbClr/sysClr` + lumMod/lumOff；占位符几何从 slide→layout→master 按 (ph type, idx) 补全；`sldIdLst` + rels 定页序；`p:sp/p:pic/p:graphicFrame/grpSp` 递归；文本 `a:r/a:rPr` run 级字号·粗斜体·颜色）+ `qlr-platform::window::pptx` 逐页 GDI 绘制（适配居中缩放、自有 14 档字体缓存、表格网格、图片 StretchDIBits）+ `Canvas::Presentation` 与翻页（PageUp/PageDown/滚轮/页码框；模型在手，翻页只改页码重画、不重新解析；`Kind::Presentation` 原生优先级高于系统处理器）。release 实测：31 页真实提案解析 **8 ms**，17 页 9 MB 演示 13 ms，62 MB 演示 **37 ms**；峰值常驻 ~8–12 MB；对照旧系统处理器路线冷启 ~718 ms / 常驻 130–300 MB。畸形/坏 zip 优雅失败（`RENDER-CLI FAIL`、退出码 3、无 panic）。回归 `cargo test --workspace` 全绿 + `verify-pptx` **25 PASS / 0 FAIL / 1 SKIP**。局限：动画/切换、图表(graphicFrame 内嵌图表)、SmartArt 不还原，渐变只取首色，图片一次性全解码（图多的演示偏慢），仅 pptx 原生（.ppt BIFF 与 ODF 仍走系统处理器）。方案沿用 docx 的「模型 / 解析 / 绘制 / 壳层」分层思路。
>

> 更新时间：2026-11-17 · **文档（docx）原生分页预览 1.10.0（P1 落地）**：docx 从系统 `IPreviewHandler` 切到进程内原生渲染。结构 = `qlr-core::docx` 数据模型（页/段落/行/run/表格/内嵌图/页眉页脚）+ `qlr-render::docx` 手写 OOXML 解析与分页排版（行宽用注入的纯度量 `approx_measure`，绘制端再按行矩形裁剪保证不溢出）+ `qlr-platform::window::docx` 逐页 GDI 绘制（自有 14 档字体缓存、表格、内嵌图、页眉页脚）+ `Canvas::Document` 与翻页（PageUp/PageDown/滚轮/页码框；模型在手，翻页只改页码重画、不重新解析；`Kind::Document` 原生优先级高于系统处理器）。release 实测：47 页报告解析 **8–10 ms** / 峰值常驻 ~11 MB，中文合同 1–2 ms / 8.7 MB，表格重文档 43 ms / 29.7 MB；对照旧系统处理器路线冷启 ~718 ms / 常驻 130–300 MB。畸形/坏 zip 优雅失败（`RENDER-CLI FAIL`、退出码 3、无 panic）。回归 `cargo test`（4 个 media 环境失败除外全绿）+ `verify-docx` **24 PASS / 0 FAIL / 1 SKIP**。局限：域/公式不计算、浮动图/文本框/首字下沉不还原、图片一次性全解码（图多的文档偏慢）、仅 docx 原生（pptx/.doc 仍走系统处理器）。方案见 [`docs/plans/docx-native-preview.md`](../plans/docx-native-preview.md)。
>

> 更新时间：2026-11-17 · **表格（xlsx）预览 1.9.x 冻结**：用户确认"暂时能用"，冻结不再加功能。1.9.0→1.9.4-fix2 共 8 个提交，原生渲染（2.3 万格解析 17.6ms、首帧 5+18ms、宿主 16MB）、拖表头调列宽/行高、标签栏切表、条件格式、单元格选中+Ctrl+C 复制、裸启动静默驻留+托盘可用。**阶段状态记录见 [`docs/dev/SHEET-1.9.x.md`](SHEET-1.9.x.md)**（已完成清单/回归基线/已知限制/解冻建议/docx·pptx 起点）。回归 `cargo test` **363 passed / 0 failed**、`verify-sheet` 13 PASS、`verify-office` 23 PASS。下一阶段：新窗口做 docx / pptx（docx 已于 1.10.0 落地，见顶部；余 pptx）。
>
> 更新时间：2026-11-17 · **双击即静默驻留 + 托盘可用（1.9.4-fix2）**：删掉上一版的启动提示卡片（用户要求零弹窗）；托盘 `0x80070005` 真因查明=**exe 被打了 Medium 完整性标签**（本机 Explorer 为 High，UIPI 拒 `NIM_ADD`），改 `High` 后 `令牌完整性=high` + `托盘图标已添加`。回归 `cargo test` **363 passed / 0 failed**、clippy/fmt 零输出。明细见 LOG / CONVENTIONS #172。
>
> 更新时间：2026-11-17 · **双击 exe 有可见反馈 + Ctrl+C 系统热键（1.9.4-fix）**：裸启动托盘可用弹气泡、不可用显示 520x190 提示卡片 3.2s 自动收起（`State::tip_mode` 走 `plain_doc`，无行号栏）；Ctrl+C 改 `RegisterHotKey(0x4C52, MOD_CONTROL, 0x43)`，光标不在预览窗时 `forward_ctrl_c()` 补发；多选拖选 + TSV 复制。回归 `cargo test` **363 passed / 0 failed**、fmt/clippy 零输出、`verify-sheet` **13 PASS**、`verify-office` 23 PASS、`smoke` 16 PASS·1 SKIP。明细见 LOG。

> 更新时间：2026-11-11 · **表格条件格式（色阶 / 数据条 / 条件红字）**：解析 `<dxfs>` 与 `<conditionalFormatting>`（`colorScale` 2/3 色线性插值写 `colors.bg`、`dataBar` 写 `Cell.data_bar` 比例、`cellIs` 8 个 operator + `dxf` 写 `colors.fg/bg`；跳过 expression/iconSet/top10），绘制端按格宽 × 比例画蓝色数据条并压在网格线之下。`verify-sheet` 新增条件格式三项，**13 PASS**。回归 `cargo test` **362 passed / 0 failed / 12 ignored**、fmt/clippy 零输出。明细见 LOG。

> 更新时间：2026-11-11 · **底部工作表标签栏（点标签切表）**：新增 `crates/qlr-platform/src/window/sheet_tabs.rs`（`sheet_tabs_height` / `paint_sheet_tabs` / `sheet_tab_at`，标签宽度按名字估、绘制与命中共用 `tab_rects()`）；`layout::Opts` 增 `tabs`、`Layout` 增 `tabs: RECT`，`from_below()` 从下边先切标签栏；`chrome.rs` 新增 `sheet_area()`（滚动条与滚动上限按“顶栏以下扣标签栏”算）；`input.rs` 新增 `sheet_tab_click` / `goto_sheet` 并接到 `WM_LBUTTONDOWN`。滚轮取舍按用户口径：上下滚 + Shift 左右滚。回归 `cargo test` **357 passed / 0 failed**、fmt/clippy 零输出。明细见 LOG。

> 更新时间：2026-11-11 · **表格列宽/行高可拖拽调整（视图内生效）+ 数值列不再误画 `####` + 竖直滚动条**：`qlr-core::sheet::Cell` 增 `numeric`（只有 `t` 缺省/`t="n"` 才是数值，文本放不下走溢出/硬裁）；`qlr-platform::window::sheet` 新增 `SheetSizes`（按列号/行号存**额外像素**，只影响本次预览、**不写回文件**）、`sheet_divider_at`（表头分隔线 ±4 px）、`sheet_header_size()`，几何换算与命中测试全部改走它；`qlr-app` 在 `WM_LBUTTONDOWN` 插 `sheet_resize_start`、`WM_MOUSEMOVE`/`WM_LBUTTONUP` 各插一条，`set_content` 清空；表格竖直滚动条按**像素**画（`sheet_scroll_info`/`sheet_scroll_max`，`frame()` 为其让宽）。回归 `cargo test` **357 passed / 0 failed**、fmt/clippy 零输出、`verify-sheet` **10 PASS**、`verify-office` **23 PASS**、`smoke` 16 PASS·1 SKIP。明细见 LOG。

> 更新时间：2026-11-10 · **表格（xlsx）改内置原生渲染，摆脱 Office 安装依赖**：新增 `Kind::Sheet`
> + `qlr-core::sheet` 数据模型 + `qlr-render::sheet` 解析器（手写 OOXML，`zip 2` 只开 deflate）+
> `qlr-platform::window::sheet` 绘制（灰底行列号表头随滚动、合并/冻结/边框/数字格式、只画可见行列）+
> `Canvas::Sheet` 第三变体与二维像素滚动（滚轮 Shift=横向、上下键一行）。实测：真实月复盘 xlsx（23,167 格）
> 解析 **17.6 ms**、`big-20k.xlsx`（160,008 格）**104.5 ms**、首帧 `SHOW 5ms`+`RENDER 18ms`、
> 宿主 WS **16.0 MB**（空载 10.0 MB）；对比系统处理器路线 xlsx 冷启 1083 ms / 常驻 130–300 MB。
> 回归 `cargo test` **357 passed / 0 failed / 11 ignored**、fmt/clippy 零输出、`verify-sheet` **10 PASS**、
> `verify-office` 23 PASS、`verify-layers` 14 PASS、`smoke` 16 PASS·1 SKIP。决策见 ADR-0011，明细见 LOG。


> 更新时间：2026-11-04 · **插件加载信任边界（安全加固第二刀）**：`plugins.rs` 的 `scan` 加“仅加载插件目录内真实文件（`canonicalize` 防符号链接越界）+ 单 DLL ≤ 64 MiB + 最多 64 个 + 文本输出 ≤ 64 MiB”边界，越界项记 `host.errors()` 不致命；新增 `oversized_dll_is_skipped` 单测。回归 `cargo test` **318 passed / 0 failed**、fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。明细见 LOG。
>
> 更新时间：2026-11-04 · **文档解析安全加固（P0）**：ZIP 中央目录 `cd_size` 加 64 MiB 上限 + 越界校验、
> 条目 10 万 / 文件名 4 KiB 上限；去掉 `Box::leak`（`BTreeSet<String>`）；图片整图解码 `MAX_IMAGE_PIXELS=100MP`；
> PDF 单页 `MAX_PAGE_PIXELS=50MP` / 边 20000。恶意/畸形输入优雅拒绝，正常文件行为零变化。回归 `cargo test`
> **317 passed / 0 failed**、fmt/clippy 零输出、verify-archive 11 / verify-pdf PASS / verify-mediashape 13 / smoke 16·1 SKIP。
>
> 更新时间：2026-11-04 · **原版对比复测 + 暂缓 pdfium sidecar（平台层收尾）**：崩溃探测 1004 例变异 PDF
> **0 次访问违例** → 暂缓 sidecar（ADR-0010 补「已评估并暂缓」，保留 `QLRUST_PDF_INPROC` 回退与四态状态机）；
> `README` 对比表按复测刷新、新增 `docs/dev/COMPARE-live-1.8.3-fix.md`。复测：QLRust 出窗 17/18、窗口出现均值 58 ms、
> 预览内存均值 37.5 MB、冷启动窗口 31 ms；原版 14/18、190 ms、722.4 MB、1085 ms。回归 `cargo test` **316 passed / 0 failed**、
> fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。明细见 LOG。
>
> 更新时间：2026-11-04 · **后端会话四态状态机（进程内）**：`SessionState{Idle/Active/Reclaiming/Crashed}`
> 挂到现有 `RenderTrack`/`Lease` 生命周期（begin→Active、end/abort→Idle、mark_hung→Reclaiming、
> heal_failed→Crashed、heal_succeeded→Active/Idle），只在真变化时打 `SESSION backend= state=` 日志；
> 不新增进程、不动热路径。补单测 `session_state_transitions_and_labels`。回归 `cargo test` **316 passed / 0 failed**、
> fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。ADR-0010 跟进。
>

> 更新时间：2026-11-04 · **ADR-0010 多进程决策 + 后端能力契约**：不做全面多进程；`PreviewBackend` 增
> `isolation()`/`interactive()` 元数据（Native/Archive/Plugin=InProc，Shell=SystemProcess/prevhost），
> 判挂日志带 `[后端id]`。新增 `docs/adr/0010-*.md`（可选进程外后端，首个且仅 pdfium 试点，另行批准）。
> 回归 `cargo test` **315 passed / 0 failed**、fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。
>

> 更新时间：2026-11-04 · **平台层收尾三件套（State.reset_for_hide / Canvas-Surface 对齐 / Markdown 排版快通道）**：
> ① `State::new` + `reset_for_hide()` 把 13 个瞬态清理由 `hide_preview` 收成一处，补单测；
> ② `Surface::from_canvas` 让 `State.surface` 以实际内容校准，与 `get_content` 对齐；
> ③ Markdown 排版加"纯文本行快速通道"（`QLRUST_NO_MD_FASTPATH` 可关），8 MB 合成 `layout` 全量
> **346 → 190 ms（−45%）**，`render_with(head,20万行)` 241 → 146 ms；逐字节等价有单测。回归 `cargo test`
> **314 passed / 0 failed**、fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。明细见 §55。
>

> 更新时间：2026-11-04 · **window.rs 纯搬家拆成 window/ 子模块（平台层完善第 6 项）**：把 3660 行的
> `qlr-platform/src/window.rs` 拆成 `window/{mod,shadow,text,settings,chrome,paint,scroll,audio,toc,bitmap}.rs`，
> 每块只多一行 `use super::*;`、函数体一字未改；`mod.rs` 剩 1381 行、最大子模块 `text.rs` 915 行。
> `verify-layers` 新增 §3b「platform 单文件 ≤ 1600 行」。回归 `cargo test` **312 passed / 0 failed**、
> fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。明细见 §54。
>

> 更新时间：2026-11-04 · **§7 第二刀 repaint 按 Surface 驱动（平台层完善第 5 项）**：`State` 新增 `surface`，
> `show_preview` 从 `backend::resolve` 写入，`repaint` 顶层通道改按 `Surface` 路由（List/ChildWindow/
> Bitmap/Text，运行时守卫保留），为后续接 office 轻型 / html 后端铺路。`fit_bitmap/plain_doc/reserve_bar`
> 三处逐格式呈现特例暂留 repaint（Surface 表达不了）。回归 `cargo test` **312 passed / 0 failed**、fmt/clippy
> 零输出、`verify-layers` **13 PASS**、`smoke` 16 PASS·1 SKIP、端到端 archive 11 / office 23 / media 15 /
> mediashape 13 全绿。明细见 §53。
>

> 更新时间：2026-11-04 · **§7 PreviewBackend 预览后端契约（第一刀，平台层完善第 4 项）**：「这个文件由谁来画」
> 从 `show.rs`/`render.rs`/`shell.rs` 三处重复枚举 `Kind` 收口到 `app/backend.rs` 的 `trait PreviewBackend`
> + `resolve`（四个零大小后端 Native/Archive/Shell/Plugin）。压缩包按扩展名优先（修掉"假 .zip 退化成文本"
> 的回归）。`shell_candidate` 删除。回归 `cargo test` **312 passed / 0 failed**、fmt/clippy 零输出、
> `verify-layers` **13 PASS**（新增 §2c）、`smoke` **16 PASS · 1 SKIP**；端到端 verify-archive 11 / media 15 /
> office 23 / mediashape 13。ADR-0009。明细见 §52。
>

> 更新时间：2026-11-04 · **§6-7 PaintBuffer 复用 + 每帧 GDI 计数**（平台层完善，第 3 项）：两条绘制通道
> 不再每帧 `CreateCompatibleBitmap/DC` 再销毁，改用线程本地、按尺寸复用的整窗离屏缓冲
> （`acquire/release/drop_paint_buffer`），收起预览即释放。A/B 实测（880×748、滚 10 次）：每帧绘制
> **3.13 → 2.54 ms**（省 ~0.59 ms / ≈19%），GDI 恒 **25**、无增长；新增 `QLRUST_NO_PAINT_REUSE` A/B 开关
> 与 debug 级 `PAINT <tag> gdi/user/ms` 每帧日志。回归 `cargo test` **307 passed / 0 failed**、fmt/clippy 零输出、
> `verify-layers` **12 PASS**、`smoke.ps1` **16 PASS · 1 SKIP**。明细见 §51。
>
> 更新时间：2026-11-04 · **折行量宽改 GetTextExtentExPointW**（平台层完善，第 2 项）：长段落每滚
> **量宽 243 → 30 次 + 适配 24 次**、折行 **5.1 → 3.3 ms**（真窗口实测，`longlines.txt` 6648 行 / 宽 756px）；
> 用 `GetTextExtentExPointW` 一次问"能放几个字符"替代 `log₂` 二分（`Measurer::fit_width_styled`、
> `wrap::push_wrapped_fit`）。**口径微调**：长 CJK 段落每行最多多填 1 字符（统一到线性口径，短行 / ASCII 不变），
> 新增 `fit_path_matches_linear_reference` 对拍。回归 `cargo test` **307 passed / 0 failed**、fmt/clippy 零输出、
> `verify-layers` **12 PASS**。明细见 §50。
>
> 更新时间：2026-11-04 · **§6-4 裸 Win32 收口（平台层完善）**（未发版）：app 层最后 6 处直接调用的
> `KillTimer / SetTimer / PostQuitMessage / TerminateProcess / GetCurrentProcess / GetTickCount`
> 全部收进 `qlr-platform::window`（新增 `stop_timers / post_quit / terminate_self / now_ms`），
> `app/mod.rs` prelude 不再再导出；`scripts/verify-layers.ps1` 新增「app 不直接调 Win32 计时/退出原语」
> 断言，分层断言 **11 → 12 PASS**。回归：`cargo test` **306 passed / 0 failed**、fmt/clippy 零输出、
> `verify-layers` **12 PASS · 0 FAIL**；纯重构、行为与热路径零改动。明细见 §49。
>
> 更新时间：2026-11-03 · **1.8.3-fix 批次四**（未发版）：`SLOWPAINT` 只覆盖真正的 GDI 绘制，
> "滚一下卡"却发生在折行上——所以先在绘制循环里补了折行计时与量宽次数，再用真窗口读数，
> 看到两处真问题：**量宽逐字符累加**（长段落文档每滚一格 1359 次 `GetTextExtentPoint32W` / 12.1 ms）
> 与 **每帧重复量同一批行**。前者改二分（243 次 / 5.1 ms，与旧线性算法逐字节对拍），
> 后者新加折行缓存（短行文档每帧量宽 29 → 5 次；长段落文档命中率 0，如实记）；
> 同一批还把 HTML 每行的 3–4 次分配压成一次（8 MB 首屏 87.1 → 62.9 ms）。
> 回归：`cargo test` **306 passed / 10 ignored**、fmt/clippy 零输出。明细见 §48；
> **200% 缩放视觉验收仍待用户真机**。
>
> <details><summary>1.8.3-fix 批次三（持锁贴帧 / 分层断言 / 内存总账 / HTML 词法，4 个提交）</summary>
>
> 更新时间：2026-11-03 · **1.8.3-fix**（批次三，未发版）：把结构评审里"先量过、还成立"的四项收掉——
> **视频帧改 `Arc` 共享、贴图移出 `STATE` 锁**（720p 一帧整帧克隆 579262 ns → Arc 克隆 12 ns），
> `with_state` 锁中毒不再静默哑火（289 处调用点统一取回继续）；**新增 `scripts/verify-layers.ps1`**：
> 11 条分层断言（`use windows::` 白名单 + 计数棘轮），`ARCH.md` 的分层描述按代码事实重写
> （render 其实依赖 windows，例外是 `media.rs` / `svg.rs`）；**三处缓存共用 256 MB 总预算**
> （源图档位 64 + PDF 页缓存 64 + 文档槽 256 原本是加法 ≈ 408 MB，现在一本账：
> `MEM used=100MB cap=256MB`，拿不到额度就不常驻）；**HTML 排版改流式词法**
> （不再先攒 96 万个 token：词法 38.1 → 10.2 ms，8 MB 首屏 120.7 → 87.1 ms，峰值少约 46 MB）。
> 评审 §6 十项逐条核对：§6-1/§6-2/§6-5 已过期、§6-8 实测不值得（空闲 30 s CPU 15.6 ms = 单核 0.05%）。
> 回归：`cargo test` **299 passed / 10 ignored**、fmt/clippy（含 `alloc-stats`）零输出；
> `smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**、`verify-media.ps1` **15 PASS**、
> `verify-layers.ps1` **11 PASS**、`verify-pdf.ps1`（100 MB 填充件）**PASS**。明细见 §47；
> **200% 缩放视觉验收仍待用户真机**。
> </details>
>
>
> <details><summary>1.8.3-fix 批次二（把"每次重来"的开销收掉，7 个提交）</summary>
>
> **1.8.3-fix 批次二**：JPEG 按解码档位缓存（滚一格不再重解码整张图；48MP 四档 367.6 → 78.1 ms、
> 4K 170.0 → 90.5 ms）；PDF 文档单槽缓存（一次预览原本读 3 遍 + 解析 3 遍，现在只读一次，
> `render_page` 3.22 → 1.25 ms）；Markdown 排版按预算早停（8 MB 首屏 356 → 16 ms）；
> HTML 隐藏元素一次扫描剥离（8 MB 预处理 145 → 8.8 ms；HTML 故意不早停，否则"全文共 N 行"不准）；
> 缩放内循环去掉逐字节边界检查（4K 一档 51.4 → 46.1 ms、48MP 100.6 → 71.2 ms）；
> `alloc-stats` 特性量帧级分配（冷帧 65.7 MB / 热帧 5.6 MB）；`bench.ps1` 补
> PeakPrivate / GDI-USER / 帧级分配三列 + GDI 泄漏判据 + `-Passes` 浸泡（4K 6 次开合 GDI 稳定 20）。
> 回归：`cargo test` 290 passed / 9 ignored、`smoke.ps1` 16 PASS · 1 SKIP · 0 FAIL、
> `verify-archive.ps1` 11 PASS、`verify-pdf.ps1` PASS。
>
> </details>
>
> <details><summary>1.8.3-fix 批次一（评审 7 项：收 5 项 + 自加 1 项，撤 1 项）</summary>
>
> **1.8.3-fix 批次一**：**扩展名不认识时的嗅探改成有界读**（`kind_for_path` 原本 `fs::read`
> 整个文件、只取前 512 B，GB 级 `.iso` 改名成 `.xyz` 就能把内存顶满）；**热键级 2 判据从死代码
> 变成真生效**（`GetFocus` 线程亲和、钩子线程恒 NULL，改用 `GetGUIThreadInfo` 的 `hwndFocus`，
> Win11 桌面 F2 就地改名不再吞空格），并补上钩子 stop 事件句柄的 `CloseHandle`；**压缩包目录前缀
> 只在新值时 `Box::leak`**（原本无条件 leak，连看 N 个压缩包进程内存线性涨）；**`PageCache` key
> 补文件戳**（mtime+len，预览中文件被覆盖后不再显示旧页，对齐 CONVENTIONS #112）；
> **`pack.ps1` 先生成 SHA256SUMS 再压缩**。评审建议的 `ShellPreview::close()` 的
> `std::mem::forget` 方案**没有收**——那个方法零调用点，`forget` 反而会漏掉
> `IPreviewHandler` 的 COM 引用。回归：`cargo test` **287 passed / 4 ignored**。
>
> </details>
>
> <details><summary>1.8.3 200% 缩放与空格偷按键</summary>
>
> **1.8.3**（2026-11-02）：**修好"Win11 200% 缩放下界面小一半"**——根因是窗口坐标是物理像素，而 30/24/15 这些几何量是照 100% 写的（顶栏只剩 15 DIP、正文 7.5 DIP）。17 个几何常量改成 DIP→物理像素的函数（161 处引用），字号表、PDF/图片的自然尺寸、预热线程一并换算；图片默认缩放 50% → 100%（老配置有 schema 1→2 迁移）。**空格热键不再偷按键**：修饰键改成精确匹配（`Ctrl+Space`/`Alt+Space` 不再被吞，`Shift+=` 单独放行），前台在输入文字时（桌面 F2 改名）直接放行；**收起预览时释放数字输入模式**（此前会一直吞数字键）。
> 回归：`cargo test` **264 passed / 3 ignored**、fmt/clippy 零输出、`smoke.ps1` 17 PASS（1 SKIP=管理员会话 UIPI）、**视觉基线 5 张截图与改前逐字节一致**（96 DPI 下必须零变化）。200% 视觉验收待用户真机。
> </details>
>
> <details><summary>1.8.2 图片/视频固定窗口大小</summary>

> **1.8.2**：**图片/视频不再能拖边改窗口大小**——看细节用滚轮缩放就够，窗口只在打开时按素材比例定一次（`resizable_kind()` + `resize_margin()` 返回 0 + `edges_at()` 短路，光标也不再变双向箭头）。最大化/外部改大小这类情况仍按"比例差 >2% 就等比居中"处理，不会把图拉变形。
> 回归：`verify-mediashape.ps1` **13 PASS · 0 FAIL · 0 SKIP**（图片 `640x390`、视频 `640x442` 拖边前后一致）、`verify-office.ps1` 23 PASS（docx/pptx 拖边仍能改大小）、`verify-archive.ps1` 11 PASS、`verify-media.ps1` 15 PASS、`smoke.ps1` 全过、`cargo test` **251 passed**、fmt/clippy 干净。
>
>
> </details>
>
> <details><summary>1.8.1 Excel 点选单元格 / 媒体比例锁定</summary>
> **Excel 预览里左键能点选单元格了**——真因是焦点只给到 Excel 的容器层 `EXCEL9`，画表格的 `EXCEL7` 从来没拿到 UI 激活；改成让处理器自己设焦点（`IPreviewHandler::SetFocus`），并且只能放到"输入同步呼叫退栈后"的定时器里调（`WM_ACTIVATE`/`WM_SETFOCUS` 里会被 `0x8001010D` 拒，`WM_MOUSEACTIVATE` 里会把这一次点击吃掉）。**图片/视频改成锁窗口比例**，**交给系统处理器的类型不再画文字占位页**。
> </details>
>
> <details><summary>1.8.0 改大小不留白边</summary>
> Office 预览改窗口大小不再留白边——把新矩形推到输入同步呼叫退栈后、**锁外**调 `SetRect`（持锁调用会把消息泵回自己的窗口过程 → 自等成 `Application Hang`），并把投影窗口也在 `WM_SIZE` 里同步（修"画框和阴影对不上"）。Office 交互回归：滚轮 / 横向滚动条拖动 / Shift+滚轮 全 True。
> </details>
>
> <details><summary>1.7.9 四类新预览</summary>
> 内置预览 4→8 类：音频（MCI）、视频（Media Foundation 逐帧）、SVG（D2D）、HTML（轻量排版）；图片改等比居中；修三处"点一下卡死/没反应"。`verify-media.ps1` 15 PASS。
> </details>
>
> <details><summary>1.7.8 焦点修复</summary>
> 点一下预览窗就把焦点交给处理器的内容子窗口 → Excel 滚轮/横向滚动条/Shift+滚轮立刻可用。
> </details>
>
> <details><summary>1.7.7 Excel 预览卡死</summary>
> `DoPreview` 之后紧跟的 `SetWindow`（OLE 就地激活对象）会让 Excel 自己等自己，进程
> `Responding=False`、只剩占位页、滚动条全废。改成"矩形在打开前算好 + 打开后不进 COM"，
> 就绪判断从"死等 400 ms"改成轮询"内容占满 50%"（Excel 实测 768 ms → 121 ms 就绪）。
> </details>


## 1. 一句话

**1.0.9 已交付**（用户九轮实测反馈全部修完）：内置四类（图片 / PDF / 文本 / Markdown）全部能预览，其余格式走插件（进程内 C ABI v1 + 示例插件）；
M6 硬化项全部落地——每用户安装器（免管理员、123 个扩展名关联、开机自启）、Win11 圆角/backdrop（Win10 静默降级为亚克力）、
可无人值守的基准脚本与预算门、318 例确定性变异 fuzz + 畸形输入回归、97 个合成样本 + 55 个真实文件全通过的样本矩阵、仓库 README 与四张截图。
`cargo test` 160 passed、`fmt`/`clippy -D warnings` 0、`smoke.ps1` 17 PASS + 1 SKIP、`bench.ps1` 无 FAIL、`sample-matrix.ps1` 100%。仓库处于可安全中断状态。

**M1 壳层 + 全局热键 + 选中项通道全部打通**：冷启动、单实例转发、亚克力无边框窗口、托盘、日志、配置、`WH_KEYBOARD_LL` 全局热键（带心跳自愈）、Shell 选中项读取（资源管理器多标签 + **桌面**）都已实现并实测通过。**唯一仍缺人工确认的是"真实手工按空格"（自动化按不出真空格，注入键被钩子自己过滤掉）。**

## 2. 里程碑

| 里程碑 | 内容 | 状态 |
|---|---|---|
| M0 | 可行性 + 同机对拍 + Rust spike | ✅ 完成（上级目录 `docs/bench-compare.md`、`spike/`） |
| **M1** | 壳层 + 热键 + 选中项（A1.0–A1.10） | 🟡 **代码全绿，差人工按键确认** |
| M2 | 三大高频族（图片/文本/PDF）+ 性能基准复测 | ✅ 完成（0.2.0，A2.0–A2.10） |
| M3 | 归档/代码/字体/CSV/DB 等 | 🟡 部分转内置（1.7.3 压缩包目录树、1.7.9 源码着色）；**字体仍是缺口**，其余走插件 |
| M4 | Office 走 `IPreviewHandler` + 视频 | ✅ 完成（1.7.4 Office 预览处理器 + PPT 翻页接管；1.7.9 视频画面 + 进度条，无声音） |
| M5 | 插件体系 | ✅ 完成（0.5.0，收窄为进程内 C ABI v1 + `plugins\*.dll` 扫描 + 示例插件） |
| M6 | 安装器/Win11 兼容/基准进 CI/安全/文档/样本矩阵 | ✅ **完成（1.0.0，见 §13）** |

## 3. M1 任务级进度（WBS A1.x）

| 编号 | 任务 | 状态 | 备注 |
|---|---|---|---|
| A1.0 | workspace 骨架 + release profile（LTO/panic=abort/strip） | ✅ | release exe 0.33 MB |
| A1.1 | 窗口类与预览窗（无边框/NOACTIVATE/TOOLWINDOW） | ✅ | `QLRust.PreviewWindow` |
| A1.2 | 亚克力材质（Win10 未文档化路径） | ✅ | `SetWindowCompositionAttribute` 动态解析 |
| A1.3 | 单实例 + 请求转发 | ✅ | 互斥体 + `WM_COPYDATA` |
| A1.4 | CLI（裸路径/Toggle/--show/--hide/--quit/--ping） | ✅ | 对齐上游 `App.xaml.cs:148-159` |
| A1.5 | 热键钩子 `WH_KEYBOARD_LL` | ✅ | 独立线程 + 30 s 心跳自愈 + 注入过滤 + 类名白名单；ADR-0005 |
| A1.6 | 选中项通道（Shell COM） | ✅ | 逐条枚举 `IShellWindows` + 同根匹配；**桌面走 `SWC_DESKTOP`（0.1.4）**；ADR-0006 |
| A1.7 | 托盘图标 + 右键菜单 + 气泡 + 双击开合 | ✅ 代码完成 | 自定义图标（0.1.3）；**0.1.5 查清 `0x80070005` 的真因：exe 放在 DSH 工作目录里会被打 Low 完整性标签**（坑 #29），启动日志加 `令牌完整性=`、失败时弹框说明 |

| A1.8 | 自研文件日志 + panic hook + 轮转 | ✅ | |
| A1.9 | 配置读写（JSON/原子写/钳制/便携目录） | ✅ | 新增 `hotkey_enabled` |
| A1.10 | 端到端冒烟脚本 | ✅ | `scripts/smoke.ps1` **15 项**（含渲染断言）+ `scripts/probe-selection.ps1` |
| A1.11 | 设置界面 | ⬜ 未开始 | |
| A1.12 | 自更新 | ⬜ 未开始 | |

## 3.1 M2 任务级进度（WBS A2.x）

| 编号 | 任务 | 状态 | 备注 |
|---|---|---|---|
| A2.0 | 格式注册表（扩展名 → 查看器类别） | ✅ | `crates/qlr-core/src/format.rs`，**308 个扩展名**，25 个 `Kind`，冲突按上游插件 `Priority` 裁决 + 人工 override；6 条单测 |
| A2.1 | `Viewer` trait + 渲染结果类型（Bitmap / Text） | ✅ | 新 crate `qlr-render`（不依赖 windows）；`Canvas::{Bitmap, Text(TextDoc)}`；ADR-0007 |
| A2.2 | 图片渲染器（解码 → 缩放 → BGRA） | ✅ | `image` 0.25（10 种格式）+ `thumbnail` 盒式缩放 + 就地 RGBA→BGRA；**4K 53–54 ms**、48MP 峰值待量 |
| A2.3 | 图片渲染器 A8.1（按显示尺寸缩放解码） | ✅ JPEG | `jpeg-decoder` DCT 域缩放（1/2^n）；48MP RenderMs 171→**66**、峰值 150→**12.8 MB**（已达 ≤60 MB 预算）；其他格式仍走整图解码 |
| A2.4 | 文本渲染器（编码探测 + 行切分 + 上限保护） | ✅ | BOM/UTF-8/UTF-16 探测 + 8 MB 读入上限 + 20 万行上限 + 单行 2000 字符上限；mmap 未做（8 MB 上限下收益很小） |
| A2.5 | 文本：滚动 + 可视区虚拟化 + 折行 + 大文件硬化 | ✅（0.2.0） | 滚轮/PageDown/↑↓ 滚动、只画可视区几十行、**自动折行（只算当前屏）**、PageDown 按折行后吃掉的实际原始行前进；未引入 `cosmic-text`（省 1–2 MB，见 CONVENTIONS #38） | 26 MB 文本 121,425 行，RENDER 21 ms、峰值 21.7 MB；折行夹具 300 行 → 每屏吃 8 行 |
| A2.6 | PDF 渲染（手写 PDFium FFI + 自备 `pdfium.dll`） | ✅ 渲染 / 翻页 / 页数 / 中文错误 | 200 页 PDF 翻页均值 6.3 ms、最慢 9 ms；坏 PDF 不崩 |
| A2.7 | worker 线程 + 代际号（丢弃过期帧） | ✅ | 常驻线程 `qlr-render`；`RESULT` 槽 + `WM_QLR_RENDER` + `render_gen`；ADR-0007 |
| A2.8 | 交互：缩放、平移、翻页、Esc 关闭 | ✅ 滚轮缩放（1.25×/格，最多 4 格）+ 键盘 +/-、拖拽平移 + 方向键、PageDown/PageUp 翻页、Esc 收起、点一下收起；页缩略图待做 | 放大后按目标像素重栅格化（`fit_scaled`）；826×1169 渲染 2–3 ms；滚轮/Esc 走 `WH_MOUSE_LL`/`WH_KEYBOARD_LL` 旁听 |
| A2.9 | 基准复测（对齐 `docs/bench-compare.md` 三项夹具） | ✅ | 见 `docs/dev/bench.md`：4K 67–86 ms / 48MP 190 ms / 文本 34 ms（感知） |
| A2.10 | `scripts/bench.ps1` 自动化 | ✅ | 自动找夹具 + 逐夹具重启常驻 + 采样峰值 RSS + 写 `bench-results.json` |

## 4. 当前实测指标（1.0.0 release，Win10 19045 / i5-12400F）

| 指标 | 值 | 预算 | 采集方式 |
|---|---|---|---|
| 分发体积 | exe **1,740,800 B（1.66 MB）**；dist 目录 **9.3 MB**（含 `pdfium.dll` 7.6 MB + 示例插件 104 KB）；zip **4,758,589 B** | exe ≤5 MB | `scripts/pack.ps1` |
| 壳层就绪（进程内到窗口+托盘+钩子） | **4–5 ms** | ≤20 ms | `scripts/bench.ps1`（日志 `壳层就绪 window_created=`） |
| 端到端冷启动（含进程创建） | **84 ms** | — | `scripts/smoke.ps1` |
| 空闲常驻内存 | **7.6–8.8 MB** working set | ≤10 MB | `scripts/bench.ps1` |
| 4K JPEG（8.3 MP）渲染 / 感知 / 峰值 | **32–35 ms / 50–69 ms / 17.5–18.1 MB** | 感知 ≤100 ms ✅ | 同上 |
| 48 MP JPEG 渲染 / 感知 / 峰值 | **58–70 ms / 73–83 ms / 16.7–16.8 MB** | 峰值 ≤60 MB ✅ | 同上 |
| 26.6 MB 文本（121,425 行）渲染 / 感知 / 峰值 | **18–30 ms / 37–50 ms / 26.2–37.1 MB** | 不 OOM ✅ | 同上 |
| 8 页 PDF 渲染 / 感知 | **7 ms / 36 ms** | — | 同上 |
| 200 页 PDF 翻页 | 均值 6.3 ms（最慢 9 ms） | — | 手工流程（`docs/dev/bench.md` §9） |
| 第二实例转交耗时 | 44 ms（含进程创建） | — | `scripts/smoke.ps1` |
| 样本矩阵通过率 | 合成 **97/97**、真实壁纸 28/28、真实文档 7/7 | ≥98% | `scripts/sample-matrix.ps1` |
| 单测 | **116 通过**（app 18 / core 28 / platform 11 / plugin-api 4 / plugin-demo 7 / render 41 / malformed 7） | 全绿 | `cargo test` |
| clippy / fmt | 0 警告 / 0 差异 | 0 | `cargo clippy --all-targets -- -D warnings`、`cargo fmt --all --check` |

对照 QuickLook 4.5.0：同机冷启动 ~1240 ms、常驻 96 MB、分发包 122.5 MB。

> **提醒（坑 #29）**：以上数字都要在**工作目录之外**的副本上量（`dist\`、桌面、`%LOCALAPPDATA%`）。
> 工作目录内的 exe 被 DSH 打了 Low 完整性标签，托盘与 Shell 选区必然 `0x80070005`，但**预览功能本身不受影响**。

## 5. 已知问题

1. **托盘图标在提权环境下不可用**（`Shell_NotifyIconW` → 0x80070005）。非提权正常；冒烟脚本 SKIP 而不是 FAIL。
2. **`WM_PAINT` 里每次绘制都写一行 debug 日志**（`wm=0x…`）。默认 info 级别不产生 IO；将来密集重绘要记得降级。
3. **没有 `wndproc` 级别的 SEH 兜底**：Rust panic 会被 hook 记进日志，但 FFI 层的访问违例只能靠事件日志排查（`DrawTextW` 空串那次就是这么查出来的）。`[计划]` A8.7 会加 SEH 兜底与 P99 看门狗。
4. **`state.visible` 与真实窗口状态可能不同步**：NOACTIVATE 窗口收不到 Alt+Tab / 任务栏关闭通知，只在 `WM_CLOSE` 时同步。
5. **热键不做"松手收起"**：当前是"按下触发 toggle"，QuickLook 是"按住 750 ms 出窗、松手消失"。短按语义差异待 M2 与产品形态一起定（钩子已能拿到 `WM_KEYUP`，只是没接）。
6. **选中项只在 Shell 系文件管理器与桌面上有效**（Explorer 含多标签、桌面；DOpus/Everything 通道未实现）。桌面依赖 `FindWindowSW(SWC_DESKTOP)`，进程刚起来时 Shell 可能未注册好，已做 3 轮 × 15 ms 重试。
7. **集成测试必须把 exe 复制到沙箱外**（工作目录内 exe 令牌被降 → Shell COM 0x80070005），见 CONVENTIONS 坑 #9。

## 6. 下一步（1.0.0 之后，按收益排序）

> 1.0.0 已交付，用户要求的四项（内置四类 / 插件体系 / M6 / 打磨）全部完成。下面是不在本次范围内、按收益排序的候选：

1. **人工确认 M1 Gate**（任何时候都能做，不阻塞开发）：选中 jpg → **真按空格** → 应出图片。
   自动化按不出真空格（钩子刻意过滤注入键），这是唯一需要人手的验收项。
2. **插件生态**：按 `docs/dev/PLUGINS.md` 把视频缩略图、Office、压缩包、字体、CSV/DB 等逐个做成插件；
   宿主侧只需新增"按扩展名扫描"的分发逻辑，核心不用改（ABI v1 已留好）。
3. **代码签名**：拿到证书后按 `docs/dev/RELEASE.md` §3 走一遍，SmartScreen 立刻转正。
4. **`A1.6` 兜底**：UIA `SelectionPattern`（200 ms 超时）+ 鼠标命中测试，覆盖 DOpus/Everything 之类非 Shell 管理器。
5. **折行质量**：字距调整 / 连字 / 双向文字（要引字体库，会破 5 MB 预算，需先决策）。
6. **PDF 页缩略图 / 文本 mmap**：体验向，非预算项。

## 7. 怎么验收当前状态

```powershell
cargo clippy --all-targets -- -D warnings   # 0 警告
cargo test                                   # 57 passed
cargo build --release
pwsh -NoProfile -File scripts/smoke.ps1 -Exe target\release\qlrust.exe     # 14 PASS + 1 SKIP
pwsh -NoProfile -File scripts/probe-selection.ps1                          # PASS（需要真实桌面会话）
```

期望：冒烟 15 项里 14 PASS + 1 SKIP（托盘，提权环境）；probe-selection PASS。任何 FAIL 都不要推进。

> `probe-selection.ps1` 会自己 `Start-Process explorer.exe "/select,<夹具>"`，需要交互式桌面会话；在纯 CI 环境跑不了（这也是它没进 CI 的原因）。








---

## 8. M2 收口（2026-10-30，0.2.0）—— 按用户要求在此停止

用户指令（m09431）：「做到 m2 后先停止后续进程」。因此 **M2 就是本次交付的终点**，
M3（音视频/归档/Office/3D）、M4、M5、M6 与插件体系**一律不启动**，除非用户明确要求继续。

### 8.1 M2 交付清单（全部实测）
| 能力 | 状态 | 关键数字 |
|---|---|---|
| 图片预览（10 种格式 + JPEG 缩放解码） | ✅ | 4K 渲染 41 ms / 感知 87 ms / 峰值 12.5 MB；48MP 77 ms / 95 ms / 12.3 MB |
| 文本预览（编码探测 + 折行 + 滚动 + 虚拟化） | ✅ | 26.6 MB 文本 RENDER 21 ms / 感知 53 ms / 峰值 21.7 MB；121,425 行 |
| PDF 预览（手写 PDFium FFI + 翻页 + 缩放 + 平移） | ✅ | 200 页 PDF 翻页均值 6.3 ms、最慢 9 ms |
| 交互（空格/Esc/滚轮/拖拽/方向键/PageDown） | ✅ | 滚轮一格 1.25×、拖拽 3 px 阈值、`NAV_KEYS` 只旁听不吞键 |
| 渲染线程 + 代际号 | ✅ | 常驻 `qlr-render` 线程，过期帧按代际号丢弃 |
| 单实例 / 托盘 / 亚克力 / 热键 / 选中项（含桌面） | ✅（M1） | 冷启动 50–85 ms、空闲 7.6–8.8 MB |
| 自动化验证 | ✅ | `smoke.ps1` 17 PASS + 1 SKIP；`cargo test` 75 passed；clippy 0 |

### 8.2 已知遗留（M2 范围内明确不做）
- 折行是朴素实现（字符/空格断行），无字距调整、连字、双向文字；`cosmic-text` 未引入。
- PDF 页缩略图未做。
- 文本 mmap 未做（8 MB 读入上限下收益很小）。
- `scripts/bench.ps1` 在「上一轮宿主还活着」时会把请求转交给老实例，导致 `FAIL(无 RENDER)`
  （2026-10-30 复现并加了 `--quit` 前置，但仍未彻底稳定）；**M2 的数字来自手工流程实测**，
  脚本修复留作 M2 之后的第一件事（见 CONVENTIONS #37）。
- A1.6 第三/四级兜底（UIA `SelectionPattern` / 鼠标命中测试）未做。

### 8.3 恢复工作的正确方式
1. 先读 `docs/dev/HANDOFF.md`（十分钟上手）。
2. 跑三条验证：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`，
   再跑 `scripts/smoke.ps1 -Exe target\release\qlrust.exe`（需要真实桌面会话）。
3. 读 `docs/dev/CONVENTIONS.md` 的 #1–#39 坑清单，尤其 #9/#29（沙箱外跑）、#30（FFI 借用缓冲）、
   #32（StretchDIBits 原点）、#37（基准脚本）、#38（折行宽度必须等于绘制宽度）、
   #39（工作区 exe 是 Low 完整性，测试夹具别写 `%TEMP%`）。

## 9. 0.3.0 方向变更：内置四类 + 插件扩展（2026-10-31，按用户要求）

### 用户要求（原话）
> m345先停止，去除掉对其他格式的支持，目前先主要支持图片、pdf、文本、md等4个格式，
> 把后边的m6跑完，把整个项目打磨完整，后续其他格式以插件的形式单独开发，支持到项目里

### 落地结果（代码已完成，文档本节记录）
- `crates/qlr-core/src/format.rs` 整文件重写：`Kind` = `Image` / `Pdf` / `Text` / `Markdown` /
  `Unsupported`（5 个）；扩展名表 308 → 约 150；新增 `all_extensions()`（文档与样本矩阵共用真值）；
  新增**内容嗅探兜底**（无扩展名/未知后缀时读文件头 512 B，认 PDF/位图魔数，否则按"无 NUL 且基本可打印"判文本）。
- `crates/qlr-render/src/lib.rs`：`viewer_for` 只留三臂；不支持时错误文案带插件提示。
- `crates/qlr-app/src/app.rs`：`Kind::Unknown` → `Kind::Unsupported`；占位横幅改成四类清单 + 插件提示。
- 验证：`cargo test` 77 passed、clippy 0、fmt 0；实机 `clip.mp4` → `kind=unsupported renderable=false`、
  `note.md` → `kind=markdown renderable=true`。

### 接下来的顺序（M6）
1. ~~Markdown 轻量排版~~ → ✅ **0.4.0 已完成，见 §10**。
2. 插件体系骨架：`qlr-plugin-api`（C ABI v1：`plugin_version` / `can_render` / `render` / `free`）+
   `<exe>\plugins\*.dll` 扫描 + 一个示例插件（演示接管 `.mp4` 之类的占位格式）+ `docs/dev/PLUGINS.md` + ADR-0008。
3. A6.1 安装器（per-user 免管理员）+ 卸载 + 文件关联 + 开机启动（可实测）。
4. A6.3 Win11 兼容（DWM 圆角/backdrop，失败静默降级到 Win10 亚克力）。
5. A6.4 修 `scripts/bench.ps1` 宿主生命周期 + 基准 JSON 进 CI；A6.5 畸形输入安全回归 + 简易 fuzz；
   A6.7 样本矩阵（每类 ≥20 个真实文件）；A6.6 README/截图。
6. 收口 1.0.0：版本三处同步、dist + zip + 校验和、`docs/dev` 全量同步、提交与交付。

### 明确不做（与用户指令一致）
- 音视频（LAVFilters 那条路）、Office（`IPreviewHandler`）、归档、字体、DB、PE/ELF、CHM、缩略图……
  一律不在内置范围；它们以插件形态回归。
- A6.2 代码签名：**没有证书**，只写文档说明（未签名 exe 会被 SmartScreen 提示）。

## 10. 0.4.0 Markdown 排版（2026-10-31）

### 成品
打开 `.md` 不再是"一堆纯文本"：`# 标题` 变大变金、围栏代码块等宽淡蓝且**围栏行不显示**、
`>` 引用变灰并带 `▎` 前缀、列表归一成 `•`、`---` 画成一条 40 字宽的灰横线。
长行也照常折行（按各自样式的字号量宽），滚动/翻页与纯文本完全一致。

### 实现要点（改哪了）
| 层 | 文件 | 改动 |
|---|---|---|
| 渲染 | `crates/qlr-render/src/markdown.rs`（新） | `layout()` 纯逻辑分类 → `(Vec<String>, Vec<LineStyle>)`；`render()` 复用 `text.rs` 的 8 MB/20 万行预算 |
| 渲染 | `crates/qlr-render/src/canvas.rs` | `LineStyle` 8 变体；`TextDoc.styles: Option<Vec<LineStyle>>`（纯文本为 `None`，零分配） |
| 平台 | `crates/qlr-platform/src/window.rs` | `TextStyle` / `StyledRow` / `paint_styled()` / `Measurer::width_styled()`；`paint_text` 退化为薄包装 |
| 壳层 | `crates/qlr-app/src/app.rs` | 带样式时逐原始行折行并记录每行样式；`to_text_style()` 是唯一转换点；`STYLED` 日志 |

### 设计取舍（为什么这么做）
- **两套样式枚举**（渲染 `LineStyle` / 平台 `TextStyle`）：渲染层不能依赖 windows（要跨平台单测），
  平台层不该依赖某个渲染实现。中间一次映射，两边独立演进。
- **行高仍固定 24 px**：`visible_rows()` / 翻页 / 虚拟化都按常量算，变行高会牵一发动全身；
  所以靠"字号 ≤18 + 字重 + 颜色"区分层级，而不是靠行高。
- **只用 `CreateFontW`、不引字体库**：零额外依赖（A8.5 的 exe 体积预算），失败退回系统 GUI 字体。
- **不做行内强调**（`**粗**`/`` `代码` ``/表格对齐/HTML）：那需要行内切片 + 分段绘制，
  收益小、风险大；真需要时由 CommonMark 插件接管（见插件体系）。

### 验证
- 实机夹具 `md-demo.md` → `kind=markdown renderable=true`、`RENDER gen=1 text bytes=639 ink=20`、
  `STYLED 屏幕 20 行（样式分布：h1=1 h2=1 h3=1 code=4 quote=1 list=3 rule=1 normal=8）`，
  与夹具逐项对上；截图 `_bench/md-styled.png`。
- `cargo test` **87 passed**（app 17 / core 22 / platform 8 / render 40）、`fmt` 0、`clippy -D warnings` 0。
- 新增单测：8 条 markdown 分类/截断/端到端；`LineStyle` 索引与声明顺序一致（上屏侧查表依赖它）。
## 11. 0.5.0 插件体系（2026-10-31）

### 成品
内置四类之外的一切格式，都可以由**一个 DLL** 接管。装法就是把 dll 扔进 `plugins\`：
```
qlrust.exe
pdfium.dll
plugins\qlr_plugin_demo.dll     ← 示例：接管视频扩展名，画色条占位图
```
按空格预览 `.mp4` 会走插件（`SHOW … plugin=示例插件：视频占位图`），
内置四类仍然走 Rust 实现（插件抢不走 `.png`/`.pdf`/`.txt`/`.md`）。

### 三层在哪里
| 层 | 文件 | 职责 |
|---|---|---|
| 契约 | `crates/qlr-plugin-api/src/lib.rs` | `QlrPluginInfo`/`QlrImage`、三个函数类型、`ABI_VERSION`、扩展名归一化 |
| 宿主 | `crates/qlr-core/src/plugins.rs` | 扫描/加载/校验/查表/渲染/拷贝/回收 |
| 派发 | `crates/qlr-app/src/app.rs` | `render_with_plugin()`；内置优先，插件补缺 |
| 示例 | `crates/qlr-plugin-demo/src/lib.rs` | 视频占位图（也是 PLUGINS.md 的模板） |

### 关键数字
- 插件 DLL 示例 **101 KB**；**主 exe 仍是 1.73 MB**（`libloading` 本来就在用，PDFium 就是运行时加载的）。
- 插件渲染 1190×669 实测 **2 ms**（含跨界拷贝 3.18 MB）。
- 单测 **104 passed**（新增 plugin-api 4 / plugin-demo 7 / core 6）。

### 设计红线（写死在这里，避免以后被"顺手改掉"）
- **内置优先**：插件只补 `Kind::Unsupported`，不允许覆盖四类内置。理由见 ADR-0008。
- **跨界数据一律拷贝**：插件分配 → 宿主拷贝 → 立刻 `free`。不做共享内存/引用计数。
- **坏插件不致命**：加载失败只记日志 + 占位文字提示，宿主照常启动。
- **严格 ABI 版本**：不等就跳过，不做兼容层。
- **进程内**：崩溃会带走宿主（已写入 PLUGINS.md 的"只装信任的插件"）。

### 顺手修的 bug
`SHOW … elapsed=` 原来用进程启动时刻算延迟，常驻实例上会报 `elapsed=6583ms`。
改成每次请求重置的 `State.request_started`，现在报的是真实的按键到出窗延迟（0–2 ms）。
## 12. 0.6.0 安装器 + Win11 观感（M6：A6.1 / A6.3）

### 成品
| 能力 | 入口 | 验证方式 |
|---|---|---|
| 免管理员安装 | `scripts/install.ps1` | 实跑：装到 `%LOCALAPPDATA%\Programs\QLRust`，`令牌完整性=high`、托盘 rect 正常 |
| 卸载 | `scripts/uninstall.ps1` | 实跑：进程、123 个关联、Capabilities、快捷方式、目录全清，无残留 |
| 文件关联 | 安装器自动注册 | `HKCU:\Software\Classes\QLRust.File` + `.png\OpenWithProgids` + `RegisteredApplications` |
| 开机启动 | `install.ps1 -Autostart` | `HKCU:\...\Run` 值 = `"<exe>" --hide` |
| 扩展名真值导出 | `qlrust.exe --list-extensions <文件>` | 输出 123 行，与 `format::all_extensions()` 一致 |
| Win11 圆角/backdrop | `qlr-platform::win11` | Win10 上静默失败并记日志（本机 `build=19045 圆角=false`） |
| 打包 | `scripts/pack.ps1` | `dist\qlrust-0.5.0-win64\` + zip 4.76 MB + `SHA256SUMS.txt` |

### 为什么安装器是 PowerShell 而不是 WiX/Inno
- 本机没有 Inno/NSIS，也不方便为一次性的 per-user 安装引入构建依赖；
- WBS 要求的是「per-user、免管理员、可卸载、能注册关联」，PowerShell 脚本能全部满足，
  而且**可测**：刚才那些验证就是脚本自己跑出来的；
- 代价：用户要装要敲一行 `pwsh -File scripts\install.ps1`。若以后要单文件 setup.exe，
  用 Inno 包一层即可，脚本可以原样复用（ADR 级别的取舍，暂不单开 ADR）。

### 装到 `%LOCALAPPDATA%` 之后的一个副作用（好的那种）
DSH 工作区里的 exe 会被打上 **Low 完整性**，托盘与 Shell 选区全被 UIPI 拒（坑 #29）。
安装到工作区外的目录后 `令牌完整性=high`、`托盘图标已添加 rect=(1683,1040)-(1707,1080)` ——
**这是本项目第一次在自动化里看到托盘真的注册成功**。以后要验托盘/UIPI 相关的行为，
用安装版而不是工作区里的 release。
## 13. 1.0.0 收口（M6：A6.2 / A6.4 / A6.5 / A6.6 / A6.7）

### 成品清单

| 项 | 落地物 | 实测 |
|---|---|---|
| A6.4 基准 | `scripts/bench.ps1`（重写）、`scripts/make-fixtures.ps1`、`scripts/bench-budget.json`、`scripts/bench-budget-ci.json`、`.github/workflows/bench.yml` | 10 项全 OK、exit 0；冷启动 4–5 ms；4K JPEG 35/69 ms；26.6 MB 文本 18–30/37–50 ms |
| A6.5 安全 | `crates/qlr-render/tests/malformed.rs`（7 条，含 318 例确定性变异 fuzz）、`docs/dev/SECURITY.md` | 全绿；顺手修掉 UTF-16 被误判二进制 |
| A6.6 文档 | 仓库 `README.md`（重写）、`docs/screenshots/preview-{markdown,image,pdf,text}.png`（1190×748）、`packaging/README.txt` | 新用户三步上手 |
| A6.7 矩阵 | `scripts/sample-matrix.ps1` + `scripts/make-fixtures.ps1 -Matrix` | 合成 97/97 = 100%（image 31 / text 24 / markdown 22 / pdf 20）；真实文件 28 张壁纸 100% + 7 个真实文档 100% |
| A6.2 签名 | `docs/dev/RELEASE.md` | 无证书，只做文档：SmartScreen 表现、SHA-256 核对、将来 Azure Trusted Signing / signtool 步骤 |

### 关键数字（release，1.0.0）

- exe **1,740,800 B（1.66 MB）**，`FileVersion 1.0.0.0`；dist 含 `pdfium.dll` 7,586,816 B 与 `plugins\qlr_plugin_demo.dll` 103,936 B；zip **4,758,589 B**。
- `cargo test` **116 passed**（app 18 / core 28 / platform 11 / plugin-api 4 / plugin-demo 7 / render 41 / malformed 7）。
- `smoke.ps1` 17 PASS + 1 SKIP（托盘 UIPI，提权会话固有限制）。
- 安装版实机：`令牌完整性=high`、托盘注册成功、插件 `loaded=1 extensions=8`、
  Markdown `STYLED 屏幕 30 行（h1=1 h2=2 h3=1 code=3 quote=1 list=6 rule=1 normal=15）`、`--quit` 后 `leftover: 0`。

### 为什么 bench 单独一条 workflow

`ci.yml` 只做 fmt/clippy/test/体积预算（分钟级）；`bench.yml` 要起真实 GUI + 生成夹具 + 跑三轮，
慢一个数量级，所以放独立 workflow（push master + 每周一 03:00 UTC + 手动触发），
门限用 `bench-budget-ci.json`（比本机预算再放宽约 2 倍）——它的职责是**拦住"慢一个数量级"的回归**，不是卡 5% 抖动。

### 遗留（都在"非目标"里，不是缺陷）

- 无代码签名证书（A6.2 已文档化）。
- 设置界面 / 自更新未做（WBS 里本就没有）。
- 折行无字距/连字/双向文字；Markdown 不做行内强调。
- M1 的"真实手工按空格"仍需人验（自动化注入键被钩子刻意过滤）。

## 14. 1.0.1 用户实测三缺陷修复

用户在 1.0.0 安装版上实测报了三件事，逐条修掉并发 1.0.1。

| # | 用户原话 | 真身 | 修法 |
|---|---|---|---|
| 1 | "文本按上下的时候会这样，翻页逻辑好像不对"（截图：两屏文字叠成糊） | `WM_ERASEBKGND => 1` + `InvalidateRect(..., bErase=false)` + `SetBkMode(TRANSPARENT)` ⇒ 没人刷底，旧字形留在客户区 | `paint_styled` 每次先 `FillRect` 刷 `TEXT_BACKGROUND_RGB`；行起点由"垂直居中"改 `rc.top + TEXT_PADDING_TOP`（居中会让行数一变整屏平移） |
| 1b | （同上，自动化测不出来） | `WM_QLR_WHEEL` 直接走 `wheel_zoom`，绕过"文本先滚" | 两条入口汇到 `fn on_wheel(delta)`：先 `scroll_text_by`，滚不动才缩放 |
| 1c | "一开就是裁切过的" | `show_preview` 不重置 `zoom`/`pan`，新文件继承上一个文件的缩放 | `with_state(|s| { s.zoom = 1.0; s.pan = (0,0) })` |
| 2 | "会抢文件的打开方式，直接变成预览" | 旧 `install.ps1` 默认就写 ProgID + `Applications\qlrust.exe` + **123 个扩展名 OpenWithProgids**；`-Default` 还写 `HKCU\Software\Classes\.<ext>` 默认值（**HKCU 优先于 HKLM**，实测 ShellExecute 直接拉起预览） | 默认**零关联**；`-Associate` 才登记候选（不写默认值）；`-Default` 必须配 `-Associate` 且先备份；每次安装跑幂等 `Clear-LegacyAssoc` 修复旧机器；装完自检并 `throw` |
| 3 | "我需要按原文件尺寸自适应打开大小" | 开窗尺寸固定按 `width_ratio/height_ratio`（0.62×0.72） | `qlr_render::natural_size(path, kind)`（图片读头部 `dimensions`、PDF 首页 `page_size` × 96/72）+ `window::centered_rect_px(work, w, h)`（夹在 `[240×160, 工作区×0.92]` 居中）；文本/MD 无自然尺寸，仍走比例 |

### 实测（安装版 / 便携版同一套夹具）

- 重影判定用"滚动一圈再滚回来，截图 `Ink` 像素必须精确回到原值"：15100 → 15183 → 15283 → **15100**；
  日志 `SCROLL 0 -> 12` → `12 -> 24` → `24 -> 0`。
- 开窗尺寸：`png_1920x1080.png` → `1766x956（原始 1920x1080）`；`pdf_8page.pdf` → `793x956（原始 793x1123）`；
  `note.md` → 比例 `1190x748`（无自然尺寸）。
- 滚轮 12 次（`wheels=12`）在文本上不再产生 `ZOOM` 日志。
- 关联：卸载摘除 123 条 OpenWithProgids + 2 条 MRU；默认安装后"扩展名默认值命中 0 / UserChoice 92 项前后一致"；
  `-Associate` 后只进候选（ProgID=True、OpenWithProgids=123、默认值命中 0）；双击链路 .jpg→照片、.pdf→Chrome、.md→Obsidian 全部保持原样。
- 关卡：`cargo test` **120 passed**（app 18 / core 28 / platform 14 / plugin-api 4 / plugin-demo 7 / render 42 / malformed 7）、`fmt` 0、`clippy -D warnings` 0。

### 顺手修的两个安装器缺陷（不是用户报的）

- 旧 `uninstall.ps1` 是 **UTF-8 无 BOM**，而 UninstallString 用 `powershell.exe`（PS 5.1 按 ANSI 读）⇒ 解析 5 个错误，
  "控制面板卸载"本就是坏的。两个脚本改为 **UTF-8 with BOM**，UninstallString 带 `-ExecutionPolicy Bypass`。
- 47 个扩展名（`.jpg .png .gif .tif .zip .7z .rar` 等）的 `HKCU\Software\Classes\.<ext>` 默认值是**空字符串**，
  会屏蔽 HKLM 的 `jpegfile`/`pngfile` 等登记。来源是第三方关联工具（`.7z/.rar/.cr2` 等 QLRust 从未支持过），
  **按"别动别人的"原则未清** —— 需要用户点头才动。

---

## 15. 1.0.2 窗口跟随内容与缩放（用户第二轮反馈）

> 用户原话：「左右的黑边还是很多，没有做到窗口自适应，而且窗口最大是有限的」→「窗口跟随图片的缩放而缩放」

### 成品

| 改动 | 位置 | 说明 |
| --- | --- | --- |
| `natural_rect` 取代 `centered_rect_px` | `crates/qlr-platform/src/window.rs` | 一次算统一 scale，保持宽高比；用满工作区（去 8% 余量） |
| `zoomed_rect` 新增 | 同上 | 内容尺寸等比夹进工作区；不设最小尺寸（缩小时窗口要真的变小） |
| `State.base` 新增 | `crates/qlr-app/src/app.rs` | zoom 的基准 = 开窗尺寸，不再是自然尺寸 |
| `set_zoom_to` 重写 | 同上 | 先按 `base × zoom` 改窗口，再按同一尺寸渲染；位图比窗口大时可平移看局部 |
| `clamp_render_size` 新增 | 同上 | 单帧渲染夹到 32 MP（128 MB BGRA），高倍缩放不吃爆内存 |
| `begin_request` 新增 | 同上 | 真实热键/鼠标路径也重置 `request_started`（修 `elapsed=27050ms` 假延迟） |
| `RenderRequest.upscale` 新增 | `crates/qlr-render/src/{lib,image_view}.rs` | 缩放时允许**放大渲染**（`fit_within` 原本 `scale.min(1.0)` 永不放大 → 原来"放大"只是裁剪一份原图） |

### 实测（1920×1080 / 工作区 1920×1040）

| 内容 | 1.00× | 0.80× | 1.25× |
| --- | --- | --- | --- |
| 800×1200 竖图 | 693×1040（零黑边，位图 693×1040） | 554×832 | 窗口夹到 693×1040，位图 866×1300（平移看局部） |
| 1920×1080 横图 | 1849×1040（16:9 精确贴合） | 1479×832 | 夹到 1849×1040 |
| PDF 793×1123pt | 734×1040 | 587×832 | — |
| 文本 / Markdown | 1190×748，不跟缩放（按行滚动，没有"自然尺寸"概念） | 不变 | 不变 |

关卡：`cargo test` 121 passed、`fmt` 0、`clippy -D warnings` 0。
新增坑：#52（夹尺寸必须一次算 scale）、#53（缩放基准 = 开窗尺寸）、#54（用户样本可能含隐私，别截屏演示）。
---

## 16. 1.0.3 鼠标交互重做（用户第三轮反馈）

> 用户原话：「删掉鼠标左键关闭的功能，以后用左键来拖动，来解决文件长的翻页下滑问题。在pdf里，滚轮用来上下滑动」
> 「pdf的缩放可以用鼠标右键拖动来实现」

### 交互契约（这是现在唯一真相，改之前先看 CONVENTIONS #55）

| 输入 | 文本 / Markdown | 图片 | PDF |
| --- | --- | --- | --- |
| 左键单击 | 无动作 | 无动作 | 无动作 |
| 左键拖动 | 按行滚动（攒够 24 px 滚一行） | 平移 | 平移 |
| 右键上下拖 | 忽略 | 缩放（60 px = 1.25×） | 缩放 |
| 滚轮 | 一格 3 行 | 放得下→缩放；放大后→上下滑动 | 上下滑动（1/4 屏/格），到页底继续滚→翻页 |

### 代码落点

| 改动 | 位置 | 说明 |
| --- | --- | --- |
| 删 `on_preview_click` + `Config.hide_on_click` | `crates/qlr-app/src/app.rs`、`crates/qlr-core/src/config.rs` | 左键不再关窗；配置项一并删除（不留"改了没效果"的开关） |
| `drag_residual` / `pixels_to_rows` | `crates/qlr-app/src/app.rs` | 拖拽滚动攒像素零头，慢速拖动也能滚 |
| `zoom_anchor` / `zoom_drag_target` / `on_zoom_drag_*` | 同上 | 右键上下拖 = 缩放，增量式、<2% 变化不重渲染 |
| `on_wheel` 重写 + `scroll_page_by` | 同上 | 返回 `(动了没, 顶到边界没)`，PDF 到边翻页、图片放得下才缩放 |
| `step_page` 里 `pan` 归零 | 同上 | 翻页后从新页顶端看起 |
| `WM_RBUTTONDOWN/UP` 两臂 | 同上 | `WM_MOUSEMOVE` 改走 `on_mouse_move`，右键优先分流 |

### 实测（`_bench/verify-input.ps1`：真鼠标事件注入 + 日志断言）

| 断言 | 结果 |
| --- | --- |
| 左键单击后窗口仍在、日志无 `HIDE` | ✅ |
| 左键拖动 200 行文本 → `SCROLL 0→1→2→3→4→5` | ✅ |
| 滚轮在文本上 → `SCROLL` 且无 `ZOOM` | ✅ |
| 右键上拖 150 px → `ZOOM 1.00→…→1.75`（渲染 725×1087→1211×1817） | ✅ |
| 放大后滚轮 → `VSCROLL pan.y 0 -> 260（内容 1816px / 窗口 1040px）` | ✅ |
| PDF 滚轮 → `PAGE 2/8`；放大后先 `VSCROLL` 再 `PAGE 3/8` | ✅ |

关卡：`cargo test` 124 passed、`fmt` 0、`clippy -D warnings` 0。
新增坑：#55（鼠标语义只有一处真相 + 拖拽必须攒像素零头 + 删开关要删干净）、#56（漏 import 的 `WM_*` 会变成绑定模式 → `unreachable pattern`）。

## 17. 1.0.4 拖动改成挪窗口 + 滚轮方向修正（用户第四轮反馈）

> 用户原话：「鼠标左键拖动对图片来说，应该是整个窗口在桌面的移动，不然只是针对里边的图片的话，会频闪。pdf的右键拖动同理。鼠标滚轮到文本/md的拖动放方向逻辑反了」

### 成品

| 输入 | 文本 / Markdown | 图片 | PDF |
| --- | --- | --- | --- |
| 左键拖动 | 按行滚动（内边距不变） | **整个窗口在桌面上移动** | 同左 |
| 右键上下拖 | 忽略 | 缩放（60 px = 1.25×） | 缩放（修掉抖动） |
| 滚轮 | 一格 3 行，**向上滚 = 看上面的内容** | 放得下→缩放；放大后→上下滑动 | 上下滑动，到边继续滚→翻页 |

### 三处根因

1. **频闪**：1.0.3 的拖动改的是"位图绘制偏移"（`pan_pixels`），每帧重画一整张位图，
   合成器在半成品上取帧 → 闪。改成 `window::move_by()`（`SetWindowPos` 带
   `SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE`），拖动期间零重绘。
2. **拖 90 px 只走 27 px**：`WM_MOUSEMOVE` 的 client 坐标与"窗口自己也在移动"互相抵消。
   改为 `window::cursor_pos()`（`GetCursorPos` 屏幕坐标），位移与鼠标 1:1（实测 90,70 精确）。
3. **滚轮方向反了**：1.0.3 写 `scroll_text_by(notches * 3)`，向上滚反而往下翻。
   改 `wheel_text_rows(notches) = -notches * 3`（纯函数 + 单测 `wheel_up_scrolls_towards_the_top`）。

顺手修的第四个：右键拖动缩放的锚点原来用 client y，缩放会改窗口位置（居中）→ 锚点漂，
表现为 `ZOOM 1.05 -> 0.87 -> 1.17 -> 0.91 …` 来回抖；锚点改屏幕 y 后单调 `1.00 → 1.75`。

### 代码落点

| 改动 | 位置 |
| --- | --- |
| `move_by(hwnd, dx, dy)` / `cursor_pos()` | `crates/qlr-platform/src/window.rs` |
| `drag_origin()`（屏幕坐标优先）/ `move_window_by()` / `wheel_text_rows()` | `crates/qlr-app/src/app.rs` |
| 删 `pan_pixels`（不再有人调） | `crates/qlr-app/src/app.rs` |
| 单测 `wheel_up_scrolls_towards_the_top` | `crates/qlr-app/src/app.rs` |

### 实测（`_bench/verify-input-104.ps1`：真鼠标注入 + 位置/日志断言）

| 断言 | 结果 |
| --- | --- |
| 图片左键拖 90,70 → 窗口位移 `90,70`，期间无 `RENDER`/`PAN`/`ZOOM` | ✅ |
| 文本左键拖动 → 有 `SCROLL`、窗口位置不变 | ✅ |
| 滚轮向上 → 行号 65 → 62；向下 → 62 → 65 | ✅ |
| PDF 左键拖 -80,50 → 窗口位移 `-80,50` | ✅ |
| PDF 右键上拖 150 px → `ZOOM 1.00 → … → 1.75`（单调，无抖动） | ✅ |

关卡：`cargo test` **125 passed**（app 21 / core 28 / platform 16 / render 42 + malformed 7 + plugin-api 4 + plugin-demo 7）、
`cargo fmt` 0、`cargo clippy --all-targets -- -D warnings` 0。
新增坑：#57（拖内容会频闪、拖窗口不会）、#58（自己在挪窗口时 client 坐标不能用，缩放锚点同理）。
## 18. 1.0.5 缩放保位 + PDF 缩放不卡 + 文本窗宽 + Markdown 真排版

> 用户原话：「图片：移动后再缩放，会回到初始打开的位置，要调整到不回到初始打开的位置。pdf：右键缩放的时候卡顿比较强，按逻辑来说应该是缩放窗口大小的，现在是缩放文档，再调整窗口。文本/md：默认窗口有点大，宽度设置成一个合适的数值吧，上下左右再调整就行，另外，md的预览，需要是渲染后的格式，不能是源码格式，每行左边再加一个行号方便定位，鼠标左键也需要一个拖动整个窗口的功能」

### 成品（1.0.5 起的交互）

| 输入 | 文本 / Markdown | 图片 | PDF |
| --- | --- | --- | --- |
| 左键拖动 | **整个窗口移动**（不再滚动） | 整个窗口移动 | 整个窗口移动 |
| 右键上下拖 | **按行滚动**（窗口不动） | 缩放 | 缩放（拖动期间只改窗口，松手才重渲染） |
| 滚轮 | 一格 3 行 | 放得下→缩放；放大后→上下滑动 | 上下滑动，到边继续滚→翻页 |
| 每行左侧 | **行号**（折行续行不带），宽度固定 64 px | — | — |

### 五处根因与改法

1. **缩放跳回中央**：`set_zoom_to` 用 `window::zoomed_rect(work, …)` 按**工作区**重新摆位置。
   改 `window::resize_around_center(hwnd, w, h)`（以窗口自身中心为锚点）+ `clamp_into` 推回工作区。
   实测：拖 120,80 后缩放，中心偏移 `0,0` px。
2. **PDF 缩放卡顿**：拖动每帧都 `request_render`，一页 PDF 几十毫秒 → 卡。
   改为拖动期间只改窗口 + 旧位图**拉伸**（`paint_bitmap_scaled`、`State.zoom_preview`），
   松手 `on_zoom_drag_end` 补一次渲染。实测 12 个 ZOOM 帧 → 1 次 RENDER。
3. **文本窗过大**：宽高都跟着屏幕比例（1080p → 1200×750）。改 `window::text_rect()`：
   宽度固定 `TEXT_WINDOW_WIDTH = 880`、高度仍按比例 → 880×748。
4. **Markdown 是源码**：`markdown.rs` 原来只去块级标记。新增 `inline()` 去掉全部行内标记
   （代码、强调、链接、图片、转义、HTML），新增表格与任务列表，新样式 `LineStyle::Table`。
5. **没有行号**：`StyledRow` 加 `number`，左侧 64 px 行号栏（`TEXT_GUTTER` 常数）。

### 代码落点

| 改动 | 位置 |
| --- | --- |
| `resize_around_center` / `clamp_into` / `text_rect` / `TEXT_WINDOW_WIDTH` / `TEXT_GUTTER` / `paint_bitmap_scaled` / `StyledRow.number` | `crates/qlr-platform/src/window.rs` |
| `State.scroll_anchor` / `State.zoom_preview` / `set_zoom_to(.., render)` / `on_zoom_drag_*` 分流 / 行号与表格上屏 | `crates/qlr-app/src/app.rs` |
| `LineStyle::Table`（COUNT = 9） | `crates/qlr-render/src/canvas.rs` |
| `inline()` / `table_row()` / `task_marker()` / 转义锁定 | `crates/qlr-render/src/markdown.rs` |

### 实测（`_bench/verify-input-105.ps1`）

见 LOG 1.0.5 的六行断言表：缩放保位 `0,0` px、PDF 12 帧 1 次渲染、文本 880 宽、
左键拖窗 `100,60`、右键滚动、Markdown `STYLED 15 行（h1=1 h2=1 code=1 list=2 rule=1 table=2 normal=7）行号栏=64px`。

关卡：`cargo test` **132 passed**、`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0。
新增坑：#59（缩放要用窗口中心当锚点）、#60（拖动期间不重渲染，只拉伸预览）、#61（行号栏宽度必须常数）。

## 19. 1.0.6 回退 + 黑边真修 + 放大镜（用户第五轮反馈后续）

用户原话：「我觉得需要回退到上一个版本，刚才的改动都没什么用，体验并没有变好，pdf的黑边依然存在，也别让拉伸窗口了。如果真的需要放大素材中的某部分细节，引入一个放大镜功能算了」。

### 现在的结论

- **上一版（拖边改窗口大小 / 放大上限=工作区）已整体回退**（`git revert f3b0b2e` → `9b7b9d7`）。
  拖边改窗口大小这个方向不再做。
- **黑边其实是 1 px 的深色细线**：PDF 开窗 `734x1040`、位图 `734x1039`（按页面比例取整），
  而居中绘制会丢那一行像素。修法是"位图不大于客户区就铺满客户区"，差 1 px 的拉伸看不出来。
- **放大镜**：按住 Shift 出现 220×220 镜头（放大屏幕像素，不重新渲染），Shift + 滚轮调 1.5×–8×，
  松开消失。图片与 PDF 都支持。

### 交互补充（与 1.0.5 一致的都保留）

| 输入 | 行为 |
| --- | --- |
| 按住 **Shift** + 移动鼠标 | 光标处出现放大镜（默认 3×），跟随移动 |
| **Shift + 滚轮** | 放大镜倍数 ±1（1.5×–8×） |
| 松开 Shift（或鼠标移出窗口） | 放大镜消失 |

其余手势（左键拖动挪窗口、右键拖动缩放/文本滚动、滚轮滚动、PageDown 翻页）与 1.0.5 相同。

### 代码落点

| 改动 | 位置 |
| --- | --- |
| `paint_bitmap_at` 铺满客户区 + 显式源矩形、`paint_bitmap_scaled` 铺满、`shift_down`、`LENS_RADIUS`、`paint_lens` | `crates/qlr-platform/src/window.rs` |
| `State.lens` / `State.lens_zoom` / `LENS_DEFAULT_ZOOM`+上下限 / `update_lens` / `lens_wheel` / `paint_lens_if_any` | `crates/qlr-app/src/app.rs` |

### 实测（`_bench/verify-lens.ps1` 10 PASS / 0 FAIL）

图片与 PDF 的底行/右列底色像素均为 0；`LENS 开 368x521 zoom=3.0×` + 边框 `(224,224,224)`；
Shift+滚轮 `4.0×` → `5.0×`；松开后 `LENS 关` 且边框 0 残留。
关卡：`cargo test` **132 passed**、`fmt` 0、`clippy -D warnings` 0、`smoke.ps1` 17 PASS + 1 SKIP。
新增坑：#63 位图差 1 px 要铺满、#64 放大镜放大屏幕像素而不是重新渲染。
## 20. 1.0.7 设置页 + 快捷键按类别分组 + 托盘菜单瘦身

用户原话：「把设置页完善一下，主要是快捷键相关的，按类别放好，你先做，我等会再调整，另外，右键显示预览那个东西可以删掉，没用」。

### 现在的结论

- **托盘右键菜单**：`显示预览` 已删（它没有明确的"显示什么"，点了常以为坏了）。现在是
  `设置…` / `关于` / 退出。
- **快捷键全部可改**：配置在 `config.json` 的 `hotkeys` 段（9 个字段），
  默认 `toggle=Space`、`close=Esc`、`page_next=PageDown`、`page_prev=PageUp`、
  `scroll_down=Down`、`scroll_up=Up`、`zoom_in==`、`zoom_out=-`、`lens_hold=Shift`。
  支持修饰键写法（`Ctrl+Space`），修饰键要求**完全相等**（`Ctrl+Space` 不会被 `Space` 抢）。
- **设置页**：托盘「设置…」或 `qlrust.exe --settings`。按类别分组：

  | 分组 | 内容 |
  | --- | --- |
  | 全局 | 打开/关闭预览、关闭预览 |
  | 浏览（预览打开时） | 下一页、上一页、向下滚动一行、向上滚动一行、放大一档、缩小一档 |
  | 放大镜 | 放大镜开关（按住） |
  | 鼠标（固定，不能改键） | 左键拖动 = 移动窗口、右键上下拖 = 图片/PDF 缩放、文本按行滚动、滚轮 = 滚动/翻页 |

  操作：点一行 → 直接按新键（`Backspace` 恢复默认）→ `Enter` 保存 / `Esc` 取消；
  保存后**立即生效**（写文件 → `WM_QLR_SETTINGS_SAVED` → 宿主重装钩子绑定），无需重启。

### 代码落点

| 改动 | 位置 |
| --- | --- |
| `keymap`（`Action` 8 个 + `Category` 2 个 + `Binding` + `Hotkeys`，12 条测试） | `crates/qlr-core/src/keymap.rs`（新） |
| `Config.hotkeys` + `sanitized()` + `summary()` + 3 条测试 | `crates/qlr-core/src/config.rs` |
| `Action::Settings`、`WM_QLR_SETTINGS_SAVED` | `crates/qlr-core/src/ipc.rs` |
| 绑定表 `BINDINGS: [AtomicU32; 8]`、`set_bindings`、`log_bindings`、钩子按绑定匹配 | `crates/qlr-platform/src/hotkey.rs` |
| 托盘菜单删 `TOGGLE`、`设置…` 可用 | `crates/qlr-platform/src/tray.rs` |
| `paint_settings` / `SettingsRow` / `SETTINGS_*` 常量 / `create_settings_window` / `set_client_size` / `center_on_work_area` / `show_foreground` / `key_down` / `modifier_state` | `crates/qlr-platform/src/window.rs` |
| 设置窗逻辑（布局、命中测试、改键、冲突检查、保存、`WM_*` 处理，4 条测试） | `crates/qlr-app/src/settings.rs`（新） |
| `open_settings` / `on_settings_saved` / `lens_down` / `startup_shows` 加 `Settings` / `--settings` | `crates/qlr-app/src/app.rs`、`crates/qlr-app/src/cli.rs` |

### 实测（`_bench/verify-settings.ps1` 10 PASS / 0 FAIL）

`--settings` 起窗（636×640、21 行、ink=13058，截图 `_bench/settings-107.png`）→ 点"打开/关闭预览"行 →
按 `F9` → `Enter` 保存：`config.json` 变成 `"toggle": "F9"`，
日志依次 `改键 打开 / 关闭预览 = F9` → `设置已保存 → …\config.json` →
`按键绑定：打开 / 关闭预览=F9 …` → `配置已热更新：… [toggle=F9 …]`，窗口自动关闭。

关卡：`cargo test` **151 passed**（core 26 / app 42 / platform 18 / plugin-api 4 / plugin-demo 7 /
render 47 / malformed 7）、`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、
`scripts/smoke.ps1` 17 PASS + 1 SKIP。

新增坑：#65 新增"启动就该看见效果"的命令要同步 `startup_shows`；#66 设置页行高常量必须绘制与命中
测试共用；#67 钩子回调里禁止写日志（300 ms 预算）；#68 `ipc::Action` 与 `keymap::Action` 同名要写全路径。

## 21. 1.0.8 白色主题 + 代码高亮 + PDF 页码条（用户第八轮反馈）

八条反馈一次做完。核心变化是**主题从深色翻成浅色**，于是"配色"这一层全部重排，
顺带把代码高亮、Markdown 块级底色、PDF 顶部页码条一起接上。

### 交互/观感对照

| 项 | 1.0.7 | 1.0.8 |
|---|---|---|
| 底色 | `#1A1A1A` 深灰 | **白 `#FFFFFF`**（文本/图片/设置页同底） |
| 正文色 | 近白 `#F0F0F0` | 近黑 `#202020`；标题蓝、引用灰、行号浅灰 |
| 图片开窗 | 工作区用满 | **工作区 × 0.86**（1920×1080 工作区上 1920×1080 图 → 1589×894） |
| 图片右键拖动 | 缩放 | **无动作**（不再缩放）；滚轮缩放保留 |
| PDF 缩小 | 目标尺寸直接渲染（糊） | 2 倍超采样后盒缩（清晰），24 MP 预算 |
| PDF 翻页 | 先写占位再渲染（闪） | 旧页留屏，新帧到位才刷 |
| PDF 顶部 | 无 | **`PDF · 第 n / m 页（滚轮或 PageDown 翻页）` 状态条（26 px）** |
| 文本/MD 行数 | 少算 padding → 最后一行被裁 | 29 行正文完整可见 |
| 源码文件 | 纯文本一行一色 | **仿 VSCode**：等宽 + 行号 + 关键字/字符串/注释/数字着色，不折行 |
| Markdown | 无块底色 | 代码块 `#F6F8FA`、引用块 `#F7F7F7` 整行底色 |
| 热键前台判定 | 只认 shell 类 | shell 类 **或** 本进程窗口（修"空格偶失效"） |

### 代码落点

| 文件 | 改动 |
|---|---|
| `crates/qlr-platform/src/window.rs` | `BITMAP_BACKGROUND_RGB=0xFFFFFF`；`TextStyle` 14 变体（新增 Keyword/Str/Comment/Number）+ 浅色配色；`Span`/`DocRow`/`paint_doc`（一行多段）；`paint_styled` 退化为单段包装；`HEADER_HEIGHT=26` + `paint_header`；`paint_bitmap_at/scaled` 增加 `header` 参数；`natural_rect` 加 `NATURAL_FILL=0.86` |
| `crates/qlr-render/src/code.rs`（新） | `CODE_EXTS` / `is_code` / `tokenize_lines` / `tokenize_line`（注释、字符串、数字、关键字，跨行块注释状态）/ `render`，7 条单测 |
| `crates/qlr-render/src/canvas.rs` | `Token`（5 类）+ `Span` + `TextDoc.spans` |
| `crates/qlr-render/src/lib.rs` | `pub mod code`；`TextViewer` 按扩展名分流到 `code::render`；新增 `CodeViewer` |
| `crates/qlr-render/src/pdf.rs` | `SUPERSAMPLE=2.0` + `SUPERSAMPLE_BUDGET=24MP` + `downscale_bgra` |
| `crates/qlr-platform/src/hotkey.rs` | `foreground_is_ours()`；Toggle/Close 分支改 `ours \|\| shell`；白名单补 4 个 shell 类 |
| `crates/qlr-app/src/app.rs` | `visible_rows` 扣 padding；`paint_code()`；`to_token_style()`；`line_bg()`；`view_size`/`set_zoom_to`/`show_preview` 的 PDF 内容区扣 `HEADER_HEIGHT`；`step_page` 不再写占位；`on_zoom_drag_start` 只对 PDF 缩放 |
| `crates/qlr-core/src/keymap.rs` | `+`/`=` 同一物理键，显示统一 `+`（日志不再出现 `zoom==/-`） |

### 验证

`cargo test` **158 passed**、`fmt` 0、`clippy -D warnings` 0、`smoke.ps1` 17 PASS + 1 SKIP。
实机 8 项逐条截图 + 日志确认（详见 `LOG.md` 的 1.0.8 条目与 `_bench/v108-*.png`）。

新增坑：#69 改主题会废掉判色脚本；#70 行数预算要扣 padding；#71 新内容没到别 invalidate；
#72 缩小清晰度靠超采样（要预算）；#73 一行多段要自己量宽推进；#74 热键判定要含本进程窗口。

### 附带修复：设置页在浅色底下的两处露馅

换白底重拍 `docs/screenshots/settings.png` 才看出来（深色底时都不显眼）：

- **底部提示行被裁半截**：`create()` 按 `layout().len()` 算高度，`paint()` 多画 2 行（空行 + 提示）。
  抽出 `EXTRA_ROWS`/`client_height()`，绘制与开窗同源，加单测 `client_height_covers_every_painted_row`（#75）。
- **说明行被空值列挤掉半句**：`paint_settings` 左列固定留 180 px 给值列，说明行没值也照留；
  改成"右值为空就整行给左列"。提示行配色从 `Rule`（浅灰）改 `Quote`（深灰），白底下才看得见。
- 截图改用 `PrintWindow`（`_bench/shot3.ps1`）——`CopyFromScreen` 会截到盖住窗口的别的程序（#76）。


---

## 22. 1.0.9 统一顶栏：目录 / 页码跳转 / 外部打开 / 滚动条

用户第九轮反馈（9 件事，原话见 `LOG.md` 1.0.9 条目）。核心变化是**顶栏从"只有 PDF 有的一条文字"
升级成所有格式共用的底层家具**，并明确"插件只能画在顶栏之下"。

### 交互对照（1.0.9）

| 输入 | 文本/Markdown | 源码 | 图片 | PDF |
|---|---|---|---|---|
| 顶栏黑底 | 有（标题） | 有 | 有 | 有（标题 + `1 / 8` 页码框 + ↗ + ×） |
| 点页码框 | — | — | — | 进入输入态，数字 + 回车跳页，Esc 取消 |
| 点 ↗ | 用系统默认程序打开该文件（悬停提示"在其他应用打开"） | 同 | 同 | 同 |
| 点 × | 关闭预览（与 Esc、再按空格等效） | 同 | 同 | 同 |
| 左侧目录 | Markdown 有（窗口宽 > 520 才显示）；点击跳转，高亮跟滚动 | — | — | — |
| 右侧滚动条 | 有（按行） | 有 | — | 有（按页） |
| 右键拖动 | 按行滚动 | 按行滚动 | 不能缩放（关了） | **不再缩放**（按用户要求） |
| 滚轮 | 逐行滚动 | 逐行滚动 | 缩放 | 页内上下滑 → 到边翻页 |

图片开窗默认 **50%**（`Config::image_zoom_percent`，设置页可改 10–400%），
顶栏/目录/滚动条都不占"内容像素"（`chrome_rects()` 与 `frame()` 统一扣）。

### 代码落点

| 文件 | 新增/改动 |
|------|-----------|
| `crates/qlr-platform/src/window.rs` | `Chrome`/`PageBox`/`ChromeButton`/`ChromeRects`/`chrome_rects`/`paint_chrome`；`ScrollInfo`/`scrollbar_rect`/`paint_scrollbar`/`scroll_start_at`；`TocItem`/`toc_rect`/`toc_item_rect`/`paint_toc`/`toc_item_at`；`natural_rect_scaled`；`open_external`；`paint_doc`/`paint_styled`/`paint_text`/`paint_bitmap_*` 全部接 `Option<&Chrome>` 与 content 矩形 |
| `crates/qlr-render/src/markdown.rs` | `TocEntry` + `outline()`（标题 → 目录项，`line` = 显示行下标） |
| `crates/qlr-platform/src/hotkey.rs` | `set_capture_digits()` + 钩子里的数字输入分支（放在注入过滤之前） |
| `crates/qlr-core/src/config.rs` | `image_zoom_percent`（默认 50，夹 10–400） |
| `crates/qlr-app/src/app.rs` | `State` 加 `hover_button/page_edit/scroll_drag/toc/toc_active`；`frame()`/`file_title()`/`scroll_info()`/`goto_page()`/`open_external()`/`finish_page_edit()`/`page_edit_key()`/`on_chrome_click()`/`apply_scroll_y()`/`update_hover()`/`paint_overlays()`/`toc_following()`；`repaint` 三个分支改走 chrome + content |
| `crates/qlr-app/src/settings.rs` | `Row::ImageZoom`/`Edit::ImageZoom` + `confirm_image_zoom()`（范围提示） |

### 验证

`cargo test` **160 passed**、`fmt` 0、`clippy -D warnings` 0。
实机：`_bench/verify-input-109.ps1` **9/9**、`_bench/verify-109b.ps1` **2/2**
（页码输入跳页、外部打开、目录跟随高亮、滚动条拖到底、图片 50%、PDF 右键不再缩放）。

新增坑：#77 叠层必须后画；#78 绘制入口必须带 content 矩形；#79 数字输入要借钩子且放在注入过滤前；
#80 目录高亮要跟滚动；#81 数字型设置项要给范围提示。

## 23. 1.0.10 不支持只响铃 / 拖边改大小 / 柔和投影 / 跟随选中项 / 顶栏可拖 / 阻止关闭

用户原话见 [LOG.md](LOG.md) 的 1.0.10 条目；六条按顺序落地，第三条（阴影）做过一次返工。

### 交互对照（1.0.10 新增/变更）

| 场景 | 1.0.9 | 1.0.10 |
|------|-------|--------|
| 选中不支持的文件按空格 | 弹窗显示占位文字（"暂无内置查看器"+插件目录） | **不弹窗**，响一声系统提示音；已可见的预览直接收起 |
| 窗口边框 | 无 | 客户区最外 1 px `#C8C8C8` 发丝边 + 窗口外 16 px 柔和投影 |
| 拖窗口边/角 | 无 | 6 px 热区，指针变 `↔ ↕ ⤡`；松手按新客户区重渲染 |
| 拖顶栏空白处 | 不动（只关掉页码输入） | 移动窗口（与拖正文一致） |
| 预览打开时切换选中文件 | 无反应 | 400 ms 内自动换成新选中的文件 |
| 顶栏「锁」按钮 | 无 | 点一次之后空格 / Esc 关不掉；**不能取消**；`×` 与托盘退出仍可关 |

### 代码落点

| 文件 | 新增/改动 |
|------|-----------|
| `crates/qlr-platform/src/window.rs` | `ChromeButton::Pin` + `Chrome.pinned` + `ChromeRects.pin`；`resize_to`/`window_rect`/`CursorKind`/`set_cursor`；`beep()`（`PlaySoundW`）；`start_timer`/`stop_timer`；`create_shadow_window`/`sync_shadow`/`paint_shadow`/`hide_shadow`；`paint_window_frame` 改单圈发丝边；`SHADOW_MARGIN`/`SHADOW_ALPHA`/`FRAME_HAIRLINE_RGB` |
| `crates/qlr-platform/src/hotkey.rs` | `foreground_is_shell()`（跟随轮询先看前台类名再动 COM） |
| `crates/qlr-app/src/app.rs` | `State` 加 `pinned`/`resize_edges`/`resize_from`/`shadow`；`ResizeEdges` + `edges_at`/`begin_resize`/`on_resize_move`/`finish_resize`；`close_blocked()`；`sync_shadow()`；`on_follow_timer()`；`show_preview` 提前拒绝 + 启定时器；`WM_TIMER`/`WM_SETCURSOR` |

### 验证

`cargo test` **163 passed**（app 30 / platform 19）、`fmt` 0、`clippy -D warnings` 0、exe **1,891,840 B**。
实机：`_bench/verify-input-1010.ps1` **13/13**（3 轮）、`_bench/verify-shadow.ps1` **SHADOW OK**
（阴影窗 912×780 对齐 880×748 预览窗，外侧到贴边亮度 255→171 的 16 px 渐变）。
## 24. 1.0.11 顶栏页码框与「锁」换位

顶栏右侧顺序（1.0.11 起）：**`页码框 | 锁 | ↗ | ×`**（1.0.10 是 `锁 | 页码框 | ↗ | ×`）。

- 只改了 `crates/qlr-platform/src/window.rs` 的 `chrome_rects()`：`pin` 贴 `external` 左侧，
  `page` 在 `pin` 左侧留 10 px，标题右边界取 `rects.page.left - 12`。
- 单测改名并加固：`chrome_rects_place_page_box_left_of_the_pin_button`（断言 `page <= pin == external <= close`、
  按钮等宽、页码框宽 `PAGE_BOX_W` 且上下各留 5 px）。
- `_bench/verify-input-1010.ps1` 的"点锁"坐标同步改成 `external.left - 38`，13/13 仍全绿。
## 25. 1.0.12 修"缩小后外面多一圈灰框"（投影没跟缩放）

- 根因：`sync_shadow()` 只在显示/拖动/拖边时调用，**缩放改窗口尺寸这条路漏了**；
  阴影保持老尺寸 ⇒ 中心不变、四边均匀露出灰边。
- 改法：`set_zoom_to()` 末尾补 `sync_shadow()`；`repaint()` 开头兜一次（尺寸不变时只是一次 `SetWindowPos`）。
- 验证：`_bench/verify-zoom-shadow.ps1` **4/4**：`795x477 → 636x388 → 509x316`，
  阴影始终 `= 预览窗 ±16`。

## 26. 1.0.13 窗口位置记忆

- `Config.window_pos: Option<(i32, i32)>`；`remember_position()` 在显示/拖动/拖边/缩放后捕获，
  `persist_position()` 只在收起与退出时写 `config.json`。
- 开窗时：窗口已开 → 用当前位置；否则用存档；再否则居中。落点统一过 `window::clamp_into`（改成 `pub`）。
- 验证 `_bench/verify-pos.ps1` **8/8**（拖到 702,386 → 收起 → 重开仍在 702,386；换文件不跳位）。

## 27. 1.0.14 窗口尺寸记忆（按格式分开）

- `Config.window_sizes: BTreeMap<String, (i32, i32)>`（键 = `format::Kind::name()`，值含顶栏）、
  `window_size_for()` / `set_window_size()`；`sanitized()` 丢掉 0/负数/超大值。
- `remember_size()` 只在**用户改过尺寸**的路径调用（`finish_resize` / `set_zoom_to`）；
  `show_preview` 优先 `last_sizes`（本次会话）→ `config.window_sizes`（上次落盘）→ 按内容算。
- `persist_position()` 现在同时比对位置与尺寸，任一变化才写 `config.json`。
- 验证 `_bench/verify-size.ps1` **9/9**（图片 955×477 记住、PDF 631×924 各自独立、缩小后 764×388 也记住）。

## 28. 1.1.0 投机预渲染（窗口收着时先画好）

### 为什么做
1.0.14 实测：按空格到出图 16–20 ms（4K/8MP 图），其中绝大部分是"解码 + 缩放 + 建位图"。
用户按空格的**前一步**永远是在资源管理器里点中一个文件，那个信号我们看得见
（1.0.10 的跟随选中项已经在用），于是可以提前把那**一张**画好。

### 三档（设置页 → 性能 → 投机预渲染，点一下换档）

| 档 | 行为 | 适用 |
|---|---|---|
| 关 | 完全不预热；计时器只在窗口可见时跟随选中项 | 不想有任何后台开销 |
| **自适应（默认）** | 只在"最近 5 分钟内真的按过空格"时预热 | 日常 |
| 总是 | 只要前台是资源管理器且单选就预热 | 长时间连续看图 / 演示 |

### 六道闸门（按"便宜的先过"排序）
1. 前台是资源管理器（`hotkey::foreground_is_shell()`，省掉 COM 查询）；
2. 单选（多选不猜，框选一堆时"他会看哪个"是随机的）；
3. 两拍稳定（同一候选连续两次 400 ms 轮询才动手，按住方向键扫文件时不抢 CPU）；
4. 按类型预算：图片 ≤ 20 MP、文本 ≤ 8 MB、PDF ≤ 30 MB；
5. 自适应档额外要求"最近 5 分钟按过空格"；
6. 单槽 + **算前算后各查一次**"还要不要"（算完已过时就丢弃）。

### 关键取舍
- **独立线程 `qlr-prewarm`**：预热绝不能堵住用户真要看的那一帧（复用渲染线程的话，一次 48MP 预热会让用户等 60 ms）。
- **只留一个槽**：用户选中的永远是"那一个"，多槽等于把内存花在用不到的文件上。
- **插件渲染一律不预热**：插件是第三方代码，不该在"用户没要求"时跑。
- **`window_size_for()` 让开窗与预热共用同一套尺寸算术**：两边一漂移，预热就永远打不中槽。
- **计时器常驻**（启动即开、`hide_preview` 不再停）：它同时承担"可见时跟随"与"收着时预热"。
- 超预算的日志只在**换文件**时记一行，否则一直选中的大文件会把日志刷满。

### 实测（`_bench/verify-prewarm.ps1` / `_bench/measure-prewarm.ps1`）

| 项 | 结果 |
|---|---|
| 8MP JPEG 首帧 | 无预热 **20 ms** → 命中 **0–1 ms** |
| 预热自身耗时 | 8MP JPEG 20 ms、8 页 PDF 3 ms（都在窗口收着时做） |
| 常驻增量 | Private **+2.3 MB**（795×477 画布 1.5 MB + 行索引） |
| 空闲 CPU | 6 s 增量 0.02–0.05 s（自适应档、前台非资源管理器） |
| 关档对照 | 日志里完全没有 `PREWARM` 行，也无命中 |
| 超预算 | 16 MB 文本、48MP 图片 → 跳过（不预热） |
| 内存口径 | 对比要看 **Private**：`WorkingSet64` 会把用过的 dll 页面算进来（pdfium 7.2 MB） |
## 29. 1.2.0 稳定性硬化（渲染超时/取消 + 崩溃兜底 + 长稳压测 + fuzz）

按计划书三期做，目标是"用户怎么折腾都不会整窗卡死、崩溃也留得下证据"。

### B1 渲染超时与取消

| 机制 | 实现 | 目的 |
|---|---|---|
| 取消信号 | `qlr-render::cancel`（`cancel / reset / checkpoint`，进程级 `AtomicBool`） | 新的请求进来时，让**正在跑**的旧活尽早退出 |
| 检查点 | 图片（入口 + 解码后）、PDF（入口 + 缩放前）、文本 / Markdown / 源码（入口 + 解码前） | 多阶段渲染可以在阶段之间刹车 |
| 看门狗 | 250 ms 轮询的 `WM_TIMER`；超过 **3 s** 记 `RENDER 超时`、打印取消提示、只把**占位文字**换成"超过 3 s，正在请求取消" | UI 线程永不阻塞，窗口始终可关/可换文件 |
| 排队丢弃 | 渲染线程一次只做最新任务（`try_recv` 排空，记 `RENDER 丢弃 N 个排队任务`） | 连按方向键扫文件时不做无用功 |
| 边界（诚实说明） | 单次 FFI 调用（`FPDF_RenderPageBitmap`、`image` 一次解码）中途打断不了 | 检查点只能缩短"多阶段"的等待，做不到"随时中断" |

### B2 崩溃兜底 + minidump

- `qlr-platform::crash`：`install_hook()` 在启动时**第一件事**安装（先把旧的简易 hook 删掉——它会把带 minidump 的那个覆盖掉）。
- 崩溃时写两份证据到 `<data>\crashes\`：`crash-<时间戳>.txt`（banner / 时间 / 线程 / 位置 / 消息 / 回栈）与 `.dmp`（`MiniDumpWriteDump`，Normal + ThreadInfo）；同时把 `PANIC: …（dump=true）` 写进日志。
- 下次启动 `report_previous_crash()` 打一行 `上次运行发生崩溃（crashes 里共 N 份报告）`。
- 插件调用包了 `catch_unwind`（**诚实说明**：release 是 `panic = "abort"`，这条救不回 release 进程；它是给 dev/测试档 + 将来进程外插件铺路）。
- 文件名必须**自己消毒**：`utc_timestamp()` 里有 `:`，Windows 上非法 → 建文件静默失败（第一次验证时 `dump=false` 就是这个）。

### B3 长稳压测（`scripts/stress.ps1`）

| 项 | 结果（本机实测：2000 次开关 + 500 次翻页 + 300 次缩放，总耗时 166.8 s） |
|---|---|
| GDI 对象 | 20 → 20（**+0**，上限 +5） |
| USER 对象 | 16 → 16（**+0**，上限 +5） |
| 句柄 | 153 → 153（**+0**，上限 +20） |
| 私有字节 | 3.9 → 5.2 MB（允许 +4 MB） |
| 常驻内存 | 前段均值 14.1 → 后段 15.7 MB（**堆保留**，允许 +8 MB；峰值 20.3 MB，重启后 11.1 MB） |
| 日志 | 无 `panicked at` / 无崩溃报告 |

判据为什么这么写：Windows 的堆在密集分配/释放后会保留已提交页面，"RSS 涨几 MB"不等于泄漏；
真正的泄漏先表现在 **GDI/USER/句柄**或**私有字节**持续增长上，所以三条一起看，并复核"重启后回到基线"。

### B4 fuzz 扩容（`crates/qlr-render/tests/fuzz.rs`）

- 确定性变异（固定种子 `0x5EED_1234_ABCD_0001`，5 种手法：位翻转 / 字节替换 / 截断 / 插入 / 自复制），
  种子覆盖 png / pdf / txt / md / rs 五种入口。
- 默认 **2000 例**（`cargo test` 里跑，0.3 s）；`QLR_FUZZ_ITERS=10000` 给夜间任务（1.7 s，实测无挂起）。
- 判据：不 panic、不超时；并断言"不能全成功也不能全失败"（防变异失效 / 入口被短路）。

### 验证（`_bench/verify-hardening.ps1`，12/12 PASS）

`C0` 启动前无残留实例 · `C1` 注入 panic 后进程退出 · `C2` 生成崩溃报告 · `C3` 生成 minidump（54.7 KB）·
`C4` 报告含消息与位置 · `C5` 下次启动报告上次崩溃 · `A1` 注入慢渲染生效 · `A2` 3 s 报超时 ·
`A3` 已请求取消 · `A4` 渲染卡着也能关窗口（123 ms）· `A5` 慢帧后线程仍可用 · `B1` 过期排队任务被丢弃。

两个只在测试时用的隐藏环境变量（正常使用不存在）：`QLRUST_SLOW_RENDER_MS`、`QLRUST_PANIC_TEST`。

## 30. 1.2.1 大 PNG 流式降采样（四期）

### 问题

1.2.0 之前，除 JPEG 外的所有图片都走 `image` 的**整图解码**：一张 8000×6000 的 PNG，
解码缓冲就是 8000×6000×4 ≈ 192 MB，而屏幕上最终只要 1200×900 ≈ 4 MB。
中间那 190 MB 纯白花，用户开着别的程序时这一下就是可见的卡顿甚至换页。
JPEG 早就有 DCT 域缩放（`jpeg_decoder::Decoder::scale`），所以这个洞只在 PNG 这类"按行存"的格式上。

### 做法

新增 `crates/qlr-render/src/downscale.rs`：用 `png` crate 的 `Reader::next_row()` **逐行**解码，
每读一行就按面积平均累加进"目标行"，累计完一行就写出去、清空累加器。

- 常驻 = 目标画布 + 一行原始像素 + 每列累加器（`dst_w*4` 个 u32 + 计数），48MP→1200 宽约 **4 MB + 32 KB + 20 KB**；
- 颜色一律摊平成 RGBA（`Transformations::EXPAND | STRIP_16`，调色板/灰度/16 位都由解码器处理）；
- 每 64 行问一次 `cancel::checkpoint()`；解码出错**如实报**，不偷偷回退（回退会再失败一次，还会盖掉真实原因）；
- 只在"确实要缩小 + 源图 ≥ 4 MP"时启用，其它情形（放大、小图、隔行、APNG）返回 `None` 交回整图解码。

### 边界（诚实说明）

- **隔行扫描（Adam7）PNG 放弃**：`next_row` 给出的行不是自上而下的自然顺序，面积映射会错位 → 交回 `image`。
- **APNG 放弃**（多帧语义本来也不支持）。
- 只做 PNG：TIFF/GIF/BMP 走整图解码（量级小），`tiff` 的 strip API 用法琐碎，需要时再补。

### 实测（`_bench/measure-bigpng.ps1`，口径 = 从 Show 到首帧 PAINT 的 `PrivateMemorySize64` 峰值）

| 场景 | 1.2.0（整图解码） | 1.2.1（流式） | 提升 |
|---|---|---|---|
| 48MP PNG 8000×6000 | 峰值 **140.6 MB**（增量 138.6），RENDER **183 ms** | 峰值 **4.8 MB**（增量 2.8），RENDER **191 ms** | 内存 **29×**，耗时基本持平 |
| 8MP PNG 3840×2160 | 峰值 **29.5 MB**（增量 27.5），RENDER **42 ms** | 峰值 **7.1 MB**（增量 5.1），RENDER **29 ms** | 内存 **4×**，耗时 **-31%** |

（8MP 更快是因为省掉了"整图 RGBA + `thumbnail` 复制"两趟大内存搬运；48MP 那 8 ms 差异在噪声内。）

## 31. 1.3.0 PDF 页缓存（五期 5b）+ 为什么 5a/5c 不做

### 做了什么
| 项 | 做法 | 效果 |
|---|---|---|
| 页缓存 | 新 `crates/qlr-app/src/pagecache.rs`：`PageKey{path,page,width,height}` 精确匹配、`VecDeque` LRU、上限 64 MB、单页超限不入缓存 | 翻回去（200 页 Word PDF）**0 ms**，此前 6–9 ms（放大后 28–60 ms） |
| 相邻页预取 | 复用 `qlr-prewarm` 线程，新增 `WarmTask::Page`：当前页算完就把前后各一页丢过去，结果只进缓存 | 顺次翻页**首次**也命中（实测 `PAGECACHE 预取 page=2 elapsed=2ms` → 翻页 `命中`） |
| 换文件清缓存 | `show_preview` 里路径变了就 `pagecache::clear()` | 不会攒着上一本文档的几十页 |
| 尺寸统一 | 开窗的渲染请求改成 `(宽, 高 − reserve)`，与 `view_size()` 对齐 | 缓存 key 才对得上（第 108 条） |

### 实测（`_bench/verify-pagecache.ps1` 8/8 PASS + `_bench/measure-*.ps1`）
- 8 页 PDF：开窗预取 page2 → 翻页命中 → 翻回命中，每次"请求→首帧 0 ms"。
- 200 页 Word PDF：`PAGECACHE 命中 gen=2 page=2 632x894（跳过渲染）`，三次往返全部 0 ms。
- 关档（`prewarm: "off"`）：不再预取，但已算过的页仍命中（E1/E2）。
- 缓存占用：8 页文档实测 2 页/4 MB；上限 64 MB ≈ 28 页。

### 为什么 5a（GPU 呈现）/5c（mipmap）不做
- 5a：实测 `PAINT` 与 `RENDER` 同毫秒完成（631×893 与 993×559 都是 <1 ms），GDI `StretchDIBits` 已不是瓶颈；
  引入 D3D11 交换链还要处理"分层阴影 + `PrintWindow` 截图可能全黑"的兼容问题，收益 0–1 ms 不值得。
  数据与推理写进 `docs/dev/CONVENTIONS.md` 第 111 条，将来做 4K/8K 平滑平移时再回头看。
- 5c：缩小路径已经各自做了高质量降采样（JPEG 走 DCT 域 `Decoder::scale`、PNG 走逐行面积平均、
  PDF 走 2× 超采样后盒式缩小），mipmap 只在"连续几十次缩放"里才可能有差别，暂不做。

### 踩坑
1. 缓存 key 用了"整窗高度"写、用"内容区高度"读 → 命中率恒为 0（第 108 条）；先怀疑缓存实现、再怀疑尺寸不一致，
   用日志里的 `631x924` vs `631x894` 一眼看出差 30（顶栏）。
2. 验证脚本头一版把 B1 写成"翻页必须看到 RENDER"——预取生效后第 2 页本来就**不该**再渲染，
   断言写反了会误报失败；正确断言是"翻页命中缓存且本段没有 `RENDER gen=`"。
3. `pagecache::is_empty()` 一开始只给测试用，被 clippy 判 `dead code`；改成测试直接断言 `len() == 0`。

---

## §32 1.4.0 上一帧缓存 + Office/压缩包插件

**一句话**：重开同一个文件不再重新渲染（22 ms → 2 ms）；Office 与压缩包用**插件**接进来，
宿主一行代码没改——插件 ABI 从"能跑"变成"真有人用"。

### 交互 / 能力变化
| 场景 | 1.3.0 | 1.4.0 |
|---|---|---|
| 重开同一文件（未修改） | 重新渲染 20–60 ms | **命中上一帧，2 ms 上屏** |
| 在 A/B 之间来回看 | 每次都渲染 | 各自命中（LRU 3 帧） |
| 文件被改过 | — | 文件戳变了 → 不命中，照常渲染 |
| .docx/.xlsx/.pptx/.odt/.zip | "暂无内置查看器" | 插件预览（缩略图或文字大纲） |

### 代码落点
| 位置 | 作用 |
|---|---|
| `crates/qlr-app/src/app.rs` `struct FrameKey` | 路径 + mtime + 大小 + 页 + 渲染尺寸 + 放大标志 |
| 同上 `LAST_FRAMES: Mutex<VecDeque<...>>` | 3 帧 LRU（`LAST_FRAME_CAP`） |
| 同上 `take_last_frame` / `remember_last_frame` | 查/存，命中即 `present_canvas` |
| `crates/qlr-plugin-office/src/lib.rs` | 插件：缩略图优先 → 文字大纲卡片（GDI 画字） |
| `crates/qlr-plugin-office/src/lib.rs` `sheet_rows` | xlsx 单元格：共享字符串 + 行内字符串 + 数字 |
| `scripts/pack.ps1` | 打包时一并带上 `qlr_plugin_office.dll` |

### 为什么这样取舍
1. **key 里必须带文件戳**：只比路径会把改过的文件当没改过，用户会看到旧内容（比"慢一点"严重得多）。
2. **只留 3 帧**：3 张窗口位图 ≈ 10 MB，换掉"每次重开都重算"，性价比最高；
   再多就要考虑"内存换速度"是否还符合本项目的定位。
3. **Office 只做大纲不做排版**：真排版 = 排版引擎（几百 MB），与体积目标冲突；
   文字大纲足够回答"这是哪个文件"，要看真容请用顶栏「在其他应用打开」。
4. **插件优先，宿主不内建**：验证插件 ABI 是否够用（结论：够——一个 DLL + 三个符号就能接一类格式）。

### 验证
- `_bench/verify-lastframe.ps1` **7/7 PASS**；五个 Office/压缩包夹具真机截图逐张确认。
- `cargo test` **194 passed**、`fmt` 0、`clippy` 0、`smoke.ps1` 17 PASS + 1 SKIP。

---

## §33 1.4.1 系统预览处理器（Office）+ 压缩包目录树 + 拖动性能

**一句话**：Office 不再"抽文字画卡片"，改成把内容交给**系统预览处理器**（`IPreviewHandler`，
和资源管理器预览窗格、QuickLook 同一条路），于是 Word/Excel/PowerPoint 的**真排版**直接出现在窗口里；
压缩包从"一串文件名"改成**目录树**；顺手修掉 1:1 拷贝还在做插值、以及窗口类带 `CS_HREDRAW|CS_VREDRAW` 的浪费。

### 交互 / 能力变化
| 场景 | 1.4.0 | 1.4.1 |
|---|---|---|
| .docx（装了 Office） | 文字大纲卡片 | **系统预览处理器渲染的真排版**（标题字号/颜色/段落间距） |
| .xlsx / .pptx | 文字大纲卡片 | **真表格 / 真幻灯片**（同一处理器） |
| .zip | 文件名列表 | **目录树**：`4 个文件夹 · 5 个文件 · 压缩后 11.7 KB / 解压后 11.7 MB` + 缩进树 + 每项大小 |
| 没装 Office / 处理器起不来 | — | **立刻退回插件卡片**（不会再停在"正在渲染…"） |
| 处理器窗口里的滚轮 | — | 转给处理器（`WindowFromPoint` + `PostMessage(WM_MOUSEWHEEL)`） |
| 拖动窗口 | 每帧都做 HALFTONE | 1:1 拷贝走 `COLORONCOLOR`，且窗口类不再 `CS_HREDRAW/CS_VREDRAW` |

### 代码落点
| 位置 | 作用 |
|---|---|
| `crates/qlr-platform/src/shellpreview.rs`（新） | 查注册表 CLSID → `CoCreateInstance` → `IInitializeWithFile::Initialize` → `SetWindow` → `DoPreview`；`Drop` 里 `Unload` + 销毁子宿主 |
| `crates/qlr-platform/src/window.rs` `create_child_host` / `move_child_host` | 给处理器一块"内容宿主"子窗口（它按父客户区铺满，直接给主窗口会把顶栏盖掉） |
| 同上 `window_from_point` / `post_wheel` | 把滚轮转发给处理器（它不监听我们的全局钩子） |
| `crates/qlr-app/src/app.rs` `shell_candidate` / `open_shell_preview` / `sync_shell_rect` | 只有"内置没有 + 插件接了 + 系统有处理器"才走这条路 |
| 同上 `State.shell_preview` + `repaint` 早退 | 正文由处理器画，宿主只画顶栏（不画目录/滚动条） |
| `crates/qlr-plugin-office/src/lib.rs` `tree_lines` | 压缩包目录树（目录数**按路径前缀**统计，因为很多打包器不写目录条目） |
| `crates/qlr-platform/src/window.rs` `paint_bitmap_at` / `paint_bitmap_scaled` / `register_class` | 1:1 用 `COLORONCOLOR`；去掉 `CS_HREDRAW\|CS_VREDRAW` |
| `crates/qlr-app/src/app.rs` `move_window_by` | `SLOWMOVE` 埋点（单次 ≥5 ms 才记一行） |

### 为什么这样取舍
1. **借系统处理器而不是自己写排版引擎**：真排版引擎是几百 MB，和"A8.5 体积预算"直接冲突；
   系统处理器是"装了 Office 就已经在你机器上"的现成能力，我们只负责给它一块窗口。
2. **必须有独立子宿主窗口**：处理器 `GetClientRect(父窗口)` 铺满，直接把主窗口交出去会连顶栏一起吃掉
   （第一版踩过：顶栏变白、标题没了）。
3. **`DoPreview` 必须等窗口可见**：隐藏窗口上调用会让处理器等一个永远不会到来的激活，UI 线程卡死
   （表现为"未响应"幽灵窗口，只能杀进程）。
4. **失败要立刻退回插件卡片**：否则屏幕停在"正在渲染…"，用户以为卡住了。
5. **压缩包按目录树而不是平铺**：用户要的是"结构"；顺带把压缩前/后大小放上去，便于判断值不值得解压。

### 验证
- 真机（`<夹具目录>`，逐个格式单独起一次宿主）：
  `plugin-plain.docx`、`plugin-demo.xlsx`、`plugin-demo.pptx` 全部 `SHELL 预览已接管`（截图 `_bench/v141-docx.png`、
  `v141-xlsx.png`、`v141-pptx.png`）；`tree-demo.zip` 走插件 `PLUGIN … elapsed=27ms`，目录树正确（`_bench/v141-zip.png`）。
- 切换文件（docx → xlsx → pptx → zip → docx）连续五步宿主不再崩（早前那次崩溃是"在隐藏窗口上 DoPreview"）。
- `cargo test` **195 passed**、`cargo fmt --all --check` 0、`cargo clippy --all-targets -- -D warnings` 0；
  release exe **2,028,544 B**（`FileVersion 1.4.1.0`）。
- **未知项**：用户报告的"同一文件第二次打开会虚掉、拖动很卡"在本机复现不出来
  （真实鼠标注入 40 步拖窗：`MOVE=39/40`、`PAINT=0`、耗时等于注入基准）。
  已加 `SLOWMOVE` 埋点，等用户开着 debug 日志再拖一次来定位。

---

## §34 1.4.2 收起时卸处理器卡死 + 拖动减负

**一句话**：录屏里"关了之后窗口留在屏幕上、内容变白"不是没关，而是**卸系统预览处理器时把 UI 线程卡住了**；
根因是 `Unload()` 跑在 `WM_COPYDATA` 的同步调用栈里。改成"挪进回收队列 + 发消息稍后卸"，关闭立刻恢复。

| 位置 | 改动 |
|---|---|
| `crates/qlr-app/src/app.rs` `SHELL_TRASH` / `retire_shell_preview` / `drain_shell_trash` | 处理器延迟拆卸；`WM_QLR_INVOKE` 与跟随计时器各收尸一次 |
| 同上 `hide_preview` | 先隐藏窗口，再把句柄交给回收队列（顺序反过来会看到白窗） |
| 同上 `open_shell_preview` | 换文件时旧处理器同样走回收队列 |
| 同上 `on_follow_timer` | 拖动/改尺寸期间直接返回，不碰 COM |
| 同上 `sync_shadow_with(throttle)` | 拖动时投影 8 ms 节流，松手强制对齐 |
| 同上 `follow_selection` | 加 `SLOWSELECT` 埋点（≥40 ms 记 warn） |

**验证**：修复前无 `HIDE`、窗口残留；修复后 `HIDE elapsed=8ms` + `SHELL 预览已卸下 1 个`，窗口消失；
注入 60 步拖动窗口位移精确 `180,120`；`cargo test` 195 passed、clippy 0、exe 2,033,152 B。
## §35 1.7.3 压缩包列表视图（锁顺序 + 目录树 + 点击/滚轮）

**一句话**：黑屏不是绘制坏，是 `paint_archive()` 拿着 `archive_slot` 的锁去调 `archive_rows()`，
后者也要同一把锁 → `Mutex` 不可重入 → UI 线程永久阻塞（窗口一片黑、点哪儿都没反应）。
改法是"锁内只拷字段、放锁再调下一层"，然后才把 `repaint()` 里的 `if false` 打开。

| 位置 | 改动 |
|---|---|
| `crates/qlr-app/src/app.rs` `paint_archive` | 锁内只取 `title/selected/scroll`，`archive_rows()` 与 `frame()` 都在放锁之后 |
| 同上 `repaint` / `has_archive_view` | 打开列表通道；顶栏 hover/pin 与文本通道共用，补 `sync_shadow()` |
| 同上 `ArchiveNode` / `build_archive_tree` | 条目表 → 预建目录树：补齐隐含父目录、目录在前按名排；展平只做一趟 DFS |
| 同上 `archive_click` / `archive_scroll_by` | 点行选中 + 目录翻转展开（并吃掉点击，避免变成拖窗口）；滚轮一格 3 行、到头不冒泡 |
| 同上 `frame` | 压缩包单独算滚动条（内容单位=展平行） |
| 同上 `show_preview` | `renderable` 放行压缩包；坏包响铃、不显示 |
| `crates/qlr-platform/src/window.rs` `paint_list` | 标记只用 ▾/▸（GDI 不做 emoji 回退，📁 是豆腐块） |
| `scripts/verify-archive.ps1` | 新增：11 项端到端（日志 + 三列像素 + 折叠/展开 + 滚轮 + 四扩展名 + 坏包） |

**验证**：`verify-archive.ps1` 11 PASS · 0 FAIL；`cargo test` 194 passed；fmt/clippy 0；
`smoke.ps1` 16 PASS + 1 SKIP（托盘 = 管理员会话 UIPI）。截图见 `_bench/archive/`。

**下一步（按顺序）**：
1. ③ PPT 预览"最后一页"提示 + **顶栏文件名错乱**——先查"为什么 Office 处理器没起来、退回了插件"；
2. ⑤ **拖边改窗口大小失效**——打日志确认 `edges_at()` 是否被 `on_chrome_click()` 抢先 `return`；
3. 列表视图打磨：双击/回车用系统程序打开条目、拖滚动条、按名字过滤。

## §36 1.7.4 Office 预览三件修复（PPT 翻页接管 / 顶栏标题时序 / 拖边改大小）

用户反馈两条：① PPT 看到最后一页是黑屏「幻灯片放映结束，单击鼠标重新放映演示文稿。」；
② 顶栏文件名"一直都是错的"。做这两条时又暴露第三条：在 Office 预览上拖边改窗口大小完全没反应。

### 根因（三条都不是"取值错"，是时序/样式/命中测试）

| 症状 | 根因 |
| --- | --- |
| PPT 最后一页黑屏 | PowerPoint 的"放映"翻过末页自己切黑屏；处理器没有"跳页"接口 |
| 顶栏文件名错乱 | 记 `last_path` 在 `show_at` **之后**；`DoPreview()` 的跨进程 COM 泵消息期间 `WM_PAINT` 按旧标题画一帧，之后无 invalidate |
| Office 上拖边无效 | 处理器子窗口铺满内容区，边缘的鼠标进不到预览窗（`WindowFromPoint` 返回子窗口） |
| 翻页后画面不动 | `create_preview_window` 缺 `WS_CLIPCHILDREN`：我们填底色擦掉子窗口像素 |

### 改了什么

| 文件 | 改动 |
| --- | --- |
| `crates/qlr-platform/src/window.rs` | 预览窗样式加 `WS_CLIPCHILDREN`；`Chrome::toast` + 顶栏气泡；标题宽度按 `chrome.page.is_some()` 让位；`set_child_input`/`post_key`/`largest_descendant` |
| `crates/qlr-platform/src/shellpreview.rs` | `nav`（面积最大的后代窗口）、`input_off`、`take_over_input()`、`step(next)`（VK_NEXT/VK_PRIOR）、`forward_wheel(delta)` |
| `crates/qlr-platform/src/dpi.rs` | `window_dpi(hwnd)` + `scaled(hwnd, dip)` |
| `crates/qlr-app/src/app.rs` | `state.toast/slide/shell_input_pending`；`TIMER_TOAST`/`TIMER_SHELL_INPUT`；`show_toast`/`current_toast`；`last_path` 提前 + 标题日志；`edges_at(.., margin)` + `resize_margin`；`content_size_of`；`finish_resize` 用它；`is_slides`/`slide_count`/`step_slide`；所有 Office 预览都接管输入；`forward_wheel_to_shell` 改投 `nav` |
| `scripts/verify-office.ps1` | 新增：15 项端到端（标题时序 / 处理器接管 / 内容非空白 / 数页 / 滚轮翻页 / 末页不黑屏 / 两格式拖边 / 内容高度=客户区−30 / 边缘命中自己） |

### 验证

`verify-office.ps1` **15 PASS · 0 FAIL**；`cargo test` **202 passed**；fmt/clippy 0；
`smoke.ps1` 16 PASS + 1 SKIP（托盘 = 管理员会话 UIPI）；`verify-archive.ps1` 11 PASS。
截图见 `_bench/office/`（`04-ppt-last.png` = 第 3 页 + 顶栏「已是最后一页」）。

### 下一步（按顺序）

1. 列表视图打磨：双击/回车用系统程序打开条目、拖滚动条、按名字过滤；
2. PPT/Word 预览的**键盘**：目前只接了 PageDown/PageUp/滚轮，`Home/End`、方向键还没接；
3. 已知遗留：`toast` 只服务 PPT 边界，其余"一闪而过的提示"（复制路径成功等）还没走同一条通道。

## §37 1.7.5 换文件没卸处理器（旧子窗口盖住新内容）

### 症状

用户截图：预览 `tree-demo.zip` 的列表视图，右侧一大片竖条纹，配文"预览窗口拖动会这样"。
本地复现同一根因的另一副面孔：顶栏是 `plugin-demo.zip`，正文还是上一张 Excel 表格。

### 根因

`open_shell_preview()` 只在"这次也走系统预览处理器"时才会 retire 上一个 `ShellPreview`。
切到**不需要处理器**的文件（压缩包 / 图片 / 文本）时它不被调用 → Office 处理器的子窗口
（`QLRust.ChildHost` → PowerPoint/Excel 那层）留在预览窗里继续盖着内容区；我们的列表画在它下面。
拖动/改大小时那片残留由别人的进程按旧尺寸重绘 → 竖条纹。
压缩包分支还**提前 return**，根本走不到收尸代码。

### 改了什么

| 文件 | 改动 |
| --- | --- |
| `crates/qlr-app/src/app.rs` | 新增 `drop_stale_shell_preview()`（retire + 清 `slide`/`shell_input_pending` + KillTimer + 调试日志）；调用点：`show_preview` 压缩包分支 + 主路径 `!shell_wanted` |
| `scripts/verify-office.ps1` | 15 → **21 项**：新增 6 项换文件断言（处理器子窗口存在→切换后为 0、日志 `换文件：卸掉…`、切换后画面是新内容、图片主路径同类断言） |

### 验证

`verify-office.ps1` **21 PASS · 0 FAIL**（切换前子窗口 4 个 → 切换后 0 个）；`cargo test` 202 passed；
fmt/clippy 0；`smoke.ps1` 全过；`verify-archive.ps1` 11 PASS。

### 下一步

1. 列表视图打磨：双击/回车用系统程序打开条目、拖滚动条、按名字过滤；
2. Office 预览键盘只有 PageUp/PageDown + 滚轮，`Home/End`、方向键还没接；
3. `toast` 通道目前只服务 PPT 边界提示。

## §38 1.7.6 跟随延迟与 Office 切换的割裂感

### 症状（用户）

1. 预览窗开着，点别的文件 → 内容换得慢；
2. Office 预览切换时"偶尔还跳回占位页"，割裂感最重。

### 延迟：两处白等

| 位置 | 旧 | 新 |
| --- | --- | --- |
| 跟随线程轮询 | 每 300 ms 查一次（且先睡后查） | 窗口开着 **90 ms**、收着 250 ms，睡眠扣查询开销 |
| UI 拿结果 | 400 ms 计时器轮询槽位 | 线程 `PostMessage(WM_QLR_FOLLOW)` → 立刻切；计时器变兜底 |
| 查询本身 | 每次新建 `IShellWindows` + 完整枚举 | 线程级缓存 + "上次命中的 browser" 快路径 |

实测（`_bench/follow-latency.ps1`，真 `SendKeys{Down}` 改选中项）：**41 ms 平均 / 72 ms 最差**；
旧二进制对照 **419 ms / 440 ms**。

### 割裂感：`DoPreview` 那 130–260 ms 里露出的是我们的占位页

- `hold_frame` + `window::paint_chrome_strip`：换文件时只重画顶栏，内容区像素冻住；
- `shell_cover` + `raise()`：旧处理器顶到最上层继续盖住，`TIMER_SHELL_SWAP`(260 ms) 再卸。

抓帧对比：切换后 137 ms 是空白 Word 窗口（Office 自己的首帧），199 ms 已是正文；
我们的文字占位页不再出现。

### 验证

`cargo test` 202 passed；fmt/clippy 0；`verify-office.ps1` 21 PASS；`smoke.ps1` 全过；
`verify-archive.ps1` 11 PASS。

### 下一步

1. Office→Office 仍剩 ~60 ms 白底（Office 会拆掉旧处理器窗口）：可试"新宿主先隐藏、
   在后台画好再显示"，需先验证隐藏窗口下 `IPreviewHandler` 是否照常绘制；
2. 列表视图打磨：双击/回车打开条目、拖滚动条、按名字过滤；
3. Office 预览键盘只有 PageUp/PageDown + 滚轮，`Home/End`、方向键还没接。

## §39 1.7.7 Excel 预览卡死（占位页 + 滚动条不可用）

### 症状（用户）

预览 xlsx 时"还有那个占位页"，滚动条完全点不动；用户还提到 WPS 与 Office 预览不一样。

### 根因：`DoPreview` 之后的 `SetWindow` 死锁

`open_shell_preview` 返回后紧跟 `sync_shell_rect()` → `IPreviewHandler::SetWindow`。
Excel 的预览器是 **OLE 就地激活**对象，`DoPreview()` 返回时激活还在进行，
此时同步回调容器就是**自等自**：进程 `Responding=False`，日志停在 takeover 那行，
屏幕上是我们的占位页，鼠标全部无响应——"滚动条不可用"其实是**整个窗口没响应**。

### 修复

| 改动 | 说明 |
| --- | --- |
| 矩形提前定 | `shell_content_rect()` 在 `open()` 之前算好（内缩 10 DIP 留给拖边热区），打开后不再调 `SetWindow` |
| 就绪轮询 | `TIMER_SHELL_INPUT` 每 120 ms 查 `visible_area ≥ 50%`，最多 3 s；Excel 实测 121 ms 就绪（之前死等 400 ms 会先露出占位页） |
| 允许激活 | `window::set_activatable()`：仅 Office 预览清掉 `WS_EX_NOACTIVATE`，滚动条可拖 |
| 滚轮放行 | `hotkey::set_wheel_pass_through()`：Word/Excel 预览时不吞滚轮 |

### 验证

`Responding=True`、`SHELL 就绪：内容占 93%（轮询 1 次）`；拖动滚动条实测生效；
`cargo test` 202 passed、fmt/clippy 0、`verify-office.ps1` 21 PASS、`smoke.ps1` 全过、
`verify-archive.ps1` 11 PASS。

### 仍未解决

Excel 预览的**滚轮**（钩子放行 / `WM_MOUSEWHEEL` / `WM_VSCROLL` / `VK_NEXT` 均无效），
而资源管理器预览窗格里同一文件可滚 —— 宿主激活/焦点差异，下一步试"把焦点交给 Excel 子窗口"
或"UIA 读滚动条 range 后自己设值"。见 CONVENTIONS #138。

## §40 1.7.8–1.7.9 四类新预览（音频/视频/SVG/HTML）+ 三处卡死/吞点击

### 交付

| 能力 | 实现 | 实测证据 |
| --- | --- | --- |
| SVG | `qlr-render/src/svg.rs`（D2D 光栅化 + 纯 Rust 兜底；渐变/圆角/路径） | `_bench\media\01-svg.png`，彩色像素 37366 |
| HTML | `qlr-render/src/html.rs`（标题/段落/列表/代码块/实体还原/`<pre>` 保留缩进） | `_bench\media\02-html.png`，左侧 30 px 无行号栏 |
| 音频 | `qlr-platform/src/audio.rs`（MCI）+ 底部 52 px 进度条 + `P`/`←`/`→`/滚轮 | `_bench\media\03-audio.png`，日志 `AUDIO 播放结束（2000ms）` |
| 视频 | `qlr-render/src/media.rs`（MF：`probe`/`first_frame`/`FrameStream` 逐帧） | `04-video-a.png` vs `04-video-b.png` 差异 412 采样点 |

- 格式路由 4 → 8 类（`format::KINDS`），`TEXT_EXTS` 去掉 html/htm/xhtml。
- 图片等比居中：`window::paint_bitmap_fit`，`Image|Svg|Video` 适用。

### 修掉的三处卡死/吞点击（都比新功能更值钱）

1. **持锁调 `SetFocus` 自锁死** → Word 预览点一下即 `Application Hang`（CONVENTIONS #139）。
   句柄锁内取、`SetFocus` 锁外调 + 重入闸门。
2. **`WM_MOUSEACTIVATE` 返回 2（`MA_ACTIVATEANDEAT`）** → 第一次点击被吞，拖边只有第二次生效
   （CONVENTIONS #140）。改返回 1。
3. **`SetCurrentPosition` 传 NULL GUID** → `STATUS_ACCESS_VIOLATION`（CONVENTIONS #141）。
   改传 `GUID::zeroed()`。

顺带：视频整块铺底擦掉进度条（`picture_area` + `reserve_bar`，CONVENTIONS #143）；
`AUDIO_FILL_RGB` 颜色写反（COLORREF 是 `0x00BBGGRR`，CONVENTIONS #142）。

### 回归数字（2026-11-01 夜）

- `cargo test` **244 passed / 0 failed**；`cargo fmt --all -- --check` 0；
  `cargo clippy --all-targets -- -D warnings` 0。
- `scripts/verify-media.ps1` **15 PASS · 0 FAIL**（新增）。
- `scripts/verify-office.ps1` **22 PASS · 0 FAIL**。
- `scripts/verify-archive.ps1` **11 PASS · 0 FAIL**。
- `scripts/smoke.ps1` 全部通过（托盘 SKIP 仍是管理员会话 UIPI）。

### 已知缺口

- 视频**无声**（MCI 播不了 mp4，见 CONVENTIONS #144）；要出声需 `IMFMediaSession` + EVR / WASAPI。
- Excel 滚轮依赖"先点一下"（OLE 预览固有行为，与用户要求一致）。
- 发布阻断项（dist 678 MB、根目录 LICENSE、15 处绝对路径、README/rc 版本、`.gitattributes`）
  仍未动，按用户定的"最后一步"处理。

## §41 1.8.0 Office 预览改大小留白边 / 画框与阴影不一致

### 用户症状（原话）

「窗口伸缩会引起白边这个问题，之前是没有的哦」、「1.78那会好像也没有问题，之前只是滚动有问题，
窗口拉伸没问题」；随后又发截图「你看这个画面，阴影和画框不一致」（预览窗旁边多一块半透明白块）。

### 定位（先证明"不是 1.7.9 引入的"）

用 `git worktree add ..\_old178 7a72f30` 单独编 1.7.8，同一探针量 `big-sheet.xlsx` /
`office-demo.docx` 三档尺寸，右缘 40 px 纯白占比两版都是 **100%** → 与 1.7.9 无关；
根因是"Office 走系统预览处理器"这条路（1.7.6/1.7.7 起）本身：处理器自建的子窗口
（`EXCEL9 → EXCEL7`）不随我们的窗口长大。1.7.2 时代 Office 走插件位图渲染，所以那时候没问题。

### 修法（CONVENTIONS #145 / #146）

1. `WM_SIZE` 里只 `window::post(ipc::WM_QLR_SHELLFIT)` —— 在输入同步呼叫里直接调 COM 会被
   `0x8001010D`（`RPC_E_CANTCALLOUT_ININPUTSYNCCALL`）拒。
2. 消息到点时**把处理器句柄从 `State` 里 `take()` 出来、锁外调 `SetRect`、再放回去**；
   持锁调会自等（`SetRect` 把消息泵回我们自己的窗口过程）→ 之前几次 `Application Hang`（1002）就是这条。
3. `WM_SIZE` 里同步投影窗口（`sync_shadow_with(true)`，拖动中限流 8 ms），
   `finish_resize` 再精确对齐一次。

**不重开预览**（用户明确否掉"缩放重新渲染"：慢、费资源）——只是让处理器重新排版，
不 `DoPreview`、不丢页码、不闪。

### 验证数字（2026-11-01 夜，release）

- 白边：`_bench\shell-resize-probe.ps1` xlsx 右缘纯白 **78.5%（未改尺寸基线）/ 78.8% / 79.7%**；
  docx 正文铺满整宽（`_bench\shell-resize\final2-docx-b-1040x520.png`）。
- 稳定：进程 `Responding=True`，事件日志无新增 1002。
- Excel 交互：滚轮 True / 横向滚动条 True / Shift+滚轮 True / 拖条 True。
- 阴影对齐：1040x660 窗口配 `ShadowWindow 1072x692`（+32 / -16）。
- `verify-office.ps1` **23 PASS · 0 FAIL**（新增"拖边后处理器重新对齐尺寸"）、
  `verify-archive.ps1` 11 PASS、`verify-media.ps1` 15 PASS、`smoke.ps1` 全过、
  `cargo test` 244 passed、fmt/clippy 干净。

### 放弃的路（别再走）

1. `WM_SIZE` 里同步 `SetWindow/SetRect` —— 被 `0x8001010D` 拒。
2. 投递消息 + 持锁调 `SetRect` + 手工撑 `EXCEL9` + `fill_child` 兜底 —— 卡死（1002）。
3. 改完大小**重开预览** —— 能用但用户否掉。
4. 进程外 `prevhost` 承载（`CoGetClassObject` + `IClassFactory` 缓存 + `LockServer`）——
   白边同样消失，但 **Excel 滚动条拖不动**（拖条 False），退回进程内。

## §42 1.8.1 Excel 点选单元格 / 图片视频锁窗口比例 / 去掉占位页

### 用户诉求

1. 「Excel焦点聚焦到预览窗口的时候，鼠标左键无法选中目标单元格。」
2. 「图片、视频类都不需要拉伸缩放窗口，设计和图片一样的」+ 更早一条：「图片类型取消窗口的拉伸缩放，且窗口比例固定预览图片比例，同时注意不能破坏图像撑满窗口的设计」。
3. 「Excel预览窗口打开的时候我还是看到了一个占位页面，需要把占位页面直接删掉」。

### 根因与修法

| 症状 | 根因 | 修法 |
| --- | --- | --- |
| Excel "看得见、点不动" | 焦点只到容器层 `EXCEL9`，`EXCEL7` 从未 UI 激活；投合成鼠标消息无效 | `IPreviewHandler::SetFocus()`（`ShellPreview::set_com_focus`），只能在 `TIMER_SHELL_INPUT`（退栈后）调；`WM_MOUSEACTIVATE` 只返回 `MA_ACTIVATE` |
| Excel 输入被整个禁掉 | `take_over_input()`（`EnableWindow(FALSE)`）连子窗口一起禁 | 只给 PPT 用；Excel/Word 按 `shell_owns_input` 分流 |
| 图片被拉伸/留白 | 1.7.8 的 `paint_bitmap_fit` 方向错了（让图片适配窗口） | 反过来：**窗口锁素材比例**（`media_aspect` + `media_window_size` + `clamp_media_resize`），图片走铺满 |
| 视频比例偏 0.05+ | 内容高没扣底部进度条 | `bar = window::AUDIO_BAR_H`（52），只在视频上扣 |
| 打开时闪"文件信息页" | 系统处理器冷启动要几百 ms，我们画了占位页 | `shell_candidate` 命中就 `lines.clear()`（空内容区等首帧） |

### 验证（`scripts/verify-mediashape.ps1`，新增，13 PASS · 0 FAIL · 0 SKIP）

- Excel 左键点一下就选中单元格：点击前后画面差 **0.67%**（阈值 0.3%）；
  截图 `_bench/shape/excel-before-click.png` / `excel-after-click.png`。
- Excel 改大小后右缘无白边：右缘 40px 纯白占比 **41.4%**（1.8.0 的修复没退化）。
- 图片：`1.778 → 1.777 → 1.778`；视频：`1.778 → 1.777 → 1.778`（已扣 52px）。
- 回归：`verify-office.ps1` 23 PASS、`verify-archive.ps1` 11 PASS、`verify-media.ps1` 15 PASS · 0 SKIP、
  `smoke.ps1` 全过（托盘 SKIP=管理员会话 UIPI）、`cargo test` **249 passed**、fmt/clippy 干净。

### 踩坑

1. `IPreviewHandler::SetFocus` 在 `WM_ACTIVATE`/`WM_SETFOCUS` 里必被拒（`0x8001010D`，输入同步呼叫）。
2. 在 `WM_MOUSEACTIVATE` 里调能成功，但 COM 泵消息会把这一次点击吃掉（用户要连点两下）。
3. `smoke.ps1` 的 `Get-Content -Raw` 偶发返回数组 → `Check` 报 "无法将值 System.Object[] 转换为类型 System.Boolean"；改用 `-join "`n"`。

## §43 1.8.2 图片/视频去掉拖边改大小

用户 1.8.2 要求：「把图片和视频的窗口伸缩功能去掉，滚轮对窗口进行缩放就足够了。」

| 点 | 做法 |
| --- | --- |
| 拖边不响应 | `resizable_kind()`：`Image \| Video` → false；`resize_margin()` 返回 0 |
| 0 热区别留缝 | `edges_at()` 在 `margin <= 0` 时直接 `ResizeEdges::default()`（否则正好压线还能抓到 0 宽的边） |
| 光标 | `WM_SETCURSOR` 与 `WM_LBUTTONDOWN` 共用 `resize_margin`，所以不会变成双向箭头 |
| 开窗大小 | 仍按素材比例定一次（`media_window_size`，视频扣 52px 进度条） |
| 外部改大小 | 新增 `window_aspect_differs()`：窗口比例和图片差 >2%（最大化等）就退回 `paint_bitmap_fit` 等比居中 |
| 兜底 | `clamp_media_resize` 与 `on_resize_move` 里那条比例分支保留 |

验证：

- `_bench\noresize-probe.ps1`：图片开窗 `707x428`，拖右/拖下后仍 `707x428`；滚轮前后画面差 **56.48%**（能缩放）。
  视频 `1109x706` 拖边不变。
- `scripts\verify-mediashape.ps1` **13 PASS · 0 FAIL · 0 SKIP**（新增两条"拖边不改窗口大小"：
  图片 `640x390 → 640x390`、视频 `640x442 → 640x442`）；Excel 点选/白边/占位页仍全 PASS。
- 非媒体类型没受影响：`verify-office.ps1` **23 PASS**（含 docx/pptx 拖边改大小）。
- `cargo test` **251 passed**、fmt/clippy 干净。

备注：视频滚轮仍是快进/快退（一格 5 秒，1.7.9 既定行为），图片滚轮才是缩放。

## §44 开源发布准备（1.8.2 之后）

**一句话**：功能面收尾，转入"能公开、能上 GitHub"。历史上第一次有 `LICENSE` / `NOTICE.md` / `.gitattributes`，
`dist/` 不再入库，仓库里不再有开发机绝对路径，并补了一份给 AI 的完整协作手册 `AGENTS.md`。

| 点 | 结果 |
|---|---|
| 许可 | 根 `LICENSE`（GPL-3.0 全文）+ `NOTICE.md`（独立重写声明、上游 QuickLook 关系、第三方组件） |
| 体积 | `.gitignore` 挡掉 `dist/`、`*.zip`；原 `size-pack` 71.14 MiB / 跟踪 473 文件 |
| 路径卫生 | 22 处文档 + 3 个脚本 + 2 处单测回退路径洗白；`git grep 'Users.Administrator'` **0 命中** |
| 脚本可移植 | 夹具目录三级回退：显式参数 > `$env:QLRUST_FIXTURES` > 开发机默认；截图默认落 `%TEMP%` |
| AI 手册 | `AGENTS.md` 重写（14 节：地图 / crate / 分层 / 类型矩阵 / 硬约定 / 改码 / 日志 / 构建测试 / 提交 / 发布 / 文档义务 / 禁区 / 坑速查 / 协作） |
| 版本 | 1.8.2（`Cargo.toml` / `qlrust.rc` / `README.md` 三处一致） |

验证：`cargo test` **251 passed / 3 ignored**、fmt/clippy 干净；顺手修掉发布准备自己引入的一条回归
（MCI 不认带 `..` 的路径，CONVENTIONS **#151**）。

发布：`git checkout --orphan publish-1.8.2` → 单条初始提交 → `gh repo create QuickLook-R --public --push`；
详见 `docs/dev/HANDOFF.md`「发布准备记录」。

## §45 1.8.3-fix 批次一（评审 7 项：收 5 项 + 自加 1 项，撤 1 项）

**一句话**：一轮全仓评审之后挑"小改动、高确定性"的 6 项落地，不改变行为契约、不碰渲染热路径；
评审里那条 `mem::forget` 的"修复"是拿真泄漏换假收益，没要。分支 `fix/1.8.3-batch1`（基于 `71999be`，7 个提交，快进关系）。

| # | 点 | 做法 | 为什么 |
| --- | --- | --- | --- |
| 1 | 嗅探全量读 | `crates/qlr-core/src/format.rs::kind_for_path` 改 `File::open` + `read(&mut [0u8; 512])` | 只取前 512 B 却 `fs::read` 整个文件，12 个调用点 |
| 2 | 热键级 2 是死代码 | `GetFocus` → 同一次 `GetGUIThreadInfo` 输出里的 `gti.hwndFocus` | `GetFocus` 线程亲和，钩子线程恒 NULL；1.8.3 声称的"前台打字时不吞空格"从未生效 |
| 2 | 钩子句柄泄漏 | `HotkeyGuard::stop()` 在 join 之后 `CloseHandle(stop)` 并归零；`start()` 的 spawn 失败路径补关 | 每进程泄漏 1 个内核事件 |
| 3 | 压缩包前缀泄漏 | `crates/qlr-render/src/archive.rs` 两处插入点先 `contains` 再 `leak` | 重复值被 `BTreeSet` 丢弃但 `leak` 已经发生 → 确定性泄漏 |
| 4 | `PageCache` 没有文件戳 | `PageKey` 加 `mtime`/`len`，`new()` 加 `stamp: (u64,u64)`，4 个调用点统一用 `file_stamp()` | 预览中文件被覆盖 → 翻页/翻回命中旧像素（与 CONVENTIONS #112 同坑） |
| 5 | 预取重复查戳 | `prefetch_neighbor_pages()` 直接沿用 `key.mtime` / `key.len` | 省一次 metadata，且避免与触发它的 key 版本不一致 |
| 6 | zip 里没有校验和 | `scripts/pack.ps1` 先生成 `SHA256SUMS.txt` 再 `Compress-Archive` | 清单原本在压缩之后才写 |
| — | `ShellPreview::close()` | **不收**。`close()` 零调用点，实际收尸走 `app/shell.rs` 的 `drop(pending)` | `std::mem::forget(self)` 会跳过 `handler: IPreviewHandler` 的 Drop → 每次漏一个 COM 引用 |

验证：

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出
  （本批自带一处 fmt 违规——`render.rs:522` 单行超长、`hotkey.rs:34` import 换行——已单独 `style(fmt)` 提交修掉）。
- `cargo test`：**287 passed / 4 ignored**（1.8.3 基线 286 + `pagecache::tests::stale_stamp_does_not_hit`）；
  `cargo build --release` 通过。
- 端到端（release 构建，本机交互式会话）：`smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**（SKIP = 管理员会话
  UIPI 拒托盘图标，非回归）、`verify-archive.ps1` **11 PASS · 0 FAIL**、`verify-pdf.ps1` **PASS**。
  `verify-office.ps1` 未跑——本批不碰 Office 路径。
- **必须人工确认的两条**：① 几 GB 的 `.iso` 改名成 `.xyz` 后按空格，任务管理器内存不飙升；
  ② Win11 桌面 F2 就地改名之后按空格能打出空格，`app.log` 里 `text_focus_level=2`、`passed_text_focus=` 大于 0。

范围外（评审的批次二，未开工，也是真正影响体感的那部分）：JPEG 解码不进 `source_cache`、
PDF 每次预览把全文件读 3 遍、md/html 全文排版、锁中毒三套策略。

## §46 1.8.3-fix 批次二（把"每次重来"的开销收掉，7 个提交）

评审报告 🔴 分组里**用户真能感觉到**的那部分。每项都先建 `#[ignore]` 基准、拿基线、再改。

| # | 提交 | 改了什么 | 实测（release） |
|---|------|----------|------------------|
| 1 | `4352c0f` | JPEG 按**解码档位**缓存：`jpeg-decoder` 的 `scale()` 返回的实际解码尺寸当档位标签，`source_cache` 加 `Tag`；命中就只缩放不解码 | 4K 四档合计 170.0 → 90.5 ms（−47%）；48MP 367.6 → 78.1 ms（−79%） |
| 2 | `a2a6439` | PDF **文档单槽缓存**：一次预览原本读盘 3 遍 + 解析 3 遍，现在只读一次（>256 MiB 不常驻） | `render_page` 3.22 → 1.25 ms；冷加载 0.54 ms / 命中槽 0.01 ms |
| 3 | `d38506a` | Markdown **排版按预算早停**（`layout_capped`），`total_lines` 仍报源文件行数 | 8 MB / 29.7 万行，`head` 400 行 356.1 → 15.7 ms |
| 4 | `c0af9f5` | HTML 隐藏元素**一次扫描剥离**（原来 13 个标签各扫全文件）+ `find_ci` 首字节粗筛 | 8 MB 预处理 145.0 → 8.8 ms；`head` 260.0 → 120.7 ms |
| 5 | `f76e1ec` | 缩放内循环：整行切片 + `chunks_exact(4)` + 局部累加器（去掉逐字节边界检查） | 4K → 3178 51.4 → 46.1 ms；48MP → 3178 100.6 → 71.2 ms |
| 6 | `58c53d2` | 新增 `alloc-stats` 特性：记账分配器 + `RENDERALLOC gen=N bytes=… live=…`（**默认不编**，不动 `RENDER` 行字段顺序） | 冷帧 65.7 MB / 热帧 5.6 MB（≈ 位图 5.4 MB）/ live 稳定 19.2 MB |
| 7 | `57fdcb3` | `bench.ps1` 补 `PeakPrivateMB` / `GdiAfterHide` / `UserAfterHide` / `AllocKB` / `LiveKB`，加 GDI 泄漏判据与 `-Passes` 浸泡 | 4K 6 次开合 GDI 16 → 20 → 20…**无泄漏** |

**故意没做的两件事**：

- **HTML 不早停**：状态行的"全文共 N 行"是排版后的显示行数，排一半算不出准确值
  （Markdown 报的是源文件行数，才不受影响）。几十毫秒不值得让界面开始撒谎。
- **`RENDER` 行不加字段**：那行的字段顺序被 `bench.ps1` 的正则和现场 grep 依赖着，
  帧级分配另起一行 `RENDERALLOC`。

**留到下一批**：HTML 的 tokenize（还是整篇 33 ms，要流式词法）／帧缓存与内存预算闸门
（STRUCTURE-REVIEW §6-7、§6-9）／持锁动窗口（§7-1）／几何单点化（§7-2）／PDF 页缩略图／
文本 mmap／A1.6 第三四级兜底。

验证：

- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`：零输出
  （`--features alloc-stats` 下 clippy 也零）。
- `cargo test`：**290 passed / 9 ignored / 0 failed**（app 62、core 54、platform 33+3、
  plugin-api 4、plugin-demo 7、plugin-office 11、render 109+6、fuzz 1、malformed 9）。
  新增 5 个 `#[ignore]` 基准（`bench_jpeg_zoom_steps` / `bench_pdf_costs` / `bench_md_phases` /
  `bench_html_phases` / `bench_downscale`）+ 1 个分配计数自测。
- 端到端（release）：`smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**、`verify-archive.ps1` **11 PASS**、
  `verify-pdf.ps1` **PASS**（SHOW 8ms / RENDER 2ms）。`verify-office.ps1` 未跑（本批不碰 Office）。
- **必须人工确认**：200% 缩放下看 4K 图滚轮缩放、PDF 翻页、md/html 长文档首屏，
  视觉与上一版一致（本批没动几何/DPI 逻辑，理论上不受影响，但没有真机视觉基线）。

## §47 1.8.3-fix 批次三（结构评审"还成立"的四项：持锁贴帧 / 分层断言 / 内存总账 / HTML 词法）

| # | 提交 | 做了什么 | 关键数字 |
|---|---|---|---|
| 1 | `8dd38dc` | 视频帧 `Option<RawFrame>` → `Option<Arc<RawFrame>>`，`video_paint` 与顶栏进度条都改成"锁内克隆 `Arc`、锁外贴图"；`with_state` 锁中毒从静默 `None` 改成 `log_error!` + `into_inner()` 取回继续 | 720p 3.6 MB 整帧克隆 **579262 ns** → `Arc` 克隆 **12 ns**；`verify-media.ps1` **15 PASS · 0 FAIL · 0 SKIP** |
| 2 | `3a0d720` | 新增 `scripts/verify-layers.ps1`（11 条断言）+ `ARCH.md` 按代码事实重写 render/app 的 windows 边界；`AGENTS.md` 脚本表加一行 | **11 PASS**；反向测试（往 render 塞一个 `use windows::`）→ **10 PASS · 1 FAIL**、退出码 1 |
| 3 | `915ef49` | 新增 `crates/qlr-render/src/budget.rs`（`Budget`/`Permit`，drop 即归还），接入 `source_cache` / `pdf` 文档槽 / `pagecache`；渲染线程每帧多打一行 `MEM used=..MB cap=256MB` | 100 MB 填充 PDF → `MEM used=100MB cap=256MB`、`SHOW 268ms`、`RENDER ... elapsed=0ms`；8 MP JPEG → `MEM used=39MB` |
| 4 | `eca8801` | `html.rs` 词法改成 `for_each_token`（不再先攒 96 万个 `Vec<Tok>`，标签名复用缓冲）；`push_text` 按"非空白段"整段 `push_str` | 词法 **38.1 → 10.2 ms**；`layout` 全量 **122.7 → 74.8 ms**；8 MB 首屏（400 行）**120.7 → 87.1 ms**；峰值少约 **46 MB** |

**为什么只做这三项**：评审 §6 十项里，§6-1（持锁动窗口）、§6-2（几何单点化）、§6-5（渲染 worker
可重建）**已经过期**——代码里早就做完了（`hide_preview` 的注释直引 #1/#128、`layout.rs` 的
`Layout`/`Opts`/`Bar`、`RENDER_EPOCH` + `check_render_hang()`）。§6-3（`app.rs` 拆分）也已完成。
§6-4（裸 Win32 收口）、§6-6（折行缓存）、§6-7（`PaintBuffer` 复用）留到下一批；
§6-8（空闲唤醒降频）**实测不值得做**：预览窗开着的 30 s 内 CPU 只有 **15.6 ms（单核 0.05%）**，
而且这还是 debug 日志开着（30 s 记了 331 条 `wm=0x0113`）时量的——把 `FOLLOW` 400→1500 ms、
`WATCHDOG` 250→1000 ms 省不下什么，却会拖慢"选中项跟随"和"挂死发现"，不做。

**预算这条线的取舍**：文档槽对大文件是真收益（100 MB 扫描件冷加载 264.63 ms、命中槽 0.02 ms），
所以不能简单砍；但"每处各自守上限"加起来是 64+64+24+256 ≈ 408 MB，再叠一帧 32 MP（128 MB）
能摸到 500 MB。现在是一本 256 MB 的账：**拿不到额度就不常驻**（缓存只影响快慢，不影响对错），
单测 `the_three_caches_fit_or_the_big_document_stays_out` 把"233 MB 进得来 / 200 MB 文档 +
64 MB 缓存进不来"钉死。

**故意没做的**：没有中心调度器、没有回收回调、没有把"上一帧"（24 MB）和"渲染中那一帧"接进预算
（后者是必要内存，拦它等于让预览失败）；`Permit` 带生命周期、单测用私账 `Budget::new(小上限)`，
不碰全局账（否则并行跑的用例会莫名拿不到额度）。

验证：

- `cargo test`：**298 passed / 10 ignored / 0 failed**（app 63+1、core 54、platform 33+3、
  plugin-api 4、plugin-demo 7、plugin-office 11、render 116+6、fuzz 1、malformed 9）。
- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`（含 `--features alloc-stats`）：零输出。
- 端到端（release）：`smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**（SKIP=管理员会话 UIPI 拒托盘
  `0x80070005`）、`verify-media.ps1` **15 PASS · 0 FAIL · 0 SKIP**、`verify-layers.ps1` **11 PASS**、
  `verify-pdf.ps1`（100 MB 填充件）**PASS**。
- **必须人工确认**：200% 缩放下看 4K 图滚轮缩放、PDF 翻页、md/html 长文档首屏，
  视觉与上一版一致（本批没动几何/DPI 逻辑）；以及"预览器占内存"的实际体感是否变好
  （`app.log` 里搜 `MEM` 行即可看到当时的账）。

## §48 1.8.3-fix 批次四（滚一下卡在哪：折行量宽 / HTML 每行分配）

| # | 提交 | 做了什么 | 关键数字 |
|---|---|---|---|
| 1 | `820994f` | `html.rs` 的 `emit_line`/`flush` 原本每行 3–4 次分配（`mem::take` 丢容量 → `trim().to_string()` → `format!("{prefix}{text}")` → `truncate_chars` 再拷一次），改成字段级借用分离（`&self.buf` / `self.buf.trim()`，借不拷）+ 新的 `clip_line(prefix, text)` 一次 `with_capacity` 拼装，落行后 `buf.clear()` 复用容量 | `layout` 全量 **74.8 → 51.2 ms**（233,638 行）；8 MB 首屏（400 行）**87.1 → 62.9 ms**；叠加 #158 流式词法，这条路径从最初 120.7 ms 一路到 62.9 ms（−48%） |
| 2 | `69b9d1a` | `wrap.rs` 的 `fit_prefix` 从"逐字符累加宽度"改成**二分**（宽度对前缀长度单调，二分在字符边界推进，再扫一次找最后可断点）；`chrome.rs` 绘制循环补折行计时/量宽计数/`SLOWWRAP`；新增 `crates/qlr-app/src/wrapcache.rs`（按 `(行号, 样式)` 缓存折行结果，512 条，换宽度或换文件即清空） | 长段落文档（25.2 MB、6648 行 × 340 字）每滚一格 **1359 次量宽 / 12.1 ms → 243 次 / 5.1 ms**；短行文档（12.1 万行）**29 → 5 次量宽 / 0.2 → 0.1 ms** |

**为什么要先加度量**：`SLOWPAINT` 只覆盖真正的 GDI 绘制，而"滚一下卡一下"很可能是折行里的
`GetTextExtentPoint32W`（单次约 21 µs）——这条路径之前**完全没有数字**。现在 `WRAP` 行里有
`量宽 N 次 / x.x ms · 缓存命中 h/m（存 k 条）`，超过 4 ms 还会额外打一条 `SLOWWRAP`
（带折出多少行、吃掉多少原始行、宽度），下一个接手的人不用再猜。

**缓存为什么只对一半文档有用（如实记）**：短行文档一屏 29 行里有 24 行与上一帧相同，
命中率 144/203，量宽 29 → 5 次；而**长段落文档命中率是 0/20**——一行折成 7 行，
一屏只装得下 4 个原始行，滚一格整屏换掉，没有任何重叠。所以那边 5.1 ms 全落在二分那一步上，
不是缓存能救的。缓存第一版只存"折成多行"的结果，短行文档一次都命中不了（`0/203`），
改成"单行也存"才拿到 24/29 的复用——这条写进 CONVENTIONS #161。

**下一步（有数字支撑，本批没做）**：`GetTextExtentExPointW` 一次就能拿到"给定宽度能放下几个字符"，
能把长段落那 243 次量宽压到约 33 次（5.1 ms → 约 0.7 ms）。没做是因为要改
`wrap::push_wrapped` 的度量回调签名，且"能放下几个字符"与现在"宽度严格小于"的口径可能差一个字符，
需要重新建一套对拍测试；本批先把已有的收益落地，不留半截改动。§6-4（裸 Win32 收口残量）、
§6-7（`PaintBuffer` 复用 + 每帧 GDI 计数）同样留到下一批——它们不动用户可见的行为与体感。

验证：

- `cargo test`：**306 passed / 10 ignored / 0 failed**（app 67+1、core 54、platform 33+3、
  plugin-api 4、plugin-demo 7、plugin-office 11、render 120+6、fuzz 1、malformed 9）。
- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`：零输出。
- 折行数字来自真窗口：WMI 起 `qlrust.exe`，`--scroll 5` 连打 6 次触发重绘，读
  `target\release\UserData\logs\app.log` 的 `WRAP` / `SLOWWRAP` 行。
- 新增夹具 `target/bench-text/longlines.txt`（25,240,000 B，6648 行 × 约 340 字）——原来没有
  "长段落"这类文档的夹具，`big_100mb.txt` 全是短行，量不出这个问题。

---

## 2026-12-04 · 自动更新下载/校验（1.15.6 未发版）
- `UpdateManifest` 增直链资产 `download_url`/`size`（GitHub `assets` 优先 `win64` zip，`digest`→sha256）；`net::download_to_file` 流式下载（跟随 302）；手动检查发现新版本即下载到 `data_dir\updates\` 并 SHA256 校验，失败回退下载页。仍**不静默自替换**（无签名 + in-process）。
- 回归：`cargo test -p qlr-core -p qlr-platform -p qlr-app` → core 94、platform 67+4 ignored、app 88+1 ignored 全绿；clippy(-D)/fmt 干净。

## 2026-12-04 · 稳定性专项（核查 + 下载清理护栏）
- 核查多显示器(`window/mod.rs::work_area`+`clamp_into`)、高DPI(`dpi.rs` PerMonitorV2 + `GetDpiForWindow`)、长路径(manifest `longPathAware`)、超大文件(sniff 512B / READ_LIMIT 8MB / MAX_LINES 200k / MAX_IMAGE_PIXELS 50M) 四类护栏均已在 1.8.3/1.0.13 就位。
- 补唯一缺口：`net::download_to_file` 失败时删除空半成品文件；新增单测 `download_rejects_bad_url_without_creating_file`。验证：platform `--lib` 68 passed / 4 ignored，fmt/clippy(-D) 干净。
