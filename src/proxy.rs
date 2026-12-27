//! 播放代理、HLS(m3u8) 重写、图片代理。
//!
//! 为什么需要服务端代理：
//! 1. 浏览器 `<video>` / hls.js 无法自定义 `Referer`、`User-Agent`，大量 CDN 有防盗链；
//! 2. 跨域（CORS）限制；
//! 3. m3u8 内的分片 / 密钥多为相对地址，由服务端统一重写为同源代理地址最稳。

use std::time::Duration;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures::TryStreamExt;
use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::server::AppState;
use crate::util::{abs_url, enc, origin_of, DEFAULT_UA};

#[derive(Deserialize)]
pub struct ProxyQuery {
    pub url: String,
    #[serde(rename = "ref", default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub ua: Option<String>,
}

#[derive(Deserialize)]
pub struct ImageQuery {
    pub url: String,
    #[serde(rename = "ref", default)]
    pub referer: Option<String>,
}

/// 构造同源播放代理地址（可带 referer / ua）
pub fn build_proxy_url(target: &str, referer: Option<&str>, ua: Option<&str>) -> String {
    let mut s = format!("/api/proxy?url={}", enc(target));
    if let Some(r) = referer {
        let r = r.trim();
        if !r.is_empty() {
            s.push_str("&ref=");
            s.push_str(&enc(r));
        }
    }
    if let Some(u) = ua {
        let u = u.trim();
        if !u.is_empty() {
            s.push_str("&ua=");
            s.push_str(&enc(u));
        }
    }
    s
}

// ───────────────────────────── 播放代理 ─────────────────────────────

pub async fn proxy_handler(
    State(st): State<AppState>,
    Query(q): Query<ProxyQuery>,
    req_headers: HeaderMap,
) -> Response {
    match proxy_inner(&st, q, &req_headers).await {
        Ok(r) => r,
        Err(e) => (e.status, format!("proxy error: {}", e.msg)).into_response(),
    }
}

async fn proxy_inner(
    st: &AppState,
    q: ProxyQuery,
    req_headers: &HeaderMap,
) -> Result<Response, AppError> {
    let ProxyQuery { url, referer, ua } = q;
    let target_raw = url.trim().to_string();
    let parsed = Url::parse(&target_raw).map_err(|_| AppError::bad("url 参数非法"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::bad("仅支持代理 http/https 地址"));
    }
    let ua_s = ua
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let ref_s = referer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let ua_eff = ua_s.as_deref().unwrap_or(DEFAULT_UA);

    let mut rb = st
        .http
        .get(parsed)
        .timeout(Duration::from_secs(30))
        .header(header::USER_AGENT, ua_eff)
        .header(header::ACCEPT, "*/*");
    if let Some(r) = ref_s.as_deref() {
        rb = rb.header(header::REFERER, r);
    }
    if let Some(rg) = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        rb = rb.header(header::RANGE, rg);
    }

    let resp = rb.send().await?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let path_lower = final_url
        .split(|c| c == '?' || c == '#')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let ct_says_m3u8 = ct.contains("mpegurl") || ct.contains("m3u8");
    let ct_textual = ct.starts_with("text/plain")
        || ct.contains("octet-stream")
        || ct.contains("json")
        || ct.is_empty();
    let size_small = resp.content_length().map(|n| n < 2_000_000).unwrap_or(true);

    // 可能是 m3u8：按文本读取并重写；否则进入流式透传分支
    if status.is_success() && (ct_says_m3u8 || path_lower.ends_with(".m3u8") || (ct_textual && size_small))
    {
        let text = resp.text().await?;
        if text.contains("#EXTM3U") || text.contains("#EXT-X-") {
            // v0.3.45：m3u8 广告过滤（开关在播放界面「更多」里，默认开）：清理插播广告分片后再改写
            let clean = crate::adfilter::filter_if_enabled(&text);
            let rewritten = rewrite_m3u8(&clean, &final_url, ref_s.as_deref(), ua_s.as_deref());
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Body::from(rewritten))
                .unwrap());
        }
        // 不是 m3u8：原样返回文本（常见于解析接口返回的错误信息/HTML）
        let ct_out = if ct.is_empty() || ct.contains("octet-stream") {
            "text/plain; charset=utf-8"
        } else {
            ct.as_str()
        };
        return Ok(Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, ct_out)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Body::from(text))
            .unwrap());
    }

    // 流式透传（mp4 / ts / 图片 / 错误响应等）
    let mut builder = Response::builder().status(status);
    {
        let h = builder.headers_mut().unwrap();
        for name in [
            header::CONTENT_TYPE,
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::LAST_MODIFIED,
            header::ETAG,
            header::CACHE_CONTROL,
        ] {
            if let Some(v) = resp.headers().get(&name) {
                h.insert(name, v.clone());
            }
        }
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    let stream = resp
        .bytes_stream()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e));
    Ok(builder.body(Body::from_stream(stream)).unwrap())
}

