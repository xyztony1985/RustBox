//! HTTP 服务层：REST API + 内嵌 Web 播放器。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::stream::{self, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::cache::TtlCache;
use crate::cms;
use crate::config::{
    self, AppConfig, ConfigKind, ConfigSource, LoadedConfig, LiveSource, Site,
};
use crate::error::AppError;
use crate::gui::Msg;
use crate::live;
use crate::parse;
use crate::proxy;
use crate::util::{self, now_ts};

#[derive(Clone)]
pub struct Meta {
    pub source: Option<ConfigSource>,
    pub loaded_at: u64,
    pub warning: String,
}

#[derive(Clone)]
pub struct AppState {
    pub http: reqwest::Client,
    pub cfg: Arc<RwLock<Arc<AppConfig>>>,
    pub meta: Arc<RwLock<Meta>>,
    pub cache: Arc<TtlCache>,
    pub data_dir: PathBuf,
    pub port: u16,
}

impl AppState {
    pub fn new(http: reqwest::Client, data_dir: PathBuf, port: u16) -> Self {
        Self {
            http,
            cfg: Arc::new(RwLock::new(Arc::new(AppConfig::default()))),
            meta: Arc::new(RwLock::new(Meta {
                source: None,
                loaded_at: 0,
                warning: String::new(),
            })),
            cache: Arc::new(TtlCache::new(2048)),
            data_dir,
            port,
        }
    }

    pub fn config(&self) -> Arc<AppConfig> {
        self.cfg.read().unwrap().clone()
    }

    fn source_path(&self) -> PathBuf {
        self.data_dir.join("source.json")
    }
    fn cache_path(&self) -> PathBuf {
        self.data_dir.join("config_cache.json")
    }

    pub fn read_saved_source(&self) -> Option<ConfigSource> {
        let raw = std::fs::read_to_string(self.source_path()).ok()?;
        serde_json::from_str::<ConfigSource>(&raw).ok()
    }

    fn save_source(&self, src: &ConfigSource) {
        let _ = std::fs::create_dir_all(&self.data_dir);
        if let Ok(s) = serde_json::to_string_pretty(src) {
            let _ = std::fs::write(self.source_path(), s);
        }
    }

    fn save_remote_cache(&self, src: &ConfigSource, raw: &str) {
        let _ = std::fs::create_dir_all(&self.data_dir);
        let v = json!({ "source": src, "raw": raw });
        if let Ok(s) = serde_json::to_string(&v) {
            let _ = std::fs::write(self.cache_path(), s);
        }
    }

    fn read_remote_cache(&self, src: &ConfigSource) -> Option<String> {
        let raw = std::fs::read_to_string(self.cache_path()).ok()?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        let cached_src: ConfigSource = serde_json::from_value(v.get("source")?.clone()).ok()?;
        if cached_src.kind == ConfigKind::Url && cached_src.value == src.value {
            v.get("raw").and_then(|x| x.as_str()).map(|s| s.to_string())
        } else {
            None
        }
    }

    fn apply(&self, loaded: LoadedConfig, warning: String) {
        {
            let mut g = self.cfg.write().unwrap();
            *g = Arc::new(loaded.cfg);
        }
        {
            let mut m = self.meta.write().unwrap();
            m.source = Some(loaded.source.clone());
            m.loaded_at = now_ts();
            m.warning = warning;
        }
        self.save_source(&loaded.source);
        // 配置切换后旧缓存作废
        self.cache.clear();
    }
}

fn kind_str(k: &ConfigKind) -> &'static str {
    match k {
        ConfigKind::Url => "url",
        ConfigKind::File => "file",
        ConfigKind::Inline => "inline",
    }
}

pub fn status_json(state: &AppState) -> Value {
    let cfg = state.config();
    let meta = state.meta.read().unwrap().clone();
    let total = cfg.sites.len();
    let supported = cfg.supported_count();
    let lan_ip = util::local_ip().unwrap_or_else(|| "127.0.0.1".to_string());
    json!({
        "ok": true,
        "name": "tvbox-rs",
        "version": env!("CARGO_PKG_VERSION"),
        "config": {
            "loaded": meta.source.is_some(),
            "label": meta.source.as_ref().map(|s| s.label()).unwrap_or_default(),
            "kind": meta.source.as_ref().map(|s| kind_str(&s.kind)).unwrap_or(""),
            "loaded_at": meta.loaded_at,
            "warning": meta.warning,
            "sites_total": total,
            "sites_supported": supported,
            "lives": cfg.lives.len(),
            "parses": cfg.parses.len(),
            "single_cms": cfg.single_cms,
        },
        "lan_url": format!("http://{}:{}", lan_ip, state.port),
        "data_dir": state.data_dir.display().to_string(),
    })
}

