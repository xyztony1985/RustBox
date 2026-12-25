//! 直播源解析：支持 M3U（#EXTM3U，group-title / tvg-logo / #EXTVLCOPT）与 TXT（`分组,#genre#`）两种常见格式。

use std::collections::HashMap;

use serde::Serialize;

use crate::config::LiveSource;
use crate::error::AppError;
use crate::httpc;

#[derive(Clone, Debug, Serialize)]
pub struct LiveChannel {
    pub name: String,
    pub url: String,
    pub logo: String,
    /// 是否为浏览器可能播放的 http(s) 地址（rtmp/p2p 等标为 false，前端置灰）
    pub playable: bool,
    /// 频道级自定义 UA / Referer（来自 #EXTVLCOPT），前端播放时透传给代理
    pub ua: String,
    pub referer: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveGroup {
    pub name: String,
    pub channels: Vec<LiveChannel>,
}

pub async fn fetch_groups(
    http: &reqwest::Client,
    src: &LiveSource,
) -> Result<Vec<LiveGroup>, AppError> {
    let headers: Vec<(String, String)> = if src.ua.trim().is_empty() {
        Vec::new()
    } else {
        vec![("User-Agent".to_string(), src.ua.trim().to_string())]
    };
    let text = httpc::get_text(
        http,
        &src.url,
        if headers.is_empty() { None } else { Some(&headers) },
        Some(18),
    )
    .await?;
    Ok(parse_live_text(&text))
}

pub fn parse_live_text(text: &str) -> Vec<LiveGroup> {
    let t = text.trim_start_matches('\u{feff}');
    if t.contains("#EXTINF") || t.trim_start().starts_with("#EXTM3U") {
        parse_m3u(t)
    } else {
        parse_txt(t)
    }
}

struct GroupBuilder {
    order: Vec<String>,
    map: HashMap<String, Vec<LiveChannel>>,
}

impl GroupBuilder {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            map: HashMap::new(),
        }
    }
    fn push(&mut self, group: &str, ch: LiveChannel) {
        let g = {
            let t = group.trim();
            if t.is_empty() {
                "默认分组"
            } else {
                t
            }
        };
        if !self.map.contains_key(g) {
            self.order.push(g.to_string());
        }
        self.map.entry(g.to_string()).or_default().push(ch);
    }
    fn finish(mut self) -> Vec<LiveGroup> {
        self.order
            .into_iter()
            .filter_map(|name| {
                self.map
                    .remove(&name)
                    .map(|channels| LiveGroup { name, channels })
            })
            .collect()
    }
}

fn is_http(u: &str) -> bool {
    u.starts_with("http://") || u.starts_with("https://")
}

/// 取形如 `key="value"` 的属性值（属性名不区分大小写）
fn attr(line: &str, key: &str) -> String {
    let lw = line.to_ascii_lowercase();
    let pat = format!("{}=\"", key.to_ascii_lowercase());
    if let Some(pos) = lw.find(&pat) {
        let rest = &line[pos + pat.len()..];
        if let Some(end) = rest.find('"') {
            return rest[..end].to_string();
        }
    }
    String::new()
}

fn parse_m3u(text: &str) -> Vec<LiveGroup> {
    let mut gb = GroupBuilder::new();
    let mut pending: Option<(String, String, String)> = None; // name, group, logo
    let mut ch_ua = String::new();
    let mut ch_ref = String::new();
    let mut group_override = String::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXTINF") {
            let name = line
                .rsplit_once(',')
                .map(|(_, n)| n.trim().to_string())
                .unwrap_or_default();
            let mut group = attr(line, "group-title");
            if group.trim().is_empty() && !group_override.is_empty() {
                group = group_override.clone();
            }
            let logo = attr(line, "tvg-logo");
            pending = Some((
                if name.is_empty() { "未命名".to_string() } else { name },
                if group.trim().is_empty() { "默认分组".to_string() } else { group },
                logo,
            ));
        } else if let Some(rest) = line.strip_prefix("#EXTGRP:") {
            group_override = rest.trim().to_string();
            if let Some((_, g, _)) = pending.as_mut() {
                if g == "默认分组" {
                    *g = group_override.clone();
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXTVLCOPT:") {
            if let Some((k, v)) = rest.split_once('=') {
                let k = k.trim().to_ascii_lowercase();
                if k.contains("user-agent") {
                    ch_ua = v.trim().to_string();
                } else if k.contains("referrer") || k.contains("referer") {
                    ch_ref = v.trim().to_string();
                }
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some((name, group, logo)) = pending.take() {
            let url = line.to_string();
            let playable = is_http(&url);
            let ch = LiveChannel {
                name: name.clone(),
                url,
                logo,
                playable,
                ua: std::mem::take(&mut ch_ua),
                referer: std::mem::take(&mut ch_ref),
            };
            gb.push(&group, ch);
        } else {
            // URL 行但没有 EXTINF
            ch_ua.clear();
            ch_ref.clear();
        }
    }
    gb.finish()
}

fn parse_txt(text: &str) -> Vec<LiveGroup> {
    let mut gb = GroupBuilder::new();
    let mut cur = "默认分组".to_string();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        if line.contains(",#genre#") {
            let g = line.split(",#genre#").next().unwrap_or("").trim();
            if !g.is_empty() {
                cur = g.to_string();
            }
            continue;
        }
        let Some((name, rest)) = line.split_once(',') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let urls: Vec<&str> = rest
            .split('#')
            .map(|u| u.trim())
            .filter(|u| !u.is_empty() && u.contains("://"))
            .collect();
        let n = urls.len();
        for (i, u) in urls.into_iter().enumerate() {
            let nm = if n > 1 {
                format!("{} ({})", name, i + 1)
            } else {
                name.to_string()
            };
            let ch = LiveChannel {
                name: nm,
                url: u.to_string(),
                logo: String::new(),
                playable: is_http(u),
                ua: String::new(),
                referer: String::new(),
            };
            gb.push(&cur, ch);
        }
    }
    gb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_txt_live() {
        let t = "央视频道,#genre#\nCCTV-1,http://a.com/1.m3u8#http://b.com/1.m3u8\nCCTV-2,http://a.com/2.m3u8\n\n卫视,#genre#\n湖南卫视,http://a.com/hn.m3u8\n";
        let gs = parse_live_text(t);
        assert_eq!(gs.len(), 2);
        assert_eq!(gs[0].name, "央视频道");
        assert_eq!(gs[0].channels.len(), 3);
        assert_eq!(gs[0].channels[1].name, "CCTV-1 (2)");
        assert_eq!(gs[1].channels[0].name, "湖南卫视");
    }

    #[test]
    fn parse_m3u_live() {
        let t = "#EXTM3U\n#EXTINF:-1 tvg-logo=\"http://x/l.png\" group-title=\"央视\",CCTV-1\n#EXTVLCOPT:http-user-agent=Foo/1.0\nhttp://a.com/1.m3u8\n#EXTINF:-1 group-title=\"卫视\",湖南卫视\nhttp://a.com/2.m3u8\n#EXTINF:-1,无分组\nrtmp://a.com/live\n";
        let gs = parse_live_text(t);
        assert_eq!(gs.len(), 3);
        assert_eq!(gs[0].channels[0].ua, "Foo/1.0");
        assert_eq!(gs[0].channels[0].logo, "http://x/l.png");
        assert_eq!(gs[1].channels.len(), 1);
        assert_eq!(gs[2].name, "默认分组");
        assert!(!gs[2].channels[0].playable);
    }
}
