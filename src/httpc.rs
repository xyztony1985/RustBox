//! HTTP 客户端与文本抓取辅助。

use std::time::Duration;

use crate::error::AppError;
use crate::util::DEFAULT_UA;

pub fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(DEFAULT_UA)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::limited(8))
        .pool_max_idle_per_host(8)
        .build()
        .expect("build http client")
}

/// 校验 name/value 是否为合法的 HTTP Header，避免配置里的脏数据让请求构造 panic / 失败。
pub fn valid_header(k: &str, v: &str) -> bool {
    use reqwest::header::{HeaderName, HeaderValue};
    let k = k.trim();
    let v = v.trim();
    !k.is_empty()
        && !v.is_empty()
        && HeaderName::from_bytes(k.as_bytes()).is_ok()
        && HeaderValue::from_str(v).is_ok()
}

/// GET 文本；`headers` 会覆盖默认 UA 等同名头，`timeout_secs` 为本次请求单独超时。
pub async fn get_text(
    client: &reqwest::Client,
    url: &str,
    headers: Option<&[(String, String)]>,
    timeout_secs: Option<u64>,
) -> Result<String, AppError> {
    let mut rb = client.get(url);
    if let Some(hs) = headers {
        for (k, v) in hs {
            if valid_header(k, v) {
                rb = rb.header(k.trim(), v.trim());
            }
        }
    }
    if let Some(t) = timeout_secs {
        rb = rb.timeout(Duration::from_secs(t));
    }
    let resp = rb.send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AppError::upstream(format!(
            "上游返回 HTTP {} ({})",
            status.as_u16(),
            crate::util::short(url, 80)
        )));
    }
    let bytes = resp.bytes().await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}
