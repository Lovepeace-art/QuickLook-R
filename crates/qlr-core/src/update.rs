//! 自动更新：清单解析 + 版本比较 + 检查节流（纯逻辑，无 `windows` 依赖，可跨平台单测）。
//!
//! 安全边界（重要）：
//! - 本模块**只解析和比较**，不联网、不下载、不替换文件。联网由 `qlr_platform::net` 负责，
//!   真正装包由用户点开下载页自己完成。
//! - 刻意**不做静默自替换**：本项目无代码签名、且预览内容是 in-process 的，进程内替换自身
//!   二进制/被占用的 dll 会踩一堆坑（见 `docs/dev/RELEASE.md`）。先做"检查 → 提示 → 打开下载页"。
//!
//! 兼容两种清单来源：
//! 1. 自己托管的 `latest.json`：`{ "version": "1.16.0", "url": "...", "sha256": "...", "notes": "..." }`
//! 2. GitHub `releases/latest` API：`{ "tag_name": "v1.16.0", "html_url": "...", "body": "..." }`
//!    （字段名不同，[`UpdateManifest::parse`] 会归一化）

use serde::Deserialize;

/// 环境变量：显式覆盖更新清单地址（一般用配置里的 `update_manifest_url`）。
pub const ENV_UPDATE_URL: &str = "QLRUST_UPDATE_URL";

/// 默认更新清单地址：发布仓的 GitHub `releases/latest` API。
///
/// 作为 `Config::update_manifest_url` 的默认值，这样开箱即用、不会出现"尚未配置更新源"。
/// 维护者可在 `config.json` 里改成本项目自托管的 `latest.json`，或用环境变量
/// `QLRUST_UPDATE_URL` 临时覆盖。
pub const DEFAULT_UPDATE_URL: &str =
    "https://api.github.com/repos/Lovepeace-art/QuickLook-R/releases/latest";

/// 归一化后的更新清单。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    /// 版本号（可能带前导 `v`，比较时会忽略）。
    pub version: String,
    /// 下载 / 发布页地址。空串 = 没有可用链接。
    pub url: String,
    /// 可选 SHA256（给自己托管的包做校验用；GitHub API 不提供）。
    pub sha256: Option<String>,
    /// 可选更新说明。
    pub notes: Option<String>,
    /// 直链下载地址（GitHub release 资产或自托管包）。无则 `None`。
    pub download_url: Option<String>,
    /// 资产大小（字节），未知为 `None`。
    pub size: Option<u64>,
}

/// `parse` 的宽松中间结构：同时接住自托管字段与 GitHub 字段。
#[derive(Debug, Deserialize)]
struct RawManifest {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    tag_name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

/// GitHub release 的一个资产。
#[derive(Debug, Deserialize)]
struct RawAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

impl UpdateManifest {
    /// 解析清单文本。缺版本号视为错误；其余字段宽松。
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawManifest =
            serde_json::from_str(text).map_err(|e| format!("更新清单格式错误：{e}"))?;
        let version = raw.version.or(raw.tag_name).unwrap_or_default();
        if version.trim().is_empty() {
            return Err("更新清单缺少 version / tag_name 字段".to_string());
        }
        let mut sha256 = raw.sha256.filter(|s| !s.trim().is_empty());
        // 从 GitHub 资产里挑一个可下载的 win64 zip（优先名字含 win64）。
        let mut download_url = None;
        let mut size = None;
        let pick = raw
            .assets
            .iter()
            .filter(|a| !a.browser_download_url.trim().is_empty())
            .find(|a| {
                let n = a.name.to_ascii_lowercase();
                n.contains("win64") && n.ends_with(".zip")
            })
            .or_else(|| {
                raw.assets.iter().find(|a| {
                    !a.browser_download_url.trim().is_empty()
                        && a.name.to_ascii_lowercase().ends_with(".zip")
                })
            })
            .or_else(|| {
                raw.assets
                    .iter()
                    .find(|a| !a.browser_download_url.trim().is_empty())
            });
        if let Some(a) = pick {
            download_url = Some(a.browser_download_url.trim().to_string());
            if a.size > 0 {
                size = Some(a.size);
            }
            if sha256.is_none()
                && let Some(d) = &a.digest
                && let Some(hex) = d.trim().strip_prefix("sha256:")
                && !hex.is_empty()
            {
                sha256 = Some(hex.to_ascii_lowercase());
            }
        }
        Ok(UpdateManifest {
            version: version.trim().to_string(),
            url: raw.url.or(raw.html_url).unwrap_or_default(),
            sha256,
            notes: raw.notes.or(raw.body),
            download_url,
            size,
        })
    }
}