/// 加载配置并应用到全局状态；URL 失败时回退到上次成功拉取的缓存。
pub async fn load_and_apply(state: &AppState, src: ConfigSource) -> Result<Value, AppError> {
    match config::load_config(&state.http, &src).await {
        Ok(loaded) => {
            if loaded.source.kind == ConfigKind::Url {
                state.save_remote_cache(&loaded.source, &loaded.raw);
            }
            let label = loaded.source.label();
            let info = (loaded.cfg.sites.len(), loaded.cfg.supported_count(), loaded.cfg.lives.len(), loaded.cfg.parses.len());
            state.apply(loaded, String::new());
            tracing::info!(
                "配置已加载: {}（站点 {}/{} 可用，直播源 {}，解析器 {}）",
                label, info.1, info.0, info.2, info.3
            );
            Ok(status_json(state))
        }
        Err(e) => {
            if src.kind == ConfigKind::Url {
                if let Some(raw) = state.read_remote_cache(&src) {
                    if let Ok(cfg) = config::parse_config_text(&raw, &src.value, Some(&src.value)) {
                        state.apply(
                            LoadedConfig {
                                cfg,
                                raw,
                                source: src,
                            },
                            format!("实时拉取失败（{}），正在使用上次缓存的配置", e.msg),
                        );
                        tracing::warn!("配置实时拉取失败，已回退到本地缓存: {}", e.msg);
                        return Ok(status_json(state));
                    }
                }
            }
            Err(e)
        }
    }
}

// ───────────────────────────── 路由 ─────────────────────────────

pub fn app_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index_html))
        // 原生客户端的 WebView2 播放页（v0.3.22）：仅本机 127.0.0.1 访问
        .route("/wv", get(wv_html))
        .route("/static/{file}", get(static_file))
        .route("/api/status", get(api_status))
        .route("/api/config", get(api_config))
        .route("/api/config/load", post(api_config_load))
        .route("/api/home", get(api_home))
        .route("/api/category", get(api_category))
        .route("/api/search", get(api_search))
        .route("/api/detail", get(api_detail))
        .route("/api/resolve", get(api_resolve))
        .route("/api/live", get(api_live))
        .route("/api/live/channels", get(api_live_channels))
        .route("/api/wv/event", post(api_wv_event))
        .route("/api/proxy", get(proxy::proxy_handler))
        .route("/api/image", get(proxy::image_handler))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

// ───────────────────────────── 静态资源 ─────────────────────────────

async fn index_html() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/index.html"),
    )
        .into_response()
}

async fn wv_html() -> Response {

    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/wv.html"),
    )
        .into_response()
}

