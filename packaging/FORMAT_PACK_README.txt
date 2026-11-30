QLRust 可选格式扩展插件
================================

这些是 QLRust 的**可选格式扩展插件**，用来给主程序增加一批常见格式的预览。
插件**源码就在仓库里**（`crates/qlr-plugin-*`，已登记为 workspace members）；正式发布包**不带**这些
可选 dll，需要时自行 `cargo build --release` 构建，把 `target\release\qlr_plugin_*.dll` 复制进主程序的
`plugins\` 目录（与 `qlrust.exe` 同级）即可启用。本地测试构建可直接用
`scripts\pack.ps1 -WithOptionalPlugins`（会把这些 dll 一起打进 `plugins\`）。

启用 / 卸载
----
1. 关闭正在运行的 QLRust。
2. 把构建出的 `qlr_plugin_*.dll` 复制到主程序的 `plugins\` 目录：
   - 便携版：`<主程序目录>\plugins\`
   - 安装版：`%LOCALAPPDATA%\QLRust\plugins\`
3. 重新启动 QLRust，用资源管理器空格预览对应文件即可。
4. 卸载：删除对应的 `*.dll` 即可，主程序不受影响。

各插件覆盖的格式（按插件文件）
----------------------------
- `qlr_plugin_font.dll`      字体文件：`ttf / otf / ttc / otc` —— 显示字体家族名 + 字号阶梯样张。
- `qlr_plugin_textfmt.dll`   文本类：字幕 `srt / vtt / ass / ssa / sub / smi`、邮件 `eml`、
                             Bittorrent 种子 `torrent`、Windows 快捷方式 `lnk`（文本大纲）。
- `qlr_plugin_image.dll`     现代图片 / 相机 RAW：`heic / heif / avif`、`cr2 / cr3 / nef / arw /
                             dng / raf / orf / rw2 / pef / raw` 等（用 Windows 自带 WIC 解码；
                             系统缺对应编解码器时优雅回退为“不支持”）。
- `qlr_plugin_tar.dll`       tar 归档目录列表（纯文本，零依赖）。
- `qlr_plugin_fidelity.dll`  旧版 Office / 其它系统已注册预览处理器的格式
                             （`doc / dot / ppt / pot / pps / rtf / xps` 等）——通过系统
                             `IPreviewHandler` 保真渲染，**需要本机已安装 Office / WPS 等**。

环境与回退
----------
- 字体、字幕/邮件/种子/快捷方式、tar 均为零依赖，任何 Windows 上都可直接用。
- 图片走 Windows 自带 WIC；系统未装相应解码器（如 HEIF/AV1 扩展、相机 RAW 的 Raw Image
  Extension）时该格式回退为“不支持”，不影响其它格式。
- 旧 Office 保真依赖本机已安装的 Office / WPS 提供的预览处理器；没装时这些格式不可预览，
  其余插件不受影响。

说明
----
- 这些插件与主程序内的内置原生渲染互不冲突：内置仍负责 docx / xlsx / pptx / 图片 / PDF /
  音视频 等常用格式（快）；本包只补主程序原本不支持的格式。
- 插件均为独立 DLL，出问题删掉对应 DLL 即可，不会破坏主程序。
