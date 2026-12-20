# 更新日志（CHANGELOG）

> 完整历史发布见 **GitHub Releases**（tag：`v1.8.2` … `v1.15.15`）。下方只记录仓库内的工程化变更。

## 1.15.15（2026-12-20）— 文件夹预览 + 悬停内容卡片 + 拖边/滚动条手感重做

### 新增功能

- 文件夹预览：`Kind::Folder` + `qlr-platform::folder`（单层枚举、属性过滤）+ 列表视图 + 底栏计数 + 后台递归总大小（120 ms 节流，可取消）。
- 悬停内容卡片：`thumbnail` 异步段（LRU 64、`inflight` 去重、失败也缓存）+ `window/thumb_card` 绘制原语 + 400 ms 悬停状态机；文本/代码/Markdown/HTML/SVG/PDF 首页/表格 走 `window/snapshot` 自己渲染，docx/pptx/xps 不弹卡。
- 压缩包预览底栏：条目数 + 解压后大小 + 包体大小。

### 体验优化

- 拖边改大小：同尺寸短路、右边缘可拖（`scrollbar_gutter`）、悬停即出双向箭头（`sync_edge_cursor` 统一屏幕坐标）、改完保留视图位置、只重画受影响区。
- 滚动条：12 → 6 px；`scrollbar_drag_at` 改为现算面积，点灰条即可拖；PDF 滚到底贴底、页码取 `PdfFlow::main_page`。
- 文本/Markdown 末行不再被裁（`visible_rows` 走 `rows_in(frame(hwnd).content)`）。
- 「在其他应用打开」按选中项分流；图片换文件复用 GPU 层（41 ms → 1 ms）；视频进度条只由浮层画。

### 问题修复

- 打开外部程序后复核置顶（`retopmost_after_open`：立即 / 1.5 s / 失活）。
- 悬停提示气泡抽成 `paint_hint()` 并在各通道收尾补画，不再被内容盖住。

### 其他变更

- `scripts/pack.ps1` 全部 7 个插件 dll 随包（废除 CONVENTIONS #194 的可选插件约定）。
- 版本号三处同步到 1.15.15；dev 日志中的 1.15.16 / 1.15.17 为内部编号。

## 1.15.14（2026-12-19）— 图片 GPU 直出 + 视频浮层，滚轮缩放不闪不错位

1.15.13 之后三天（12-17 → 12-19）的所有改动统一发布为 1.15.14；仓内 dev 日志里的
1.15.15 / 1.15.17 / 1.15.19–1.15.26 都是内部临时编号，从未单独发布。

### 新增功能

- 设置新增「图片缩放动画」：开 = 图片滚轮缩放 480 ms 平滑过渡，关 = 一格一跳瞬时落定（默认关）。

### 体验优化

- 图片预览改为 GPU 直出（无窗口 DirectComposition 交换链）：放大时不再黑边、不再卡顿，交换链随视口重建。
- 图片滚轮缩放改为「窗口与画面同尺寸」：上限铺满工作区、下限只留顶栏，1.1× / 档。
- 视频顶栏与进度条改走 DirectComposition 浮层，缩放时与画面同帧到位，不再闪烁、不再错位重影。
- 图片预览不再绘制系统窗口投影（GPU 层直出，避免边缘黑边）。

### 问题修复

- 修复视频缩放到最小时窗口变成方形（缩放下限没按画面比例夹）。
- 修复从一段视频切到另一段视频时残留上一条顶栏/进度条（复用浮层前先挂起）。
- 修复视频缩放时顶栏与进度条重绘闪烁、中间透出底下窗口。
- 修复图片缩放后顶栏按钮被拉扁/裁掉、顶栏下方白边闪过。
- 修复图片放大后出现黑边。
- 修复常驻久了按空格有时选不到资源管理器里的选中项（选区兜底重试）。
- 修复在视频预览里按空格会误切文件（视频里空格只暂停）。
- 修复从视频切到图片时闪一下旧视频画面、托盘双击重开已关闭的视频。
- 修复从视频切到图片时视频的进度条残留在图片上（图片走 GPU 位图层，撤浮层的分支被整段跳过；且释放浮层要先解挂内容再提交，不能只丢句柄）。
## 1.15.13（2026-12-16）— 今晚汇总：七条反馈 + 图片缩放平滑动画

本次更新汇总今晚的反馈修复与图片缩放体验优化。