async fn static_file(Path(file): Path<String>) -> Response {
    tracing::debug!("webview: 静态资源 {}", file);
    let (body, ct): (&'static str, &'static str) = match file.as_str() {
        "app.js" => (include_str!("../web/app.js"), "application/javascript; charset=utf-8"),
        "style.css" => (include_str!("../web/style.css"), "text/css; charset=utf-8"),
        "hls.min.js" => (include_str!("../web/hls.min.js"), "application/javascript; charset=utf-8"),
        "wv.js" => (include_str!("../web/wv.js"), "application/javascript; charset=utf-8"),
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

// ───────────────────────────── WebView2 播放页事件 ─────────────────────────────

/// 原生客户端启动时把 gui 消息通道注册进来；WebView2 播放页通过 POST /api/wv/event 上报事件。
/// 纯 `--web` 模式没有注册（返回 204 丢弃）。
static WV_SINK: OnceLock<Mutex<Option<std::sync::mpsc::Sender<Msg>>>> = OnceLock::new();

pub fn set_webview_sink(tx: std::sync::mpsc::Sender<Msg>) {
    let slot = WV_SINK.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(tx);
}

async fn api_wv_event(body: String) -> StatusCode {
    tracing::debug!("webview: 事件 {}", body);
    if body.len() > 16 * 1024 {
        return StatusCode::PAYLOAD_TOO_LARGE;
    }
    if let Some(tx) = WV_SINK.get().and_then(|m| m.lock().unwrap().clone()) {
        let _ = tx.send(Msg::WebView(body));
    }
    StatusCode::NO_CONTENT
}

// ───────────────────────────── 配置类 API ─────────────────────────────

async fn api_status(State(st): State<AppState>) -> Json<Value> {
    Json(status_json(&st))
}

async fn api_config(State(st): State<AppState>) -> Json<Value> {
    let cfg = st.config();
    let meta = st.meta.read().unwrap().clone();
    Json(json!({
        "source": {
            "kind": meta.source.as_ref().map(|s| kind_str(&s.kind)).unwrap_or(""),
            "label": meta.source.as_ref().map(|s| s.label()).unwrap_or_default(),
            "loaded_at": meta.loaded_at,
            "warning": meta.warning,
        },
        "single_cms": cfg.single_cms,
        "sites": cfg.sites,
        "lives": cfg.lives,
        "parses": cfg.parses,
    }))
}

#[derive(Deserialize)]
struct LoadReq {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

async fn api_config_load(
    State(st): State<AppState>,
    Json(req): Json<LoadReq>,
) -> Result<Json<Value>, AppError> {
    let url = req.url.unwrap_or_default().trim().to_string();
    let content = req.content.unwrap_or_default();
    let src = if !url.is_empty() {
        if url.starts_with("http://") || url.starts_with("https://") {
            ConfigSource::url(&url)
        } else {
            return Err(AppError::bad(
                "配置地址需以 http:// 或 https:// 开头（本地文件请用 --config 参数启动）",
            ));
        }
    } else {
        let c = content.trim();
        if c.is_empty() {
            return Err(AppError::bad("请填写配置地址或粘贴配置内容"));
        }
        if (c.starts_with("http://") || c.starts_with("https://")) && !c.contains('\n') && !c.contains('{') {
            ConfigSource::url(c)
        } else {
            ConfigSource::inline(c)
        }
    };
    let out = load_and_apply(&st, src).await?;
    Ok(Json(out))
}

// ───────────────────────────── 内容类 API ─────────────────────────────

fn find_site(cfg: &AppConfig, key: &str) -> Result<Site, AppError> {
    cfg.site(key)
        .cloned()
        .ok_or_else(|| AppError::not_found(format!("未找到站点: {}", key)))
}

fn ensure_supported(site: &Site) -> Result<(), AppError> {
    if site.supported {
        Ok(())
    } else if site.reason.is_empty() {
        Err(AppError::bad(format!("站点「{}」暂不支持", site.name)))
    } else {
        Err(AppError::bad(format!("站点「{}」暂不支持：{}", site.name, site.reason)))
    }
}

#[derive(Deserialize)]
struct SiteQ {
    #[serde(default)]
    site: Option<String>,
}

async fn api_home(State(st): State<AppState>, Query(q): Query<SiteQ>) -> Result<Json<Value>, AppError> {
    let cfg = st.config();
    let key = q.site.unwrap_or_default();
    let site = find_site(&cfg, &key)?;
    ensure_supported(&site)?;
    let ck = format!("home:{}", site.key);
    if let Some(v) = st.cache.get(&ck, 120) {
        return Ok(Json(v));
    }
    let page = cms::home(&st.http, &site).await?;
    let v = json!({
        "site": site.key,
        "site_name": site.name,
        "categories": page.categories,
        "items": page.items,
        "page": page.page,
        "pagecount": page.pagecount,
    });
    st.cache.put(ck, v.clone());
    Ok(Json(v))
}

#[derive(Deserialize)]
struct CatQ {
    site: String,
    tid: String,
    #[serde(default)]
    pg: Option<i64>,
    #[serde(default)]
    f: Option<String>,
}

async fn api_category(
    State(st): State<AppState>,
    Query(q): Query<CatQ>,
) -> Result<Json<Value>, AppError> {
    let cfg = st.config();
    let site = find_site(&cfg, &q.site)?;
    ensure_supported(&site)?;
    let pg = q.pg.unwrap_or(1).max(1);
    let f = q.f.unwrap_or_default();
    let ck = format!("list:{}:{}:{}:{}", site.key, q.tid, pg, f);
    if let Some(v) = st.cache.get(&ck, 180) {
        return Ok(Json(v));
    }
    let page = cms::list(&st.http, &site, &q.tid, pg, &f).await?;
    let v = json!({
        "site": site.key,
        "site_name": site.name,
        "tid": q.tid,
        "page": page.page,
        "pagecount": page.pagecount,
        "items": page.items,
    });
    st.cache.put(ck, v.clone());
    Ok(Json(v))
}

#[derive(Deserialize)]
struct SearchQ {
    wd: String,
    #[serde(default)]
    sites: Option<String>,
}

async fn api_search(
    State(st): State<AppState>,
    Query(q): Query<SearchQ>,
) -> Result<Json<Value>, AppError> {
    let wd = q.wd.trim().to_string();
    if wd.is_empty() {
        return Err(AppError::bad("请输入搜索关键词"));
    }
    let cfg = st.config();
    let targets: Vec<Site> = if let Some(list) = q.sites.as_deref().filter(|s| !s.trim().is_empty()) {
        list.split(',')
            .filter_map(|k| {
                let k = k.trim();
                cfg.sites.iter().find(|s| s.key == k && s.supported).cloned()
            })
            .collect()
    } else {
        cfg.sites
            .iter()
            .filter(|s| s.supported && !s.hide && s.searchable)
            .cloned()
            .collect()
    };
    if targets.is_empty() {
        return Ok(Json(json!({
            "wd": wd, "total": 0, "results": [],
            "note": "当前配置里没有可搜索的站点（需要 HTTP CMS 类型且 searchable 不为 0）"
        })));
    }

    let ck = format!(
        "search:{}:{}",
        wd,
        targets.iter().map(|s| s.key.as_str()).collect::<Vec<_>>().join(",")
    );
    if let Some(v) = st.cache.get(&ck, 60) {
        return Ok(Json(v));
    }

    let mut stream = stream::iter(targets.into_iter().map(|site| {
        let http = st.http.clone();
        let wd = wd.clone();
        async move {
            let t0 = std::time::Instant::now();
            let r = tokio::time::timeout(Duration::from_secs(13), cms::search(&http, &site, &wd)).await;
            let took = t0.elapsed().as_millis() as u64;
            let (items, error) = match r {
                Ok(Ok(page)) => (page.items, String::new()),
                Ok(Err(e)) => (Vec::new(), e.msg),
                Err(_) => (Vec::new(), "请求超时".to_string()),
            };
            json!({
                "site": site.key,
                "site_name": site.name,
                "items": items,
                "error": error,
                "took_ms": took,
                "order": site.index,
            })
        }
    }))
    .buffer_unordered(8);

    let mut results: Vec<Value> = Vec::new();
    while let Some(r) = stream.next().await {
        results.push(r);
    }
    results.sort_by_key(|r| r.get("order").and_then(|v| v.as_u64()).unwrap_or(0));
    for r in &mut results {
        if let Some(o) = r.as_object_mut() {
            o.remove("order");
        }
    }
    let total: usize = results
        .iter()
        .map(|r| r.get("items").and_then(|i| i.as_array()).map(|a| a.len()).unwrap_or(0))
        .sum();
    let v = json!({ "wd": wd, "total": total, "results": results });
    st.cache.put(ck, v.clone());
    Ok(Json(v))
}

#[derive(Deserialize)]
struct DetailQ {
    site: String,
    id: String,
}

async fn api_detail(
    State(st): State<AppState>,
    Query(q): Query<DetailQ>,
) -> Result<Json<Value>, AppError> {
    let cfg = st.config();
    let site = find_site(&cfg, &q.site)?;
    ensure_supported(&site)?;
    let ck = format!("detail:{}:{}", site.key, q.id);
    if let Some(v) = st.cache.get(&ck, 300) {
        return Ok(Json(v));
    }
    let d = cms::detail(&st.http, &site, &q.id).await?;
    let mut v = serde_json::to_value(&d)?;
    if let Some(o) = v.as_object_mut() {
        o.insert("site".into(), json!(site.key));
        o.insert("site_name".into(), json!(site.name));
    }
    st.cache.put(ck, v.clone());
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ResolveQ {
    url: String,
    #[serde(default)]
    parse: Option<usize>,
}

async fn api_resolve(
    State(st): State<AppState>,
    Query(q): Query<ResolveQ>,
) -> Result<Json<Value>, AppError> {
    let cfg = st.config();
    let outcome = parse::resolve(&st.http, &q.url, &cfg.parses, q.parse).await;
    if outcome.ok {
        let raw = outcome.raw_url;
        let refr = util::referer_of(&raw);
        let play_url = proxy::build_proxy_url(&raw, Some(&refr), None);
        Ok(Json(json!({
            "ok": true,
            "play_url": play_url,
            "raw_url": raw,
            "via": outcome.via,
            "tried": outcome.tried,
        })))
    } else {
        Ok(Json(json!({
            "ok": false,
            "error": outcome.error,
            "raw_url": outcome.raw_url,
            "tried": outcome.tried,
        })))
    }
}

// ───────────────────────────── 直播类 API ─────────────────────────────

async fn api_live(State(st): State<AppState>) -> Json<Value> {
    let cfg = st.config();
    Json(json!({ "sources": cfg.lives }))
}

#[derive(Deserialize)]
struct LiveQ {
    id: String,
}

fn find_live(cfg: &AppConfig, id: &str) -> Result<LiveSource, AppError> {
    cfg.lives
        .iter()
        .find(|l| l.id == id)
        .cloned()
        .ok_or_else(|| AppError::not_found(format!("未找到直播源: {}", id)))
}

async fn api_live_channels(
    State(st): State<AppState>,
    Query(q): Query<LiveQ>,
) -> Result<Json<Value>, AppError> {
    let cfg = st.config();
    let src = find_live(&cfg, &q.id)?;
    let ck = format!("live:{}", src.id);
    if let Some(v) = st.cache.get(&ck, 600) {
        return Ok(Json(v));
    }
    let groups = live::fetch_groups(&st.http, &src).await?;
    let v = json!({
        "id": src.id,
        "name": src.name,
        "groups": groups,
    });
    st.cache.put(ck, v.clone());
    Ok(Json(v))
}
