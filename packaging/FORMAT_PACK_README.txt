QLRust 格式扩展包（可选）
================================

这是一个**独立于主安装包**的可选扩展包，用来给 QLRust 增加一批常见格式的预览。
主安装包本身不带这些插件——只有在你需要时，才下载本包并解压覆盖到主程序目录。

安装
----
1. 关闭正在运行的 QLRust。
2. 把本包解压，得到 `plugins\` 文件夹。
3. 将 `plugins\` 里的 `*.dll` 复制到 QLRust 主程序的 `plugins\` 目录（与 `qlrust.exe` 同级的那个）。
   - 便携版：`<主程序目录>\plugins\`
   - 安装版：`%LOCALAPPDATA%\QLRust\plugins\`（若不确定，找 `qlrust.exe` 所在目录下的 `plugins`）
4. 重新启动 QLRust，直接用资源管理器空格预览对应文件即可。

卸载
----
删除上一步复制进去的对应 `*.dll` 即可，主程序不受影响。

随包提供的预览（按插件文件）
----------------------------
- `qlr_plugin_font.dll`      字体文件：`ttf / otf / ttc / otc` —— 显示字体家族名 + 字号阶梯样张。
- `qlr_plugin_textfmt.dll`   文本类：字幕 `srt / vtt / ass / ssa / sub / smi`、邮件 `eml`、
                             Bittorrent 种子 `torrent`、Windows 快捷方式 `lnk`。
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
