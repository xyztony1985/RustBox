//! 播放地址解析：
//! - 直链（m3u8/mp4/...）直接返回
//! - 网页地址：并发尝试配置里的 `parses`（type 0 = 网页解析 / type 1 = JSON 解析），
//!   取第一个成功解析出媒体地址的结果；全部失败时返回每个解析器的失败原因。

use std::sync::OnceLock;
use std::time::Duration;

use futures::stream::{self, StreamExt};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::config::ParseRule;
use crate::util::{is_direct_media, short};

#[derive(Clone, Debug, Serialize)]
pub struct Tried {
    pub name: String,
    pub error: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResolveOutcome {
    pub ok: bool,
    pub raw_url: String,
    pub via: String,
    pub error: String,
    pub tried: Vec<Tried>,
}

enum PRes {
    Ok(String),
    Err(String),
}

const PARSE_TIMEOUT_SECS: u64 = 8;
const MAX_PARSE_TRIES: usize = 24;
const PARSE_CONCURRENCY: usize = 4;

pub async fn resolve(
    http: &reqwest::Client,
    url: &str,
    parses: &[ParseRule],
    force: Option<usize>,
) -> ResolveOutcome {
    let raw = url.trim();
    let url = if let Some(rest) = raw.strip_prefix("//") {
        format!("https://{}", rest)
    } else {
        raw.to_string()
    };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        let scheme = url.split(':').next().unwrap_or("").to_string();
        return ResolveOutcome {
            ok: false,
            raw_url: url,
            via: String::new(),
            error: format!("非 HTTP(S) 播放地址（{}），网页播放器无法直接播放", short(&scheme, 16)),
            tried: Vec::new(),
        };
    }
    if is_direct_media(&url) {
        return ResolveOutcome {
            ok: true,
            raw_url: url,
            via: "直链".to_string(),
            error: String::new(),
            tried: Vec::new(),
        };
    }

    let candidates: Vec<(usize, ParseRule)> = match force {
        Some(i) => parses
            .get(i)
            .map(|p| vec![(i, p.clone())])
            .unwrap_or_default(),
        None => parses.iter().cloned().enumerate().collect(),
    };
    if candidates.is_empty() {
        let msg = if force.is_some() {
            "指定的解析线路不存在（配置里没有该索引的解析器）"
        } else {
            "配置里没有可用的解析器 (parses)，且该播放地址不是直链"
        };
        return ResolveOutcome {
            ok: false,
            raw_url: url,
            via: String::new(),
            error: msg.to_string(),
            tried: Vec::new(),
        };
    }

    let mut stream = stream::iter(candidates.into_iter().take(MAX_PARSE_TRIES))
        .map(|(i, rule): (usize, ParseRule)| {
            let http = http.clone();
            let target = url.clone();
            async move {
                let r = try_rule(&http, &rule, &target).await;
                (i, rule.name.clone(), r)
            }
        })
        .buffer_unordered(PARSE_CONCURRENCY);

    let mut tried: Vec<Tried> = Vec::new();
    let mut last_err = String::new();
    while let Some((_i, name, r)) = stream.next().await {
        match r {
            PRes::Ok(u) => {
                return ResolveOutcome {
                    ok: true,
                    raw_url: u,
                    via: format!("解析 · {}", name),
                    error: String::new(),
                    tried,
                };
            }
            PRes::Err(e) => {
                last_err = e.clone();
                if tried.len() < MAX_PARSE_TRIES {
                    tried.push(Tried { name, error: e });
                }
            }
        }
    }
    let _ = last_err;
    ResolveOutcome {
        ok: false,
        raw_url: url.clone(),
        via: String::new(),
        error: format!("{} 个解析器均未解析出播放地址", tried.len()),
        tried,
    }
}