/// 版本号拆段：忽略前导 `v`/`V` 和 `-pre`/`+build` 后缀，每段取前导数字（缺省 0）。
fn parts(v: &str) -> Vec<u64> {
    let trimmed = v.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    core.split('.')
        .map(|seg| {
            seg.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
        })
        .map(|digits| digits.parse::<u64>().unwrap_or(0))
        .collect()
}

/// `latest` 是否比 `current` 新（逐段数值比较；长度不同则缺的段按 0）。
pub fn is_newer(current: &str, latest: &str) -> bool {
    let cur = parts(current);
    let new = parts(latest);
    let n = cur.len().max(new.len());
    for i in 0..n {
        let a = *cur.get(i).unwrap_or(&0);
        let b = *new.get(i).unwrap_or(&0);
        if a != b {
            return b > a;
        }
    }
    false
}

/// 距上次检查是否已超过 `interval_hours` 小时。`last` 为 `None`（从没查过）视为该查。
pub fn should_check(last_unix: Option<i64>, now_unix: i64, interval_hours: u64) -> bool {
    match last_unix {
        None => true,
        Some(last) => {
            let interval = (interval_hours as i64).saturating_mul(3600);
            now_unix.saturating_sub(last) >= interval
        }
    }
}

/// 当前 Unix 时间（秒）。取不到就返回 0（视为很久以前，`should_check` 会判该查）。
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 纯 Rust SHA-256（十六进制小写），用于校验下载下来的更新包。零第三方依赖。
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for v in h {
        out.push_str(&format!("{v:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_self_hosted_manifest() {
        let m = UpdateManifest::parse(
            r#"{"version":"1.16.0","url":"https://x/y.zip","sha256":"abc","notes":"hi"}"#,
        )
        .unwrap();
        assert_eq!(m.version, "1.16.0");
        assert_eq!(m.url, "https://x/y.zip");
        assert_eq!(m.sha256.as_deref(), Some("abc"));
        assert_eq!(m.notes.as_deref(), Some("hi"));
    }

    #[test]
    fn parses_github_releases_shape() {
        let m = UpdateManifest::parse(
            r#"{"tag_name":"v1.17.2","html_url":"https://github.com/o/r/releases/tag/v1.17.2","body":"notes"}"#,
        )
        .unwrap();
        assert_eq!(m.version, "v1.17.2");
        assert_eq!(m.url, "https://github.com/o/r/releases/tag/v1.17.2");
        assert_eq!(m.notes.as_deref(), Some("notes"));
        assert!(m.sha256.is_none());
    }

    #[test]
    fn missing_version_is_an_error() {
        assert!(UpdateManifest::parse(r#"{"url":"https://x"}"#).is_err());
        assert!(UpdateManifest::parse("not json").is_err());
    }

    #[test]
    fn is_newer_compares_numerically() {
        assert!(is_newer("1.15.4", "1.15.5"));
        assert!(is_newer("1.15.4", "1.16.0"));
        assert!(
            is_newer("1.9.0", "1.15.0"),
            "不能按字符串比（'1.9' > '1.15' 是错的）"
        );
        assert!(is_newer("1.15.4", "v1.16.0"), "容忍前导 v");
        assert!(!is_newer("1.16.0", "1.16.0"));
        assert!(!is_newer("1.16.0", "1.15.9"));
        assert!(!is_newer("2.0.0", "1.99.99"));
        // 预发布后缀不参与比较
        assert!(!is_newer("1.16.0-beta", "1.16.0"));
    }

    #[test]
    fn sha256_matches_reference_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn github_assets_pick_win64_zip() {
        let j = r#"{"tag_name":"v1.16.0","html_url":"https://github.com/o/r/releases/tag/v1.16.0","assets":[
            {"name":"notes.txt","browser_download_url":"https://x/notes.txt","size":10},
            {"name":"qlrust-1.16.0-win64.zip","browser_download_url":"https://x/a.zip","size":12345,"digest":"sha256:ABCDEF"}
        ]}"#;
        let m = UpdateManifest::parse(j).unwrap();
        assert_eq!(m.download_url.as_deref(), Some("https://x/a.zip"));
        assert_eq!(m.size, Some(12345));
        assert_eq!(m.sha256.as_deref(), Some("abcdef"));
        assert_eq!(m.url, "https://github.com/o/r/releases/tag/v1.16.0");
    }

    #[test]
    fn should_check_respects_interval() {
        let day = 24 * 3600;
        assert!(should_check(None, 1_000_000, 24));
        assert!(!should_check(Some(1_000_000), 1_000_000 + day - 1, 24));
        assert!(should_check(Some(1_000_000), 1_000_000 + day, 24));
        assert!(should_check(Some(1_000_000), 1_000_000 + 2 * day, 24));
    }
}