/// 重写 m3u8：普通行（分片/子清单）与 `URI="..."` 属性（密钥、init 段、备用音轨等）全部改为代理地址。
fn rewrite_m3u8(text: &str, base: &str, referer: Option<&str>, ua: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len() * 2 + 64);
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with('#') {
            if line.contains("URI=\"") {
                let mut res = String::with_capacity(line.len() + 64);
                let mut rest = line;
                while let Some(pos) = rest.find("URI=\"") {
                    let (before, after) = rest.split_at(pos + 5);
                    res.push_str(before);
                    if let Some(end) = after.find('"') {
                        let uri = &after[..end];
                        if uri.starts_with("/api/proxy") || uri.starts_with("data:") {
                            res.push_str(uri);
                        } else {
                            let abs = abs_url(base, uri);
                            res.push_str(&build_proxy_url(&abs, referer, ua));
                        }
                        rest = &after[end..];
                    } else {
                        rest = after;
                    }
                }
                res.push_str(rest);
                out.push_str(&res);
            } else {
                out.push_str(line);
            }
        } else if line.starts_with("/api/proxy") {
            out.push_str(line);
        } else {
            let abs = abs_url(base, t);
            out.push_str(&build_proxy_url(&abs, referer, ua));
        }
        out.push('\n');
    }
    out
}

// ───────────────────────────── 图片代理 ─────────────────────────────

pub async fn image_handler(State(st): State<AppState>, Query(q): Query<ImageQuery>) -> Response {
    match image_inner(&st, q).await {
        Ok(r) => r,
        Err(_) => (StatusCode::NOT_FOUND, "image load failed").into_response(),
    }
}

async fn image_inner(st: &AppState, q: ImageQuery) -> Result<Response, AppError> {
    let raw = q.url.trim();
    let url = if let Some(rest) = raw.strip_prefix("//") {
        format!("https:{}", rest)
    } else {
        raw.to_string()
    };
    let parsed = Url::parse(&url).map_err(|_| AppError::bad("bad image url"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::bad("bad scheme"));
    }
    let refr = q
        .referer
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}/", origin_of(&url)));
    let resp = st
        .http
        .get(parsed)
        .timeout(Duration::from_secs(12))
        .header(header::REFERER, refr)
        .header(
            header::ACCEPT,
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
        )
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(AppError::upstream("image upstream status"));
    }
    if resp.content_length().unwrap_or(0) > 10 * 1024 * 1024 {
        return Err(AppError::bad("image too large"));
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|s| s.to_ascii_lowercase().starts_with("image/"))
        .unwrap_or("image/jpeg")
        .to_string();
    let bytes = resp.bytes().await?;
    let ct_hv = HeaderValue::from_str(&ct).unwrap_or(HeaderValue::from_static("image/jpeg"));
    Ok((
        [
            (header::CONTENT_TYPE, ct_hv),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            ),
            (
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ),
        ],
        bytes,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_relative_and_uri_attrs() {
        let m3u = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:10,\nseg1.ts\nhttps://other.com/seg2.ts?x=1\n";
        let out = rewrite_m3u8(m3u, "https://cdn.x/a/b/index.m3u8?t=1", Some("https://cdn.x/"), None);
        assert!(out.contains("URI=\"/api/proxy?url="));
        assert!(out.contains("key.bin"));
        assert!(out.contains("/api/proxy?url=https%3A%2F%2Fcdn.x%2Fa%2Fb%2Fseg1.ts"));
        assert!(out.contains("ref=https%3A%2F%2Fcdn.x%2F"));
        assert!(out.contains("/api/proxy?url=https%3A%2F%2Fother.com%2Fseg2.ts%3Fx%3D1"));
    }
}
