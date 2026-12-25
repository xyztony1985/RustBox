//! 通用小工具：JSONC 清洗、灵活取值、URL 处理、HTML 清洗、本机 IP 等。

use serde_json::Value;
use url::Url;

/// 默认 UA：不少 CMS / 图片 CDN 会拦截空 UA 或非浏览器 UA
pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// 去掉 BOM、`//` 与 `/* */` 注释、尾随逗号（字符串内部原样保留）。
/// TVBox 配置由 Gson 解析（严格 JSON），但社区里不少配置带注释/尾逗号，容错一下更稳。
pub fn clean_jsonc(input: &str) -> String {
    let s = input.trim_start_matches('\u{feff}');
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut in_str = false;
    let mut esc = false;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        out.push(c);
        i += 1;
    }

    // 第二遍：去掉 `}` / `]` 之前多余的逗号
    let c2: Vec<char> = out.chars().collect();
    let mut res = String::with_capacity(out.len());
    let mut in_str = false;
    let mut esc = false;
    for idx in 0..c2.len() {
        let ch = c2[idx];
        if in_str {
            res.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                res.push(ch);
            }
            ',' => {
                let mut j = idx + 1;
                while j < c2.len() && c2[j].is_whitespace() {
                    j += 1;
                }
                if j < c2.len() && (c2[j] == '}' || c2[j] == ']') {
                    // 跳过尾随逗号
                } else {
                    res.push(ch);
                }
            }
            _ => res.push(ch),
        }
    }
    res
}

/// 把 JSON 值宽松地转成字符串（number/bool 也接受），null/缺失 → 空串。
pub fn vstr(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => {
            if *b {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        _ => String::new(),
    }
}

/// 取对象字段并转字符串
pub fn field(v: &Value, key: &str) -> String {
    vstr(v.get(key))
}

/// 取对象字段并转整数（数字 / 数字字符串 / 布尔均可）
pub fn field_int(v: &Value, key: &str) -> Option<i64> {
    vint(v.get(key))
}

pub fn vint(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s
            .trim()
            .parse::<i64>()
            .ok()
            .or_else(|| s.trim().parse::<f64>().ok().map(|f| f as i64)),
        Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

/// `scheme://host[:port]`
pub fn origin_of(u: &str) -> String {
    match Url::parse(u) {
        Ok(url) => {
            let mut s = format!("{}://{}", url.scheme(), url.host_str().unwrap_or(""));
            if let Some(p) = url.port() {
                s.push_str(&format!(":{}", p));
            }
            s
        }
        Err(_) => String::new(),
    }
}

/// 作为 Referer 使用的 origin（带结尾 `/`）
pub fn referer_of(u: &str) -> String {
    let o = origin_of(u);
    if o.is_empty() {
        o
    } else {
        format!("{}/", o)
    }
}

/// 把相对地址按 base 解析为绝对地址；已是绝对地址时原样返回。
pub fn abs_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    if rel.starts_with("//") {
        return format!("https:{}", rel);
    }
    if rel.is_empty() {
        return base.to_string();
    }
    match Url::parse(base).and_then(|b| b.join(rel)) {
        Ok(u) => u.to_string(),
        Err(_) => rel.to_string(),
    }
}

/// 判断一个播放地址是否是可以直接播放的媒体直链（m3u8 / mp4 等）
pub fn is_direct_media(u: &str) -> bool {
    let lower = u.trim().to_ascii_lowercase();
    let path = lower.split(|c| c == '?' || c == '#').next().unwrap_or("");
    const EXTS: [&str; 9] = [
        ".m3u8", ".mp4", ".flv", ".mkv", ".ts", ".webm", ".mov", ".m4v", ".mpd",
    ];
    if EXTS.iter().any(|e| path.ends_with(e)) {
        return true;
    }
    lower.contains(".m3u8") || lower.contains(".mp4?")
}

/// URL 查询参数编码
pub fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// 去掉 HTML 标签、解码实体，整理成纯文本剧情简介
pub fn strip_html(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in s.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                if tag.starts_with("br")
                    || tag.starts_with("/p")
                    || tag.starts_with("p ")
                    || tag.starts_with("p>")
                    || tag.starts_with("/div")
                    || tag.starts_with("div")
                {
                    out.push('\n');
                }
            }
            _ => {
                if in_tag {
                    if tag.len() < 16 {
                        tag.push(ch.to_ascii_lowercase());
                    }
                } else {
                    out.push(ch);
                }
            }
        }
    }
    let unescaped = html_escape::decode_html_entities(&out).to_string();
    let mut lines: Vec<String> = Vec::new();
    for line in unescaped.lines() {
        let t = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            lines.push(t);
        }
    }
    lines.join("\n")
}

/// 截断长文本用于错误信息
pub fn short(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_string()
    } else {
        let mut t: String = chars[..max].iter().collect();
        t.push('…');
        t
    }
}

/// 取本机局域网 IP（UDP connect 不会真的发包）
pub fn local_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    if sock.connect("8.8.8.8:80").is_err() {
        return None;
    }
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip.to_string())
    }
}

pub fn now_ts() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonc_strips_comments_and_trailing_commas() {
        let s = "{\n // hi\n \"a\": \"http://x//y\", /* b */ \"b\": [1,2,],\n}";
        let c = clean_jsonc(s);
        let v: Value = serde_json::from_str(&c).unwrap();
        assert_eq!(v["a"], "http://x//y");
        assert_eq!(v["b"][1], 2);
    }

    #[test]
    fn direct_media_detection() {
        assert!(is_direct_media("https://x/a/index.m3u8?sign=1"));
        assert!(is_direct_media("https://x/a/1.mp4"));
        assert!(!is_direct_media("https://v.qq.com/x/cover/abc.html"));
    }

    #[test]
    fn abs_url_join() {
        assert_eq!(
            abs_url("https://cdn.x/a/b/index.m3u8?k=1", "seg1.ts"),
            "https://cdn.x/a/b/seg1.ts"
        );
        assert_eq!(
            abs_url("https://cdn.x/a/b/index.m3u8", "/k/key.bin"),
            "https://cdn.x/k/key.bin"
        );
    }
}