- 新增「图片缩放动画」设置：默认开启，图片滚轮缩放以 480ms 平滑过渡；关闭后每档 1.1× 一步到位。
- 新增「隐藏系统托盘」设置：隐藏托盘图标，并说明恢复方式（设置 `hide_tray=false` 重启，或运行 `qlrust.exe --settings`）。
- 拖动预览窗口位置时，鼠标指针改为手形。
- 重做图片滚轮缩放动画：480ms 平滑补间、2ms 高精度采样，并预渲染终点清晰帧，消除画面模糊与抖动；每档仍为 1.1×，只影响图片。
- 自动更新改用系统代理，不再绕过系统代理设置。
- 删除托盘中失效的「关于」项，保留「检查更新…」。
- 修复取消「窗口置顶」后，用其他应用打开仍保持置顶的问题。
- 更新时保留 `UserData` 用户配置；隐藏系统托盘后不再误报托盘失败。
- 版本号统一为 1.15.13；今晚文档中的 1.15.14 是内部试验临时号，从未对外发布。发布包附带全部 7 个 DLL 插件；旧版本产物已清理。
- 同步更新 LOG / STATUS / HANDOFF / CONVENTIONS 与 CHANGELOG。
## 1.15.11（2026-12-13）— 质量优化 + 移除放大镜 + 自动更新体验修复

用户反馈「检查更新还是下载到文件夹里，没有自动覆盖」。按本机 `UserData\logs\app.log` 实跑日志排查，
**自动覆盖其实成功了**（更新后 exe 为 1.15.11、全部文件于 22:38 被 robocopy 替换）；真正的问题是下载
全程无进度（22 MB 约 5 分钟、托盘毫无反馈），加上更新残留未清理，让人误以为"只下载没安装"。

- **下载进度**：`qlr-platform/src/net.rs` 新增 `download_to_file_with_progress`（读 Content-Length，
  按约 512 KiB / 150 ms 节流回调）；`qlr-app/src/app/update.rs` 下载时把百分比刷到托盘 tooltip，
  每 10% 记一条日志，结束后恢复默认提示。
- **残留清理**：新增 `update::cleanup_stale()`，启动时删 `updates\staging-*`、遗留 `*.zip`、`apply-update.ps1`。
- **更新器加固**：`UPDATE_SCRIPT` 改用 `%SystemRoot%\System32\robocopy.exe` 绝对路径、写
  `UserData\logs\apply-update.log`、清理 staging 失败重试 5 次。
- **文案纠正**：设置页原写"不自动下载替换"，与 1.15.8 起行为不符，改为自动下载/校验/覆盖/重启。

验证：fmt 0、clippy（`--all-targets -- -D warnings`）0、`cargo test --workspace -- --test-threads=1`
**500 passed / 0 failed / 17 ignored**（新增 `cleanup_stale_dir_removes_staging_zip_and_script_only`）、
`verify-docsync` 8/0、`verify-prod-panics` 3/0、`verify-unsafe-safety` 2/0。真机下载进度因沙箱无外网未端到端验证。

**工程质量与文档（同版本一并包含）**：本轮为工程/质量优化，不改变用户可见功能：

- **README 全面实测重写**：版本号、内置扩展名总数、包体/内存等数字全部改为脚本实测真值，并新增
  `scripts/verify-docsync.ps1` 守卫（README 与 cargo/代码真值不一致即 FAIL），杜绝再次"过时"。
- **健壮性**：盘点生产代码的 `unwrap/expect/panic`（结论：均已确认为不变式安全、畸形输入不可触发），
  新增 `scripts/verify-prod-panics.ps1` 棘轮守卫，防止后续新增可触发 panic。
- **unsafe 审计**：新增 `docs/dev/UNSAFE.md` 与 `scripts/verify-unsafe-safety.ps1`；给 9 处宿主/平台侧
  FFI 边界逐点补 `// SAFETY:` 说明，插件侧由 ABI 白名单契约统一担保。
- **测试台账**：新增 `docs/dev/TESTS-IGNORED.md`，把全部 `#[ignore]` 测试按"硬件 / 基准 / 夹具"三类
  归档并给出精确跑法。
- **文档**：新增本文件与 `docs/TROUBLESHOOTING.md`。
- **移除「放大镜」功能**：删除按住 Shift 唤出的 220×220 屏幕像素放大镜头、Shift+滚轮调倍数，以及设置页「快捷键」里对应的改键项与 `hotkeys.lens_hold` 配置；清理全部相关绘制/输入/常量/文档与截图（`docs/screenshots/preview-lens.png`）。代码零 `lens` 残留，纯位图预览不再有该叠加层。
- **版本三处同步升 1.15.11**（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md`）。