async fn try_rule(http: &reqwest::Client, rule: &ParseRule, url: &str) -> PRes {
    let target = format!("{}{}", rule.url.trim(), url);
    let mut rb = http
        .get(&target)
        .timeout(Duration::from_secs(PARSE_TIMEOUT_SECS));
    for (k, v) in &rule.headers {
        if crate::httpc::valid_header(k, v) {
            rb = rb.header(k.trim(), v.trim());
        }
    }
    let resp = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return PRes::Err(if e.is_timeout() {
                "请求超时".to_string()
            } else {
                format!("请求失败: {}", short(&e.to_string(), 80))
            })
        }
    };
    let status = resp.status();
    if !status.is_success() {
        return PRes::Err(format!("HTTP {}", status.as_u16()));
    }
    let body = match resp.text().await {
        Ok(t) => t,
        Err(e) => return PRes::Err(format!("读取响应失败: {}", short(&e.to_string(), 60))),
    };
    let found = if rule.ptype == 1 {
        extract_json_url(&body).or_else(|| extract_media_url(&body))
    } else {
        extract_media_url(&body)
    };
    match found {
        Some(u) => PRes::Ok(u),
        None => PRes::Err("返回内容中没有 m3u8/mp4 地址".to_string()),
    }
}

/// 从 JSON 解析器的返回体中提取播放地址（url / data.url / data 为字符串 / video 等）
fn extract_json_url(body: &str) -> Option<String> {
    let t = body.trim().trim_start_matches('\u{feff}');
    let v: Value = serde_json::from_str(t).ok().or_else(|| {
        let a = t.find('{')?;
        let b = t.rfind('}')?;
        if a < b {
            serde_json::from_str::<Value>(&t[a..=b]).ok()
        } else {
            None
        }
    })?;
    let mut cands: Vec<String> = Vec::new();
    let push_opt = |cands: &mut Vec<String>, x: Option<&Value>| {
        if let Some(Value::String(s)) = x {
            let s = s.trim();
            if s.starts_with("http://") || s.starts_with("https://") {
                cands.push(s.to_string());
            } else if let Some(rest) = s.strip_prefix("//") {
                cands.push(format!("https://{}", rest));
            }
        }
    };
    push_opt(&mut cands, v.get("url"));
    if let Some(d) = v.get("data") {
        if let Value::String(s) = d {
            let s = s.trim();
            if s.starts_with("http://") || s.starts_with("https://") {
                cands.push(s.to_string());
            }
        } else if d.is_object() {
            push_opt(&mut cands, d.get("url"));
            push_opt(&mut cands, d.get("video"));
            push_opt(&mut cands, d.get("play_url"));
        }
    }
    push_opt(&mut cands, v.get("video"));
    // 优先直链媒体
    let direct = cands.iter().find(|u| is_direct_media(u)).cloned();
    direct.or_else(|| cands.into_iter().next())
}

/// 从 HTML/JS 文本里提取第一个 m3u8 / mp4 / flv 地址（兼容 `\/` 转义与 `&amp;`）
fn extract_media_url(body: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"https?://[^\s"'<>\\]+?\.(?:m3u8|mp4|flv)(?:\?[^\s"'<>\\]*)?"#).unwrap()
    });
    let unescaped = body
        .replace("\\/", "/")
        .replace("\\u0026", "&")
        .replace("&amp;", "&");
    let trim_punct = |u: &str| -> String {
        u.trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ']' | '}' | '.' | '"' | '\''))
            .to_string()
    };
    let mut other: Option<String> = None;
    for m in re.find_iter(&unescaped) {
        let u = trim_punct(m.as_str());
        if !u.starts_with("http") || u.len() < 16 {
            continue;
        }
        let path = u.split('?').next().unwrap_or("").to_ascii_lowercase();
        if path.ends_with(".m3u8") {
            return Some(u);
        }
        if other.is_none() {
            other = Some(u);
        }
    }
    other
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_from_escaped_html() {
        let body = r#"<script>var player_aaaa={"flag":"play","encrypt":0,"url":"https:\/\/cdn.x.com\/2026\/a\/index.m3u8?sign=abc\u0026t=1"}</script>"#;
        assert_eq!(
            extract_media_url(body).unwrap(),
            "https://cdn.x.com/2026/a/index.m3u8?sign=abc&t=1"
        );
    }

    #[test]
    fn json_parser_result() {
        let body = r#"{"code":200,"url":"https://cdn.x.com/a/index.m3u8"}"#;
        assert_eq!(extract_json_url(body).unwrap(), "https://cdn.x.com/a/index.m3u8");
        let body2 = r#"{"code":200,"data":{"url":"https://cdn.x.com/b.m3u8"}}"#;
        assert_eq!(extract_json_url(body2).unwrap(), "https://cdn.x.com/b.m3u8");
    }
}
