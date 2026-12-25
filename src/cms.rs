//! 苹果 CMS（MacCMS v10）协议适配器：首页分类、分类列表、搜索、详情、播放线路解析。
//!
//! 典型接口：`https://host/api.php/provide/vod/`
//! - 列表：`?ac=videolist&t=<分类>&pg=<页码>`（部分接口只认 `ac=list`，做自动回退）
//! - 搜索：`?ac=videolist&wd=<关键词>&pg=1`
//! - 详情：`?ac=videolist&ids=<id>`（回退 `ac=detail&ids=`）

use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::config::Site;
use crate::error::AppError;
use crate::httpc;
use crate::util::{field, field_int, origin_of, short, strip_html};

#[derive(Clone, Debug, Serialize, Default)]
pub struct VideoItem {
    pub id: String,
    pub name: String,
    pub pic: String,
    pub remarks: String,
    pub year: String,
    pub type_name: String,
    pub score: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Episode {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PlaySource {
    pub name: String,
    pub episodes: Vec<Episode>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ListPage {
    pub categories: Vec<Category>,
    pub items: Vec<VideoItem>,
    pub page: i64,
    pub pagecount: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoDetail {
    pub id: String,
    pub name: String,
    pub pic: String,
    pub remarks: String,
    pub year: String,
    pub area: String,
    pub lang: String,
    pub type_name: String,
    pub score: String,
    pub actor: String,
    pub director: String,
    pub content: String,
    pub time: String,
    pub sources: Vec<PlaySource>,
}

const REQ_TIMEOUT_SECS: u64 = 10;

/// 拼出最终请求地址：保留 api 自带查询串，先附加 ext 参数，再附加本次参数
pub fn api_with(
    api: &str,
    ext: &[(String, String)],
    params: &[(&str, &str)],
) -> Result<String, AppError> {
    let trimmed = api.trim().trim_end_matches('?').trim_end_matches('&');
    let mut u = Url::parse(trimmed)
        .map_err(|e| AppError::bad(format!("站点 API 地址非法: {} ({})", short(trimmed, 80), e)))?;
    {
        let mut qp = u.query_pairs_mut();
        for (k, v) in ext {
            if !k.is_empty() {
                qp.append_pair(k, v);
            }
        }
        for (k, v) in params {
            qp.append_pair(k, v);
        }
    }
    Ok(u.to_string())
}

async fn request(
    http: &reqwest::Client,
    site: &Site,
    params: &[(&str, &str)],
) -> Result<Value, AppError> {
    let url = api_with(&site.api, &site.ext, params)?;
    let text = httpc::get_text(http, &url, None, Some(REQ_TIMEOUT_SECS)).await?;
    parse_json_body(&text).map_err(|e| AppError::upstream(format!("接口返回无法解析: {}", e)))
}

/// 兼容纯 JSON、带 BOM / 前后杂字符 / JSONP 包裹的响应
pub fn parse_json_body(text: &str) -> Result<Value, String> {
    let t = text.trim().trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        return Ok(v);
    }
    if let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) {
        if a < b {
            if let Ok(v) = serde_json::from_str::<Value>(&t[a..=b]) {
                return Ok(v);
            }
        }
    }
    Err(format!("非 JSON 内容: {}", short(t, 60)))
}

fn ok_code(v: &Value) -> bool {
    match field_int(v, "code") {
        Some(c) => c == 1 || c == 200,
        None => true,
    }
}

fn msg_of(v: &Value) -> String {
    let m = field(v, "msg");
    if !m.trim().is_empty() {
        return format!("接口提示: {}", short(m.trim(), 80));
    }
    let m = field(v, "message");
    if !m.trim().is_empty() {
        return format!("接口提示: {}", short(m.trim(), 80));
    }
    "接口返回失败".to_string()
}

fn normalize_pic(p: &str, api: &str) -> String {
    let p = p.trim();
    if p.is_empty() {
        return String::new();
    }
    if p.starts_with("http://") || p.starts_with("https://") {
        return p.to_string();
    }
    if p.starts_with("//") {
        return format!("https:{}", p);
    }
    if p.starts_with('/') {
        return format!("{}{}", origin_of(api), p);
    }
    p.to_string()
}

fn item_from(v: &Value, api: &str) -> VideoItem {
    let type_name = {
        let t = field(v, "type_name").trim().to_string();
        if t.is_empty() {
            field(v, "vod_class").trim().to_string()
        } else {
            t
        }
    };
    VideoItem {
        id: field(v, "vod_id").trim().to_string(),
        name: field(v, "vod_name").trim().to_string(),
        pic: normalize_pic(&field(v, "vod_pic"), api),
        remarks: field(v, "vod_remarks").trim().to_string(),
        year: field(v, "vod_year").trim().to_string(),
        type_name,
        score: field(v, "vod_score").trim().to_string(),
    }
}

fn list_items(v: &Value, api: &str) -> Vec<VideoItem> {
    v.get("list")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|i| i.is_object())
                .map(|i| item_from(i, api))
                .filter(|it| !it.id.is_empty() && !it.name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn classes(v: &Value) -> Vec<Category> {
    v.get("class")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let id = field(c, "type_id").trim().to_string();
                    let name = field(c, "type_name").trim().to_string();
                    if id.is_empty() || name.is_empty() {
                        None
                    } else {
                        Some(Category { id, name })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// (page, pagecount)。上游缺 pagecount 时按 total/limit 推算；仍未知则给一个「下一页」的乐观值。
fn page_meta(v: &Value, req_page: i64, items_empty: bool) -> (i64, i64) {
    let page = field_int(v, "page").unwrap_or(req_page).max(1);
    let mut pc = field_int(v, "pagecount").unwrap_or(0);
    if pc <= 0 {
        let total = field_int(v, "total").unwrap_or(0);
        let limit = field_int(v, "limit").unwrap_or(0);
        if total > 0 && limit > 0 {
            pc = (total + limit - 1) / limit;
        }
    }
    if pc <= 0 {
        pc = if items_empty { page } else { page + 1 };
    }
    (page, pc.max(page))
}

/// 列表请求：优先 `ac=videolist`（带完整字段），失败或空壳时回退 `ac=list`
async fn list_request(
    http: &reqwest::Client,
    site: &Site,
    base_params: &[(&str, &str)],
) -> Result<Value, AppError> {
    let mut p1: Vec<(&str, &str)> = Vec::with_capacity(base_params.len() + 1);
    p1.push(("ac", "videolist"));
    p1.extend_from_slice(base_params);
    let first = request(http, site, &p1).await;
    let first_good = match &first {
        Ok(v) => ok_code(v) && v.get("list").is_some(),
        Err(_) => false,
    };
    if first_good {
        return Ok(first.unwrap());
    }

    let mut p2: Vec<(&str, &str)> = Vec::with_capacity(base_params.len() + 1);
    p2.push(("ac", "list"));
    p2.extend_from_slice(base_params);
    match request(http, site, &p2).await {
        Ok(v) => {
            if ok_code(&v) {
                Ok(v)
            } else if let Ok(v1) = &first {
                if ok_code(v1) {
                    Ok(v1.clone())
                } else {
                    Err(AppError::upstream(msg_of(&v)))
                }
            } else {
                Err(AppError::upstream(msg_of(&v)))
            }
        }
        Err(e) => match first {
            Ok(v) if ok_code(&v) => Ok(v),
            Ok(v) => Err(AppError::upstream(msg_of(&v))),
            Err(_) => Err(e),
        },
    }
}

pub async fn home(http: &reqwest::Client, site: &Site) -> Result<ListPage, AppError> {
    let mut v = list_request(http, site, &[("pg", "1")]).await?;
    let items = list_items(&v, &site.api);
    let mut cats = classes(&v);
    if cats.is_empty() {
        // 部分接口只在 ac=list 时返回 class
        if let Ok(x) = request(http, site, &[("ac", "list"), ("pg", "1")]).await {
            if ok_code(&x) {
                cats = classes(&x);
                if items.is_empty() {
                    v = x;
                }
            }
        }
    }
    let empty = list_items(&v, &site.api).is_empty();
    let (page, pc) = page_meta(&v, 1, empty);
    Ok(ListPage {
        categories: cats,
        items: list_items(&v, &site.api),
        page,
        pagecount: pc,
    })
}

pub async fn list(
    http: &reqwest::Client,
    site: &Site,
    tid: &str,
    pg: i64,
    f: &str,
) -> Result<ListPage, AppError> {
    let pg_s = pg.max(1).to_string();
    let mut params: Vec<(&str, &str)> = vec![("t", tid), ("pg", &pg_s)];
    if !f.is_empty() {
        params.push(("f", f));
    }
    let v = list_request(http, site, &params).await?;
    let items = list_items(&v, &site.api);
    let empty = items.is_empty();
    let (page, pc) = page_meta(&v, pg, empty);
    Ok(ListPage {
        categories: classes(&v),
        items,
        page,
        pagecount: pc,
    })
}

pub async fn search(http: &reqwest::Client, site: &Site, wd: &str) -> Result<ListPage, AppError> {
    let v = list_request(http, site, &[("wd", wd), ("pg", "1")]).await?;
    let items = list_items(&v, &site.api);
    let empty = items.is_empty();
    let (page, pc) = page_meta(&v, 1, empty);
    Ok(ListPage {
        categories: Vec::new(),
        items,
        page,
        pagecount: pc,
    })
}

pub async fn detail(http: &reqwest::Client, site: &Site, id: &str) -> Result<VideoDetail, AppError> {
    let mut last_err: Option<AppError> = None;
    let mut got: Option<Value> = None;
    for ac in ["videolist", "detail"] {
        match request(http, site, &[("ac", ac), ("ids", id)]).await {
            Ok(v) => {
                if !ok_code(&v) {
                    last_err = Some(AppError::upstream(msg_of(&v)));
                    continue;
                }
                if v.get("list").and_then(|x| x.as_array()).map(|a| a.is_empty()).unwrap_or(true) {
                    last_err = Some(AppError::not_found("未找到该影片详情"));
                    continue;
                }
                got = Some(v);
                break;
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }
    let v = got.ok_or_else(|| last_err.unwrap_or_else(|| AppError::upstream("详情接口无响应")))?;
    let raw = v
        .get("list")
        .and_then(|x| x.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| AppError::not_found("未找到该影片详情"))?;
    Ok(detail_from(raw, &site.api))
}

fn detail_from(v: &Value, api: &str) -> VideoDetail {
    VideoDetail {
        id: field(v, "vod_id").trim().to_string(),
        name: field(v, "vod_name").trim().to_string(),
        pic: normalize_pic(&field(v, "vod_pic"), api),
        remarks: field(v, "vod_remarks").trim().to_string(),
        year: field(v, "vod_year").trim().to_string(),
        area: field(v, "vod_area").trim().to_string(),
        lang: field(v, "vod_lang").trim().to_string(),
        type_name: field(v, "type_name").trim().to_string(),
        score: field(v, "vod_score").trim().to_string(),
        actor: field(v, "vod_actor").trim().to_string(),
        director: field(v, "vod_director").trim().to_string(),
        content: strip_html(&field(v, "vod_content")),
        time: field(v, "vod_time").trim().to_string(),
        sources: parse_sources(v),
    }
}

/// 解析 `vod_play_from` / `vod_play_url` → 多条线路及剧集
pub fn parse_sources(v: &Value) -> Vec<PlaySource> {
    let from = field(v, "vod_play_from");
    let urls = field(v, "vod_play_url");
    if urls.trim().is_empty() {
        return Vec::new();
    }
    let froms: Vec<&str> = from.split("$$$").collect();
    let groups: Vec<&str> = urls.split("$$$").collect();
    let mut out = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        if g.trim().is_empty() {
            continue;
        }
        let raw_name = froms
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let episodes = parse_episodes(g);
        if episodes.is_empty() {
            continue;
        }
        let name = raw_name.unwrap_or_else(|| format!("线路{}", out.len() + 1));
        out.push(PlaySource { name, episodes });
    }
    out
}

/// 单条线路剧集：`名称$地址#名称$地址`；也兼容只有地址（自动生成「第N集」）
pub fn parse_episodes(group: &str) -> Vec<Episode> {
    let mut out = Vec::new();
    for (i, seg) in group.split('#').enumerate() {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        let (raw_name, raw_url) = match seg.split_once('$') {
            Some((n, u)) => (n.trim(), u.trim()),
            None => ("", seg),
        };
        let url = raw_url.replace("&amp;", "&");
        if url.is_empty() {
            continue;
        }
        let name = if raw_name.is_empty() {
            format!("第{}集", i + 1)
        } else {
            raw_name.replace("&amp;", "&")
        };
        out.push(Episode { name, url });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn episodes_parsing() {
        let eps = parse_episodes(
            "第1集$https://a.com/1.m3u8#第2集$https://a.com/2.m3u8#https://a.com/3.mp4",
        );
        assert_eq!(eps.len(), 3);
        assert_eq!(eps[0].name, "第1集");
        assert_eq!(eps[2].name, "第3集");
        assert_eq!(eps[2].url, "https://a.com/3.mp4");
    }

    #[test]
    fn sources_and_detail() {
        let v = json!({
            "vod_id": 42,
            "vod_name": "测试片",
            "vod_pic": "//img.x/a.jpg",
            "vod_play_from": "m3u8$$$网页",
            "vod_play_url": "第1集$https://a.com/1.m3u8#第2集$https://a.com/2.m3u8$$$正片$https://v.qq.com/x.html",
            "vod_content": "<p>很好看&amp;不错</p>"
        });
        let d = detail_from(&v, "https://api.x/api.php/provide/vod/");
        assert_eq!(d.id, "42");
        assert_eq!(d.pic, "https://img.x/a.jpg");
        assert_eq!(d.content, "很好看&不错");
        assert_eq!(d.sources.len(), 2);
        assert_eq!(d.sources[1].episodes[0].name, "正片");
    }

    #[test]
    fn api_url_building() {
        let u = api_with(
            "https://a.com/api.php/provide/vod/?at=json&",
            &[("from".into(), "x".into())],
            &[("ac", "videolist"), ("wd", "中文")],
        )
        .unwrap();
        assert!(u.starts_with("https://a.com/api.php/provide/vod/?at=json&from=x&ac=videolist&wd="));
        assert!(u.contains("wd=%E4%B8%AD%E6%96%87"));
    }
}
