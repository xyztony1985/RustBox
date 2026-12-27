//! TVBox 配置模型与加载。
//!
//! 兼容范围（v0.1）：
//! - 标准 TVBox 订阅 JSON（`sites` / `lives` / `parses`），容错注释、尾逗号、数字/字符串混用
//! - 直接填写苹果 CMS（MacCMS v10）API 地址时，自动合成为单站点配置
//! - 站点驱动：`api` 为 http(s) 地址 → HttpCms（内置苹果 CMS 协议适配）；其余（csp_/jar）标记为不支持

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AppError;
use crate::httpc;
use crate::util::{clean_jsonc, field, field_int, vstr};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ConfigKind {
    Url,
    File,
    Inline,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ConfigSource {
    pub kind: ConfigKind,
    pub value: String,
}

impl ConfigSource {
    pub fn url(u: &str) -> Self {
        Self {
            kind: ConfigKind::Url,
            value: u.trim().to_string(),
        }
    }
    pub fn file(p: &str) -> Self {
        Self {
            kind: ConfigKind::File,
            value: p.trim().to_string(),
        }
    }
    pub fn inline(s: &str) -> Self {
        Self {
            kind: ConfigKind::Inline,
            value: s.to_string(),
        }
    }
    /// 根据用户输入自动判断 URL / 本地文件（本地文件转为绝对路径，保存后下次从任意目录启动都能找到）
    pub fn auto(s: &str) -> Self {
        let t = s.trim();
        if t.starts_with("http://") || t.starts_with("https://") {
            Self::url(t)
        } else {
            let abs = std::path::absolute(t)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| t.to_string());
            Self::file(&abs)
        }
    }
    pub fn label(&self) -> String {
        match self.kind {
            ConfigKind::Url | ConfigKind::File => self.value.clone(),
            ConfigKind::Inline => "粘贴的配置内容".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    HttpCms,
    Unsupported,
}

#[derive(Clone, Debug, Serialize)]
pub struct Site {
    pub key: String,
    pub name: String,
    pub group: String,
    pub kind: SiteKind,
    pub supported: bool,
    pub reason: String,
    pub api: String,
    pub searchable: bool,
    pub quick_search: bool,
    pub filterable: bool,
    pub hide: bool,
    #[serde(skip)]
    pub ext: Vec<(String, String)>,
    #[serde(skip)]
    pub index: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub epg: String,
    #[serde(skip)]
    pub ua: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ParseRule {
    pub name: String,
    #[serde(rename = "type")]
    pub ptype: i64,
    pub url: String,
    #[serde(skip)]
    pub headers: Vec<(String, String)>,
    #[allow(dead_code)]
    #[serde(skip)]
    pub flags: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AppConfig {
    pub sites: Vec<Site>,
    pub lives: Vec<LiveSource>,
    pub parses: Vec<ParseRule>,
    /// 是否为「直接填写苹果 CMS 接口地址」合成的配置
    pub single_cms: bool,
}

impl AppConfig {
    pub fn site(&self, key: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.key == key)
    }
    pub fn supported_count(&self) -> usize {
        self.sites
            .iter()
            .filter(|s| s.supported && !s.hide)
            .count()
    }
}

pub struct LoadedConfig {
    pub cfg: AppConfig,
    pub raw: String,
    pub source: ConfigSource,
}

/// 加载配置：URL 抓取 / 本地文件 / 内联文本
pub async fn load_config(
    http: &reqwest::Client,
    src: &ConfigSource,
) -> Result<LoadedConfig, AppError> {
    match src.kind {
        ConfigKind::Url => {
            let u = src.value.trim();
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                return Err(AppError::bad("配置地址需以 http:// 或 https:// 开头"));
            }
            let raw = httpc::get_text(http, u, None, Some(25))
                .await
                .map_err(|e| AppError::upstream(format!("拉取配置失败: {}", e.msg)))?;
            let cfg = parse_config_text(&raw, u, Some(u)).map_err(AppError::bad)?;
            Ok(LoadedConfig {
                cfg,
                raw,
                source: src.clone(),
            })
        }
        ConfigKind::File => {
            let p = PathBuf::from(&src.value);
            let raw = std::fs::read_to_string(&p)
                .map_err(|e| AppError::bad(format!("读取配置文件失败 ({}): {}", src.value, e)))?;
            let cfg = parse_config_text(&raw, &src.value, None).map_err(AppError::bad)?;
            Ok(LoadedConfig {
                cfg,
                raw,
                source: src.clone(),
            })
        }
        ConfigKind::Inline => {
            let cfg = parse_config_text(&src.value, "粘贴的配置", None).map_err(AppError::bad)?;
            Ok(LoadedConfig {
                cfg,
                raw: src.value.clone(),
                source: src.clone(),
            })
        }
    }
}

/// 解析配置文本。`api_hint`：当文本其实是裸 CMS 接口响应时，用它合成单站点配置。
pub fn parse_config_text(
    body: &str,
    label: &str,
    api_hint: Option<&str>,
) -> Result<AppConfig, String> {
    let cleaned = clean_jsonc(body);
    let root: Value = serde_json::from_str(&cleaned).map_err(|e| {
        let head: String = cleaned.trim().chars().take(60).collect();
        format!("不是合法 JSON: {}（开头：{}）", e, head)
    })?;
    if !root.is_object() {
        return Err("配置顶层不是 JSON 对象".to_string());
    }
    if root.get("sites").is_some()
        || root.get("lives").is_some()
        || root.get("parses").is_some()
        || root.get("spider").is_some()
    {
        return Ok(normalize(&root, label));
    }
    // 裸 CMS 响应（含 list / class / code）→ 合成单站点配置
    if root.get("list").is_some() || root.get("class").is_some() || root.get("code").is_some() {
        let api = api_hint
            .map(|u| u.split('?').next().unwrap_or(u).trim().to_string())
            .filter(|u| u.starts_with("http"))
            .ok_or_else(|| {
                "这看起来是一个苹果 CMS 接口响应。请直接填写该 CMS 的 API 地址（如 https://host/api.php/provide/vod/）作为配置".to_string()
            })?;
        let synth = serde_json::json!({
            "sites": [ { "key": "cms", "name": "苹果CMS接口", "type": 0, "api": api, "searchable": 1, "quickSearch": 1 } ]
        });
        let mut cfg = normalize(&synth, label);
        cfg.single_cms = true;
        return Ok(cfg);
    }
    Err("无法识别的配置：既没有 sites/lives/parses 字段，也不是苹果 CMS 接口响应".to_string())
}

fn normalize(root: &Value, _label: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    let mut used_keys = std::collections::HashSet::new();

    if let Some(arr) = root.get("sites").and_then(|v| v.as_array()) {
        for (i, s) in arr.iter().enumerate() {
            if !s.is_object() {
                continue;
            }
            let api = field(s, "api").trim().to_string();
            let name = {
                let n = field(s, "name").trim().to_string();
                if n.is_empty() {
                    format!("站点 {}", i + 1)
                } else {
                    n
                }
            };
            let mut key = field(s, "key").trim().to_string();
            if key.is_empty() {
                key = if !api.is_empty() {
                    api.clone()
                } else {
                    format!("site_{}", i)
                };
            }
            if !used_keys.insert(key.clone()) {
                let mut k2 = format!("{}_{}", key, i);
                while !used_keys.insert(k2.clone()) {
                    k2.push('_');
                }
                key = k2;
            }
            let is_http = api.starts_with("http://") || api.starts_with("https://");
            let kind = if is_http {
                SiteKind::HttpCms
            } else {
                SiteKind::Unsupported
            };
            let reason = if is_http {
                String::new()
            } else if api.is_empty() {
                "缺少 api 字段".to_string()
            } else {
                format!("api = {}（JAR/CSP 爬虫站点，v0.1 暂不支持）", api)
            };
            let ext = normalize_ext(s.get("ext"));
            let flag = |k: &str, default: bool| -> bool {
                field_int(s, k).map(|v| v != 0).unwrap_or(default)
            };
            cfg.sites.push(Site {
                key,
                name,
                group: field(s, "group").trim().to_string(),
                kind,
                supported: is_http,
                reason,
                api,
                searchable: flag("searchable", true),
                quick_search: flag("quickSearch", false),
                filterable: flag("filterable", false),
                hide: flag("hide", false),
                ext,
                index: i,
            });
        }
    }

    // 直播源：lives[].url 或 lives[].urls[] 两种写法都支持
    let mut live_idx = 0usize;
    if let Some(arr) = root.get("lives").and_then(|v| v.as_array()) {
        for l in arr {
            if !l.is_object() {
                continue;
            }
            let parent_name = field(l, "name").trim().to_string();
            let ua = field(l, "ua").trim().to_string();
            let epg = field(l, "epg").trim().to_string();
            if let Some(urls) = l.get("urls").and_then(|v| v.as_array()) {
                for u in urls {
                    if !u.is_object() {
                        continue;
                    }
                    let url = field(u, "url").trim().to_string();
                    if url.is_empty() {
                        continue;
                    }
                    let sub = field(u, "name").trim().to_string();
                    let nm = match (parent_name.is_empty(), sub.is_empty()) {
                        (true, true) => format!("直播源 {}", cfg.lives.len() + 1),
                        (true, false) => sub,
                        (false, true) => parent_name.clone(),
                        (false, false) => format!("{} · {}", parent_name, sub),
                    };
                    cfg.lives.push(LiveSource {
                        id: format!("live_{}", live_idx),
                        name: nm,
                        url,
                        epg: epg.clone(),
                        ua: ua.clone(),
                    });
                    live_idx += 1;
                }
            } else {
                let url = field(l, "url").trim().to_string();
                if url.is_empty() {
                    continue;
                }
                let nm = if parent_name.is_empty() {
                    format!("直播源 {}", cfg.lives.len() + 1)
                } else {
                    parent_name
                };
                cfg.lives.push(LiveSource {
                    id: format!("live_{}", live_idx),
                    name: nm,
                    url,
                    epg: epg.clone(),
                    ua: ua.clone(),
                });
                live_idx += 1;
            }
        }
    }

    // 解析器
    if let Some(arr) = root.get("parses").and_then(|v| v.as_array()) {
        for p in arr {
            if !p.is_object() {
                continue;
            }
            let url = field(p, "url").trim().to_string();
            if url.is_empty() {
                continue;
            }
            let mut headers = Vec::new();
            let mut flags = Vec::new();
            if let Some(ext) = p.get("ext") {
                if let Some(h) = ext.get("header").and_then(|v| v.as_object()) {
                    for (k, v) in h {
                        headers.push((k.clone(), vstr(Some(v))));
                    }
                }
                if let Some(f) = ext.get("flag").and_then(|v| v.as_array()) {
                    for x in f {
                        flags.push(vstr(Some(x)));
                    }
                }
            }
            let name = {
                let n = field(p, "name").trim().to_string();
                if n.is_empty() {
                    format!("解析{}", cfg.parses.len() + 1)
                } else {
                    n
                }
            };
            cfg.parses.push(ParseRule {
                name,
                ptype: field_int(p, "type").unwrap_or(0),
                url,
                headers,
                flags,
            });
        }
    }

    cfg
}

/// ext 规范化：字符串形式的查询串 / JSON 对象 → 键值对列表；其余忽略
fn normalize_ext(v: Option<&Value>) -> Vec<(String, String)> {
    match v {
        Some(Value::String(s)) => {
            let s = s.trim().trim_start_matches('?').trim();
            if s.is_empty() || s.starts_with('{') || !s.contains('=') {
                return Vec::new();
            }
            s.split('&')
                .filter_map(|kv| {
                    let (k, val) = kv.split_once('=')?;
                    if k.is_empty() {
                        None
                    } else {
                        Some((k.to_string(), val.to_string()))
                    }
                })
                .collect()
        }
        Some(Value::Object(m)) => m
            .iter()
            .filter_map(|(k, v)| match v {
                Value::String(s) => Some((k.clone(), s.clone())),
                Value::Number(n) => Some((k.clone(), n.to_string())),
                Value::Bool(b) => Some((k.clone(), if *b { "1" } else { "0" }.to_string())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_tvbox_config() {
        let txt = r#"{
          // comment
          "sites": [
            {"key":"cms1","name":"CMS一","type":0,"api":"https://a.com/api.php/provide/vod/","searchable":1,"quickSearch":"1",},
            {"key":"csp_x","name":"JAR站","type":3,"api":"csp_X","searchable":1},
            {"key":"cms1","name":"重名","type":0,"api":"https://b.com/api.php/provide/vod/"},
          ],
          "lives": [{"name":"直播A","type":0,"url":"https://a.com/live.txt"},{"name":"直播B","urls":[{"name":"线路1","url":"https://b.com/1.m3u"}]}],
          "parses": [{"name":"Web","type":0,"url":"https://p.com/?url=","ext":{"header":{"Referer":"https://p.com/"}}}],
        }"#;
        let cfg = parse_config_text(txt, "test", None).unwrap();
        assert_eq!(cfg.sites.len(), 3);
        assert!(cfg.sites[0].supported);
        assert!(cfg.sites[0].quick_search);
        assert!(!cfg.sites[1].supported);
        assert_ne!(cfg.sites[0].key, cfg.sites[2].key);
        assert_eq!(cfg.lives.len(), 2);
        assert_eq!(cfg.parses.len(), 1);
        assert_eq!(cfg.parses[0].headers[0].0, "Referer");
    }

    #[test]
    fn synthesize_from_cms_response() {
        let txt = r#"{"code":1,"msg":"数据列表","page":1,"pagecount":3,"limit":"20","total":50,"list":[],"class":[{"type_id":1,"type_name":"电影"}]}"#;
        let cfg = parse_config_text(txt, "x", Some("https://a.com/api.php/provide/vod/?ac=list")).unwrap();
        assert!(cfg.single_cms);
        assert_eq!(cfg.sites.len(), 1);
        assert_eq!(cfg.sites[0].api, "https://a.com/api.php/provide/vod/");
    }
}
