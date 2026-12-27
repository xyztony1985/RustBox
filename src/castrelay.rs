//! 投屏「老设备兼容」本机转码中继（v0.3.4）。
//!
//! 旧电视 / 盒子不支持 HLS（m3u8）或片源带防盗链时，由本机调用 ffmpeg 把当前片源
//! **分块**转成一段连续的 MPEG-TS 流，再通过本机 HTTP 服务「边转边喂」给电视：
//! 电视连上来就能从第一块开始播，不必等整个文件转完，后续块转好后无缝接在后面。
//!
//! 流程（v0.3.27 起，起播更快、起点更准）：
//! 1. 先看片源是不是 HLS：是就**自己取 m3u8**（master → 变体，通常 1~2 个请求）并解析分片列表——
//!    点播（`#EXT-X-ENDLIST` / `VOD`）直接裁剪出「从当前播放位置所在分片开始」的播放列表，
//!    由本机 HTTP 服务提供给 ffmpeg（`/cast/<token>.m3u8`）：ffmpeg 一开读就抓目标分片转码，
//!    不再先把开头分片读一遍再用 `-ss` 跳转（旧流程 `ffmpeg -i` 探测 HLS 要 5~8 秒，6 秒超时还会被
//!    误判成直播把起点置 0 从头转）；直播 HLS 原样交给 ffmpeg。HLS 一律重编码（插播广告 / 拼接点
//!    会换分辨率 / 帧率 / 时间戳，直拷会让老电视卡死），后面还有 `#EXT-X-DISCONTINUITY` 时
//!    再用小数据量快探测片源帧率，加 `-vf fps=<帧率>` 归一成恒定帧率；
//! 2. 不是 HLS（或取列表失败）退回 `ffmpeg -i` 探测编码与时长，决定「直拷」（H.264 + AAC/MP3，
//!    只换封装，几乎不占 CPU）还是「转码」，需要时在输入端 `-ss` 跳转；探测超时按「时长未知」
//!    继续并保留起点（不再当成直播把起点置 0）；
//! 3. 绑定 `0.0.0.0:0` 起最小 HTTP 服务，返回 `http://<与电视同网段的本机 IP>:<端口>/cast/<token>.ts`；
//!    同时立刻启动 ffmpeg 预转一小段，电视的 GET 一到就有数据可发；
//! 3. ffmpeg 写到 stdout 的 MPEG-TS 由读线程追加进共享缓冲；缓冲最多领先已发送字节
//!    `AHEAD_MAX`（无客户端时 `PREBUF_MAX`）——电视播到哪、转码就转到哪，内存有界；
//! 4. 电视的 GET 直接接管预缓冲 / 预转码好的会话（整集已转完 `finished` 也直接发缓存，不重转）；
//!    中途断开后重新 GET 则从上次已发送位置续供（不截断缓存、不重启 ffmpeg，v0.3.47）；
//!    整集已发完又再次 GET（重看）直接从缓存从头再发；只有转码出错才重开会话从头转；
//! 5. `status()` 给出阶段 / 已转码时长 / 总时长 / 已发送字节 / 客户端地址 / 错误，供界面显示。
//!
//! 只用标准库 + 外部 `ffmpeg.exe`（放 `rustbox.exe` 同目录，或加入 PATH，或设环境变量 `RUSTBOX_FFMPEG`）。

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// 没有电视连上时的预缓冲上限（先转出一点，电视一连上马上有数据）
pub const PREBUF_MAX: usize = 2 * 1024 * 1024;
/// 有电视连上时，转码最多领先已发送字节这么多（背压，内存有界）
pub const AHEAD_MAX: usize = 8 * 1024 * 1024;
/// 提前缓存 / 预转码默认时长（秒）：30 分钟（v0.3.24，可在 native.json 的 `cast_precache_secs` 配置，0 = 关闭）
pub const PRECACHE_DEFAULT_SECS: u64 = 30 * 60;
/// 提前缓存默认时长（毫秒）
pub const PRECACHE_DEFAULT_MS: i64 = (PRECACHE_DEFAULT_SECS * 1000) as i64;
/// 单会话磁盘缓存体积上限（防呆：高码率片源提前缓存 30 分钟可能很大）
pub const CACHE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 从缓存文件读出写给电视的单块大小
const READ_CHUNK: usize = 64 * 1024;

/// 输出策略：直拷（只换封装）或重编码。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// `-c copy`：H.264 + AAC/MP3 直接复用为 MPEG-TS，速度快、几乎不占 CPU
    Copy,
    /// 视频转 H.264（libx264 veryfast）、音频转 AAC 立体声
    Transcode,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Copy => "直拷",
            Mode::Transcode => "转码",
        }
    }
}

/// 中继运行状态快照（界面显示用）。
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// 投屏给电视的地址
    pub url: String,
    /// 已确定的输出策略（会话启动后才有）
    pub mode: Option<Mode>,
    /// 已转出的媒体时间（毫秒）
    pub out_ms: i64,
    /// 片源总时长（毫秒；0 = 直播或未知）
    pub dur_ms: i64,
    /// 累计转出字节
    pub produced: u64,
    /// 累计已发给电视的字节
    pub sent: u64,
    /// 电视是否已连上
    pub client: bool,
    /// 本次会话是否曾有电视连上过（用于区分「还没连上」与「连上后又断开」）
    pub had_client: bool,
    /// 本会话的片源起点偏移（毫秒；拖动 / 快进后 > 0），界面显示位置 = start_ms + out_ms
    pub start_ms: i64,
    /// 已连上的电视地址（ip:port）
    pub peer: String,
    /// 转码已结束（数据可能还没发完）
    pub finished: bool,
    /// 是否直播源
    pub live: bool,
    /// 错误信息（空 = 正常）
    pub err: String,
    /// 中继已运行的毫秒数
    pub elapsed_ms: u64,
    /// 提前缓存目标时长（毫秒，v0.3.24；0 = 关闭提前缓存，退回旧的字节背压）
    pub precache_ms: i64,
    /// 已提前缓存的媒体时长（毫秒，v0.3.24）：已转出时长超出电视已播估算位置的部分
    pub cached_ms: i64,
    /// 是否因达到提前缓存上限而暂停读片源（等电视继续播放 / 连上；v0.3.24）
    pub throttled: bool,
    /// 电视已播到的估算位置（毫秒，相对本会话起点；v0.3.24）：按已发送字节占已转出字节的比例估算，
    /// 电视暂停 / 未连接时停住不动，界面进度用它而不是转码前沿 `out_ms`
    pub played_ms: i64,
}

// ───────────────────────────── 片源探测与参数 ─────────────────────────────

/// 判断 http(s) 源（只有网络协议才加 `-user_agent` / `-referer` / `-rw_timeout`）。
fn is_http(src: &str) -> bool {
    let s = src.trim_start().to_ascii_lowercase();
    s.starts_with("http://") || s.starts_with("https://")
}

/// 把 `ffmpeg -i <src>` 打出来的输入信息解析成（策略, 是否直播, 时长毫秒）。
/// 视频是 H.264 且音频是 AAC / MP3（或无音频）、并且是**单一文件**（mp4 / flv / ts 等）时才直拷；
/// HLS / DASH 等分段流一律重编码：这类片源常在中间插广告（分辨率、帧率、SPS/PPS、时间戳中途突变），
/// `-c copy` 原样拼接会让老电视解码器卡死并断开连接（实测 4:58 处插 1080p30 广告导致 5 分钟断流）。
/// 没有时长（N/A 或解析不到）视为直播。
pub fn parse_probe(text: &str) -> (Mode, bool, i64) {
    let re_stream = regex::Regex::new(r"(?i)Stream #\d+:\d+[^:]*:\s*(Video|Audio):\s*([A-Za-z0-9_]+)").ok();
    let mut vcodec = String::new();
    let mut acodec = String::new();
    if let Some(re) = &re_stream {
        for c in re.captures_iter(text) {
            let kind = c[1].to_ascii_lowercase();
            let codec = c[2].to_ascii_lowercase();
            if kind == "video" && vcodec.is_empty() && codec != "mjpeg" && codec != "png" {
                vcodec = codec;
            } else if kind == "audio" && acodec.is_empty() {
                acodec = codec;
            }
        }
    }
    let mut dur_ms: i64 = 0;
    if let Some(cap) = text.find("Duration:") {
        let tail = &text[cap + 9..];
        let head = tail.split(',').next().unwrap_or("").trim();
        if head != "N/A" {
            let parts: Vec<&str> = head.split(':').collect();
            if parts.len() == 3 {
                let h = parts[0].trim().parse::<i64>().unwrap_or(0);
                let m = parts[1].trim().parse::<i64>().unwrap_or(0);
                let s = parts[2].trim().parse::<f64>().unwrap_or(0.0);
                dur_ms = ((h * 3600 + m * 60) as f64 * 1000.0 + s * 1000.0).round() as i64;
            }
        }
    }
    let live = dur_ms <= 0;
    let low = text.to_ascii_lowercase();
    let segmented = low.contains("input #0, hls") || low.contains("input #0, dash");
    let copy_ok_v = vcodec == "h264";
    let copy_ok_a = acodec.is_empty() || acodec == "aac" || acodec == "mp3";
    let mode = if copy_ok_v && copy_ok_a && !segmented {
        Mode::Copy
    } else {
        Mode::Transcode
    };
    (mode, live, dur_ms)
}

/// 从探测信息里取视频帧率（如 `25` / `23.98` / `29.97`），用于转码时把输出归一成恒定帧率
/// （插播广告或混合帧率片段不会让输出帧率中途跳变）。解析不到或数值异常时返回 None。
pub fn parse_probe_fps(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.contains("Video:"))?;
    let re = regex::Regex::new(r"(\d+(?:\.\d+)?)\s*fps").ok()?;
    let cap = re.captures(line)?;
    let v: f64 = cap[1].parse().ok()?;
    if (5.0..=120.0).contains(&v) {
        Some(cap[1].to_string())
    } else {
        None
    }
}

// ───────────────────────────── HLS 播放列表快速探测与裁剪（v0.3.27） ─────────────────────────────

/// HLS 媒体播放列表里的一个分片。
#[derive(Clone, Debug, PartialEq)]
pub struct HlsSegment {
    /// 分片在整条片源中的起始时间（毫秒）
    pub start_ms: i64,
    /// 分片时长（毫秒）
    pub dur_ms: i64,
    /// 分片绝对地址
    pub url: String,
    /// 该分片之前有 `#EXT-X-DISCONTINUITY`（插播广告 / 拼接点：分辨率、帧率、时间戳可能突变）
    pub discontinuity: bool,
}

/// 解析后的 HLS 媒体播放列表。
#[derive(Clone, Debug, Default)]
pub struct HlsPlaylist {
    pub segments: Vec<HlsSegment>,
    /// 有 `#EXT-X-ENDLIST`（点播完整列表）
    pub end_list: bool,
    /// 有 `#EXT-X-PLAYLIST-TYPE:VOD`
    pub vod_type: bool,
    /// 所有分片时长之和（毫秒）
    pub total_ms: i64,
    /// `#EXT-X-MEDIA-SEQUENCE`
    pub media_sequence: u64,
    /// 第一个分片之前的全局标签行（VERSION / TARGETDURATION / KEY / MAP 等，URI 已补全为绝对地址）
    pub header_tags: Vec<String>,
    /// 每个分片自己的标签行（EXTINF / DISCONTINUITY / KEY / BYTERANGE 等，与 `segments` 一一对应）
    pub seg_tags: Vec<Vec<String>>,
}

impl HlsPlaylist {
    /// 点播（有 ENDLIST 或声明 VOD）：可安全裁剪并从任意分片起播
    pub fn is_vod(&self) -> bool {
        self.end_list || self.vod_type
    }
}

/// 把播放列表里的相对地址按 `base` 解析成绝对地址（已是绝对地址或解析失败时原样返回）。
pub fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.is_empty() {
        return String::new();
    }
    let low = rel.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return rel.to_string();
    }
    match url::Url::parse(base).ok().and_then(|b| b.join(rel).ok()) {
        Some(u) => u.to_string(),
        None => rel.to_string(),
    }
}

/// master 播放列表里挑变体：取第一个 `#EXT-X-STREAM-INF` 之后紧跟的那行地址
/// （与 ffmpeg 的 HLS 解复用器选择一致）。不是 master 列表时返回 None。
pub fn pick_master_variant(text: &str, base_url: &str) -> Option<String> {
    let mut it = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty());
    while let Some(l) = it.next() {
        if l.starts_with("#EXT-X-STREAM-INF") {
            for nxt in it.by_ref() {
                if !nxt.starts_with('#') {
                    return Some(resolve_url(base_url, nxt));
                }
            }
            return None;
        }
    }
    None
}

/// 把标签行里的 `URI="..."` 属性（`#EXT-X-KEY` / `#EXT-X-MAP` 等）解析成绝对地址。
fn rewrite_uri_attr(tag: &str, base: &str) -> String {
    let Some(pos) = tag.find("URI=\"") else {
        return tag.to_string();
    };
    let start = pos + 5;
    let Some(end_rel) = tag[start..].find('"') else {
        return tag.to_string();
    };
    let end = start + end_rel;
    let abs = resolve_url(base, &tag[start..end]);
    format!("{}{}{}", &tag[..start], abs, &tag[end..])
}

/// 解析 HLS 媒体播放列表文本（`base_url` 为播放列表自身地址，用于把相对分片 / 密钥地址补全）。
/// 不是有效媒体播放列表（没有分片）时返回 None。
pub fn parse_hls_media(text: &str, base_url: &str) -> Option<HlsPlaylist> {
    let mut pl = HlsPlaylist::default();
    let mut pending: Vec<String> = Vec::new();
    let mut pending_disc = false;
    let mut pending_dur_ms: Option<i64> = None;
    let mut cum: i64 = 0;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            if line.starts_with("#EXT-X-ENDLIST") {
                pl.end_list = true;
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                pl.media_sequence = rest.trim().parse().unwrap_or(0);
                continue;
            }
            if line.to_ascii_uppercase().starts_with("#EXT-X-PLAYLIST-TYPE:") && line.to_ascii_uppercase().contains("VOD") {
                pl.vod_type = true;
            }
            if line.starts_with("#EXT-X-DISCONTINUITY") {
                pending_disc = true;
            }
            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                let d = rest.split(',').next().unwrap_or("").trim().parse::<f64>().unwrap_or(0.0);
                pending_dur_ms = Some((d.max(0.0) * 1000.0).round() as i64);
            }
            let tag = rewrite_uri_attr(line, base_url);
            if pl.segments.is_empty() && pending.is_empty() && pending_dur_ms.is_none() && !pending_disc {
                // 第一个分片之前的全局标签
                pl.header_tags.push(tag);
            } else {
                pending.push(tag);
            }
            continue;
        }
        // 分片地址行
        let dur_ms = pending_dur_ms.take().unwrap_or(0);
        pl.segments.push(HlsSegment {
            start_ms: cum,
            dur_ms,
            url: resolve_url(base_url, line),
            discontinuity: pending_disc,
        });
        pl.seg_tags.push(std::mem::take(&mut pending));
        pending_disc = false;
        cum += dur_ms;
    }
    if pl.segments.is_empty() {
        return None;
    }
    pl.total_ms = cum;
    Some(pl)
}

/// 起点对应的分片序号：分片起点 ≤ 目标位置 的最后一个分片（目标在开头时取第 0 个）。
/// 分片是 HLS 的最小可寻址单位，实际起播时间就是该分片的起点（最多比目标早一个分片时长）。
pub fn hls_start_index(pl: &HlsPlaylist, start_ms: i64) -> usize {
    if pl.segments.is_empty() {
        return 0;
    }
    let req = start_ms.max(0);
    let idx = pl.segments.partition_point(|s| s.start_ms <= req);
    idx.saturating_sub(1).min(pl.segments.len() - 1)
}

/// 生成「从第 `idx` 个分片开始」的裁剪播放列表（相对地址已补全为绝对地址）：
/// 直接把起始分片作为列表第一项，ffmpeg 一开读就抓目标分片转码，不必先读开头分片再 `-ss` 跳转。
/// 起始分片之前的 `#EXT-X-KEY` / `#EXT-X-MAP` 等状态标签保留在头部，分片自带的标签（含不连续点）原样保留。
/// 返回 (播放列表文本, 实际起点毫秒)。
pub fn trim_hls_playlist(pl: &HlsPlaylist, idx: usize) -> (String, i64) {
    if pl.segments.is_empty() {
        return (String::new(), 0);
    }
    let idx = idx.min(pl.segments.len() - 1);
    let mut out = String::from("#EXTM3U\n");
    let mut has_type = false;
    for tag in &pl.header_tags {
        if tag.starts_with("#EXT-X-MEDIA-SEQUENCE") || tag.starts_with("#EXT-X-ENDLIST") {
            continue;
        }
        if tag.starts_with("#EXT-X-PLAYLIST-TYPE") {
            has_type = true;
        }
        out.push_str(tag);
        out.push('\n');
    }
    if !has_type {
        out.push_str("#EXT-X-PLAYLIST-TYPE:VOD\n");
    }
    out.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{}\n", pl.media_sequence + idx as u64));
    // 起始分片之前的加密密钥 / fMP4 初始化段状态要带到裁剪列表头部（密钥可能在列表中轮换、MAP 只声明一次）
    let (mut last_key, mut last_map) = (None::<String>, None::<String>);
    for i in 0..idx {
        if let Some(tags) = pl.seg_tags.get(i) {
            for t in tags {
                if t.starts_with("#EXT-X-KEY") {
                    last_key = Some(t.clone());
                } else if t.starts_with("#EXT-X-MAP") {
                    last_map = Some(t.clone());
                }
            }
        }
    }
    if let Some(k) = last_key {
        out.push_str(&k);
        out.push('\n');
    }
    if let Some(m) = last_map {
        out.push_str(&m);
        out.push('\n');
    }
    for i in idx..pl.segments.len() {
        if let Some(tags) = pl.seg_tags.get(i) {
            for t in tags {
                out.push_str(t);
                out.push('\n');
            }
        }
        out.push_str(&pl.segments[i].url);
        out.push('\n');
    }
    out.push_str("#EXT-X-ENDLIST\n");
    (out, pl.segments[idx].start_ms)
}

/// 判断地址看起来是 HLS 播放列表（http(s) 且路径含 `.m3u8`）。
fn looks_like_hls(src: &str) -> bool {
    let s = src.trim();
    if !is_http(s) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let before_q = lower.split('?').next().unwrap_or("");
    before_q.contains(".m3u8")
}

/// 同步 GET 文本（阻塞版 reqwest，跑在独立线程里，避免嵌套运行时问题）。
/// UA / Referer 与 ffmpeg 拉流保持一致（不少站点校验防盗链）。返回 (重定向后的最终地址, 文本)。
fn http_get_text(url: &str, ua: &str, referer: &str, timeout: Duration) -> Result<(String, String), String> {
    let (url_s, ua_s, ref_s) = (url.to_string(), ua.trim().to_string(), referer.trim().to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("cast-hls-get".into())
        .spawn(move || {
            let res = (|| -> Result<(String, String), String> {
                let mut b = reqwest::blocking::Client::builder()
                    .connect_timeout(Duration::from_secs(3))
                    .timeout(timeout)
                    .redirect(reqwest::redirect::Policy::limited(8));
                let ua_use = if ua_s.is_empty() { crate::util::DEFAULT_UA.to_string() } else { ua_s };
                b = b.user_agent(ua_use);
                let client = b.build().map_err(|e| e.to_string())?;
                let mut rb = client.get(&url_s);
                if !ref_s.is_empty() {
                    rb = rb.header("Referer", ref_s);
                }
                let resp = rb.send().map_err(|e| e.to_string())?;
                if !resp.status().is_success() {
                    return Err(format!("HTTP {}", resp.status().as_u16()));
                }
                let final_url = resp.url().to_string();
                let text = resp.text().map_err(|e| e.to_string())?;
                Ok((final_url, text))
            })();
            let _ = tx.send(res);
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(timeout + Duration::from_secs(1)).map_err(|_| "取播放列表超时".to_string())?
}

/// HLS 播放列表请求超时（每个请求）：比 `ffmpeg -i` 探测快得多（通常 1~2 个请求、亚秒级）
const HLS_FETCH_TIMEOUT: Duration = Duration::from_secs(4);

/// 生成 ffmpeg 参数：输入选项（UA / Referer / 读写超时 / `-ss` 起点）必须在 `-i` 之前，
/// 输出固定 `-f mpegts pipe:1` 并开 `-flush_packets 1`（每写完一个包就吐出来，边转边发）。
/// `start_ms > 0` 时在输入端跳转（快进 / 拖动进度条后的续播起点），输出时间从 0 重新计时。
/// `fps` 为探测到的片源帧率：重编码时用 `fps=<fps>` 把输出统一成恒定帧率。
pub fn build_ffmpeg_args(
    mode: Mode,
    src: &str,
    ua: &str,
    referer: &str,
    start_ms: i64,
    fps: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = vec!["-nostdin".into(), "-hide_banner".into(), "-loglevel".into(), "error".into()];
    a.extend(["-progress".into(), "pipe:2".into(), "-nostats".into()]);
    if is_http(src) {
        if !ua.trim().is_empty() {
            a.push("-user_agent".into());
            a.push(ua.trim().to_string());
        }
        if !referer.trim().is_empty() {
            a.push("-referer".into());
            a.push(referer.trim().to_string());
        }
        a.extend(["-rw_timeout".into(), "15000000".into()]);
    }
    if start_ms > 0 {
        a.push("-ss".into());
        a.push(format!("{:.3}", start_ms as f64 / 1000.0));
    }
    a.push("-i".into());
    a.push(src.to_string());
    match mode {
        Mode::Copy => {
            a.extend(["-c".into(), "copy".into()]);
        }
        Mode::Transcode => {
            a.extend(
                [
                    "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-maxrate", "5M", "-bufsize", "10M",
                    "-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.0",
                ]
                .iter()
                .map(|s| s.to_string()),
            );
            // 恒定帧率：广告 / 混合帧率片段统一到片源帧率，避免输出中段帧率跳变
            if let Some(f) = fps {
                a.push("-vf".into());
                a.push(format!("fps={}", f));
            }
            a.extend(
                [
                    // 音频按采样点重新计时：消除插播广告 / 时间戳回跳导致的非单调 DTS
                    "-af", "asetpts=N/SR/TB", "-c:a", "aac", "-b:a", "128k", "-ac", "2", "-ar", "44100",
                ]
                .iter()
                .map(|s| s.to_string()),
            );
        }
    }
    a.extend(
        ["-f", "mpegts", "-muxdelay", "0", "-muxpreload", "0", "-flush_packets", "1", "pipe:1"]
            .iter()
            .map(|s| s.to_string()),
    );
    a
}

/// 解析 ffmpeg `-progress` 的一行，返回已转出的媒体时间（毫秒）。
fn parse_progress_line(line: &str) -> Option<i64> {
    let (k, v) = line.split_once('=')?;
    let k = k.trim();
    if k != "out_time_us" && k != "out_time_ms" {
        return None;
    }
    let v = v.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("N/A") {
        return None;
    }
    v.parse::<i64>().ok().map(|us| us / 1000)
}

// ───────────────────────────── 本机 IP / ffmpeg 查找 ─────────────────────────────

fn same_subnet24(a: Ipv4Addr, b: Ipv4Addr) -> bool {
    let (a, b) = (a.octets(), b.octets());
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2]
}

/// 从本机接口地址里挑一个电视能访问到的：优先与电视同 /24 网段的，其次按到电视的路由出口，
/// 再退回第一个非回环接口。
pub fn choose_local_ip(ips: &[Ipv4Addr], dev_ip: Option<Ipv4Addr>, route_ip: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    if let Some(dev) = dev_ip {
        if let Some(ip) = ips.iter().copied().find(|ip| same_subnet24(*ip, dev)) {
            return Some(ip);
        }
    }
    if let Some(r) = route_ip {
        if !r.is_loopback() && !r.is_unspecified() && !r.is_link_local() {
            return Some(r);
        }
    }
    ips.iter().copied().find(|ip| !ip.is_loopback()).or_else(|| ips.first().copied())
}

/// 选与电视（`dev_addr` = "ip:port"）互通的本机 IPv4。
pub fn pick_local_ip(dev_addr: &str) -> Option<Ipv4Addr> {
    let dev_ip: Option<Ipv4Addr> = dev_addr.split(':').next().and_then(|s| s.trim().parse().ok());
    let ips = crate::dlna::local_ipv4s();
    let route_ip = dev_ip.and_then(|d| {
        let s = UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect((d, 9)).ok()?;
        match s.local_addr().ok()?.ip() {
            IpAddr::V4(v) => Some(v),
            _ => None,
        }
    });
    choose_local_ip(&ips, dev_ip, route_ip)
}

/// 找 ffmpeg：环境变量 `RUSTBOX_FFMPEG` → `rustbox.exe` 同目录的 `ffmpeg.exe`（含 `ffmpeg\bin\`）
/// → 可选组件目录（`%LOCALAPPDATA%\RustBox\components`，v0.3.41）→ 开发构建时向上找 `bin/ffmpeg.exe` → PATH 里的 `ffmpeg.exe`。
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RUSTBOX_FFMPEG") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join("ffmpeg.exe"),
                dir.join("ffmpeg").join("ffmpeg.exe"),
                dir.join("ffmpeg").join("bin").join("ffmpeg.exe"),
            ] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
            // v0.3.41：程序内下载的可选组件（程序目录可写时即 dir，否则回落目录）
            for d in crate::components::extra_search_dirs() {
                let cand = d.join("ffmpeg.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
            // 开发构建：exe 在 target/release 下，工程根目录的 bin/ffmpeg.exe
            if let Some(root) = dir.parent().and_then(|d| d.parent()) {
                let cand = root.join("bin").join("ffmpeg.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("where");
        c.arg("ffmpeg.exe").stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
        if let Ok(out) = c.output() {
            if out.status.success() {
                let first = String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_string();
                let pb = PathBuf::from(first);
                if pb.is_file() {
                    return Some(pb);
                }
            }
        }
    }
    None
}

fn hidden_cmd(ffmpeg: &Path) -> Command {
    let mut c = Command::new(ffmpeg);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW：不要弹出黑色控制台窗口
        c.creation_flags(0x0800_0000);
    }
    c
}

/// 快速探测片源：`ffmpeg -i <src>`（不带输出，打印完输入信息就退出）。最多等 6 秒。
/// 返回（输出策略, 是否直播, 时长毫秒, 视频帧率）。
fn probe_source(
    ffmpeg: &Path,
    src: &str,
    ua: &str,
    referer: &str,
) -> Result<(Mode, bool, i64, Option<String>), String> {
    let mut c = hidden_cmd(ffmpeg);
    if is_http(src) {
        if !ua.trim().is_empty() {
            c.arg("-user_agent").arg(ua.trim());
        }
        if !referer.trim().is_empty() {
            c.arg("-referer").arg(referer.trim());
        }
        c.arg("-rw_timeout").arg("15000000");
    }
    c.arg("-i").arg(src);
    c.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("无法启动 ffmpeg：{}", e))?;
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(mut se) = stderr {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = se.read_to_string(&mut s);
            let _ = tx.send(s);
        });
    }
    let text = match rx.recv_timeout(Duration::from_secs(6)) {
        Ok(t) => {
            let _ = child.wait();
            t
        }
        Err(_) => {
            // 探测超时：杀掉 ffmpeg，按「时长未知」继续——**不能当直播**：直播会把起点强制置 0 从头转，
            // 而真实 HLS 片源 `ffmpeg -i` 探测（要读开头分片）实测 5~8 秒，旧版 6 秒超时会让
            // 「从中间投屏」退回从头开始
            let _ = child.kill();
            let _ = child.wait();
            return Ok((Mode::Transcode, false, 0, None));
        }
    };
    if !text.contains("Input #0") && !text.contains("Stream #") {
        // 取最后一行有内容的 stderr 作为原因（常见：403 / 404 / 连接超时）
        let last = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).last().unwrap_or("");
        let msg = if last.is_empty() { "ffmpeg 无法读取片源".to_string() } else { last.to_string() };
        return Err(msg);
    }
    let (mode, live, dur_ms) = parse_probe(&text);
    Ok((mode, live, dur_ms, parse_probe_fps(&text)))
}

/// 中继实际起转位置（毫秒，纯函数便于单测）：
/// - 直播：没有起点概念，忽略；
/// - 已知时长：夹在 `[0, 时长 - 1s]`（与拖动进度条的上限一致，避免一开转就结束）；
/// - 时长未知（探测失败 / 超时）：保留起点，**不因未知而从头开始**。
pub fn clamp_start(live: bool, dur_ms: i64, start_ms: i64) -> i64 {
    let s = start_ms.max(0);
    if live {
        0
    } else if dur_ms > 0 {
        s.min((dur_ms - 1000).max(0))
    } else {
        s
    }
}

/// 中继起转方案（`plan_hls` / `plan_by_probe` 生成）。
#[derive(Clone, Debug)]
struct SourcePlan {
    mode: Mode,
    live: bool,
    dur_ms: i64,
    /// 实际起转位置（毫秒）：HLS 裁剪路径下对齐到目标分片起点；界面显示位置 = 它 + 已转出时长
    start_ms: i64,
    /// 传给 ffmpeg 输入端的 `-ss`（毫秒；HLS 裁剪路径已把起点写进播放列表，不需要 -ss）
    ss_ms: i64,
    fps: Option<String>,
    /// ffmpeg 的 `-i` 输入（原片源地址，或本机提供的裁剪播放列表地址）
    input: String,
    /// 本机要提供的裁剪播放列表内容（HLS 点播快速路径）
    playlist_body: Option<String>,
}

/// 快速探测单个分片的帧率（只读前 ~128KB）：对分片地址跑限制 probesize 的 `ffmpeg -i`，最多等 4 秒。
/// 只在「后面还有不连续点（插播 / 拼接可能换帧率）」时才调用，用于 `-vf fps=<帧率>` 归一；
/// 失败返回 None（再退回完整探测取帧率）。
fn probe_fps_segment(ffmpeg: &Path, seg_url: &str, ua: &str, referer: &str) -> Option<String> {
    let mut c = hidden_cmd(ffmpeg);
    if is_http(seg_url) {
        if !ua.trim().is_empty() {
            c.arg("-user_agent").arg(ua.trim());
        }
        if !referer.trim().is_empty() {
            c.arg("-referer").arg(referer.trim());
        }
        c.arg("-rw_timeout").arg("15000000");
    }
    c.args(["-probesize", "131072", "-analyzeduration", "500000", "-i"]).arg(seg_url);
    c.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().ok()?;
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(mut se) = stderr {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = se.read_to_string(&mut s);
            let _ = tx.send(s);
        });
    }
    let text = match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(t) => {
            let _ = child.wait();
            t
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    parse_probe_fps(&text)
}

/// HLS 点播播放列表缓存（v0.3.29）：同一片源短时间内反复拖动 / 反复投屏时复用已解析的分片表，
/// 省去再取 master / 媒体列表的 1~3 秒网络耗时（切换进度点时电视更快看到新位置）。
/// 只缓存 VOD 列表（直播列表会滚动变化）；TTL 5 分钟、最多 8 条。
const HLS_CACHE_TTL: Duration = Duration::from_secs(300);
const HLS_CACHE_MAX: usize = 8;

struct HlsCacheEntry {
    key: String,
    at: Instant,
    pl: HlsPlaylist,
}

static HLS_CACHE: Mutex<Vec<HlsCacheEntry>> = Mutex::new(Vec::new());

fn hls_cache_key(src: &str, ua: &str, referer: &str) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        src.trim(),
        ua.trim(),
        referer.trim(),
        crate::adfilter::enabled()
    )
}

fn hls_cache_get(key: &str) -> Option<HlsPlaylist> {
    let mut cache = HLS_CACHE.lock().unwrap();
    let now = Instant::now();
    cache.retain(|e| now.duration_since(e.at) < HLS_CACHE_TTL);
    cache.iter().find(|e| e.key == key).map(|e| e.pl.clone())
}

fn hls_cache_put(key: String, pl: &HlsPlaylist) {
    if !pl.is_vod() || pl.total_ms <= 0 {
        return;
    }
    let mut cache = HLS_CACHE.lock().unwrap();
    let now = Instant::now();
    cache.retain(|e| now.duration_since(e.at) < HLS_CACHE_TTL && e.key != key);
    cache.push(HlsCacheEntry {
        key,
        at: now,
        pl: pl.clone(),
    });
    if cache.len() > HLS_CACHE_MAX {
        let drop_n = cache.len() - HLS_CACHE_MAX;
        cache.drain(..drop_n);
    }
}

#[cfg(test)]
fn hls_cache_clear() {
    HLS_CACHE.lock().unwrap().clear();
}

/// 帧率探测缓存（v0.3.29）：同一分片的帧率结果（含探测失败）复用，避免每次拖回前半段都再等 4 秒探测。
const FPS_CACHE_MAX: usize = 16;
static FPS_CACHE: Mutex<Vec<(String, Option<String>)>> = Mutex::new(Vec::new());

fn probe_fps_cached(ffmpeg: &Path, seg_url: &str, ua: &str, referer: &str) -> Option<String> {
    if seg_url.trim().is_empty() {
        return None;
    }
    let key = format!("{}\n{}\n{}", seg_url.trim(), ua.trim(), referer.trim());
    if let Some(hit) = FPS_CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone())
    {
        return hit;
    }
    let v = probe_fps_segment(ffmpeg, seg_url, ua, referer)
        .or_else(|| probe_source(ffmpeg, seg_url, ua, referer).ok().and_then(|(_, _, _, f)| f));
    let mut cache = FPS_CACHE.lock().unwrap();
    if cache.len() >= FPS_CACHE_MAX {
        cache.remove(0);
    }
    cache.push((key, v.clone()));
    v
}

/// HLS 快速路径：自己取 m3u8（1~2 个请求，通常不到 1 秒；旧流程 `ffmpeg -i` 探测要 5~8 秒）——
/// - 点播（`#EXT-X-ENDLIST` / `VOD`）：解析全部分片得到准确时长，裁剪出「从当前播放位置所在分片开始」的
///   播放列表交给 ffmpeg（`playlist_url` 为本机提供的地址），一开读就抓目标分片转码（起点准确、起播快）；
///   后面还有 `#EXT-X-DISCONTINUITY` 时再快探测帧率，用 `-vf fps` 归一帧率；
/// - 直播：原样交给 ffmpeg（转码、无时长）；
/// - 不是 HLS / 取列表失败：返回 None，由 `plan_by_probe` 走 `ffmpeg -i` 探测。
fn plan_hls(
    ffmpeg: &Path,
    src: &str,
    ua: &str,
    referer: &str,
    start_ms: i64,
    playlist_url: &str,
) -> Option<SourcePlan> {
    if !looks_like_hls(src) {
        return None;
    }
    // 同一片源再次起转（拖动 / 换进度 / 重投）：直接复用已解析的点播分片表
    let key = hls_cache_key(src, ua, referer);
    if let Some(pl) = hls_cache_get(&key) {
        dbg_log(&format!(
            "hls_cache hit src={} segments={} total_ms={}",
            src,
            pl.segments.len(),
            pl.total_ms
        ));
        return Some(plan_hls_with(ffmpeg, src, ua, referer, start_ms, playlist_url, pl));
    }
    let (final_url, mut text) = http_get_text(src, ua, referer, HLS_FETCH_TIMEOUT).ok()?;
    let base = final_url;
    if text.contains("#EXT-X-STREAM-INF") {
        // master 列表：取第一个变体（与 ffmpeg 选择一致）
        let variant = pick_master_variant(&text, &base)?;
        let (v_final, v_text) = http_get_text(&variant, ua, referer, HLS_FETCH_TIMEOUT).ok()?;
        // v0.3.45：媒体列表先过广告过滤（开关关闭时原样返回），再解析裁剪
        let v_text = crate::adfilter::filter_if_enabled(&v_text);
        let pl = parse_hls_media(&v_text, &v_final)?;
        hls_cache_put(key, &pl);
        return Some(plan_hls_with(ffmpeg, src, ua, referer, start_ms, playlist_url, pl));
    }
    let text = crate::adfilter::filter_if_enabled(&text);
    let pl = parse_hls_media(&text, &base)?;
    hls_cache_put(key, &pl);
    Some(plan_hls_with(ffmpeg, src, ua, referer, start_ms, playlist_url, pl))
}

fn plan_hls_with(
    ffmpeg: &Path,
    src: &str,
    ua: &str,
    referer: &str,
    start_ms: i64,
    playlist_url: &str,
    pl: HlsPlaylist,
) -> SourcePlan {
    if !pl.is_vod() || pl.total_ms <= 0 {
        // 直播 HLS：原样交给 ffmpeg
        return SourcePlan {
            mode: Mode::Transcode,
            live: true,
            dur_ms: 0,
            start_ms: 0,
            ss_ms: 0,
            fps: None,
            input: src.to_string(),
            playlist_body: None,
        };
    }
    let dur_ms = pl.total_ms;
    let req = clamp_start(false, dur_ms, start_ms);
    let idx = hls_start_index(&pl, req);
    let (body, actual_start) = trim_hls_playlist(&pl, idx);
    // 帧率归一（`-vf fps=<帧率>`）只在后面还有不连续点时才需要（插播 / 拼接段可能换帧率）
    let need_fps = pl.segments.iter().skip(idx + 1).any(|s| s.discontinuity);
    let fps = if need_fps {
        let seg_url = pl.segments.get(idx).map(|s| s.url.as_str()).unwrap_or("");
        probe_fps_cached(ffmpeg, seg_url, ua, referer)
    } else {
        None
    };
    SourcePlan {
        mode: Mode::Transcode,
        live: false,
        dur_ms,
        start_ms: actual_start,
        ss_ms: 0,
        fps,
        input: playlist_url.to_string(),
        playlist_body: Some(body),
    }
}

/// 常规路径（非 HLS / 取播放列表失败）：`ffmpeg -i` 探测编码与时长，需要时输入端 `-ss` 跳转。
fn plan_by_probe(ffmpeg: &Path, src: &str, ua: &str, referer: &str, start_ms: i64) -> Result<SourcePlan, String> {
    let (mode, live, dur_ms, fps) = probe_source(ffmpeg, src, ua, referer)?;
    let start_ms = clamp_start(live, dur_ms, start_ms);
    Ok(SourcePlan {
        mode,
        live,
        dur_ms,
        start_ms,
        ss_ms: start_ms,
        fps,
        input: src.to_string(),
        playlist_body: None,
    })
}

// ───────────────────────────── 中继服务 ─────────────────────────────

fn random_token() -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::time::SystemTime::now().hash(&mut h);
    std::process::id().hash(&mut h);
    (&h as *const _ as usize).hash(&mut h);
    format!("{:016x}", h.finish())
}

struct State {
    gen: u64,
    /// 磁盘缓存文件（v0.3.24）：ffmpeg 输出追加写到这里，电视连接按 `sent` 偏移读出；
    /// 所有读写都在 State 锁内进行（同一句柄 seek + 读/写），换会话时截断清零。
    file: std::fs::File,
    produced: u64,
    sent: u64,
    has_client: bool,
    /// 本次会话是否曾有电视连上过
    had_client: bool,
    /// 初始预缓冲会话：第一个 GET 直接接管，不重启
    fresh: bool,
    finished: bool,
    err: String,
    out_ms: i64,
    dur_ms: i64,
    live: bool,
    peer: String,
    /// 转码线程最后一行日志（进程非 0 退出时作为错误信息）
    last_log: String,
    exit: Option<i32>,
    /// 转码读线程正因提前缓存达到上限 / 领先太多而停读等电视（v0.3.24）
    waiting_ahead: bool,
    /// 电视已播到的估算位置（毫秒，单调递增；v0.3.24）
    played_ms: i64,
    /// 供流会话代号（v0.3.47）：每次「预缓冲接管 / 断线续供 / 重开会话」自增。
    /// 同一转码世代（`gen`）下可能换连接（续供不重启 ffmpeg），旧连接线程据此判定自己已过期，
    /// 不再改 `sent` / `has_client` 等会话状态。
    epoch: u64,
}

/// 估算电视已播到的输出时间（毫秒，相对本会话起点；纯函数便于单测）：
/// 已发送字节占已转出字节的比例 × 已转出媒体时长。电视暂停 / 断开时 `sent` 不再增长，
/// 估算位置随之前移停止，转码便继续往前预缓存。
pub(crate) fn estimate_served_ms(out_ms: i64, produced: u64, sent: u64) -> i64 {
    if produced == 0 || sent == 0 {
        return 0;
    }
    let out = out_ms.max(0);
    let v = (out as i128 * sent as i128 / produced as i128) as i64;
    v.clamp(0, out)
}

/// 背压判定（纯函数便于单测）：是否应暂停从 ffmpeg 读更多数据。
/// - 直播 / 长度未知 / 关闭提前缓存（`precache_ms <= 0`）：沿用旧的内存字节上限
///   （无客户端 `PREBUF_MAX`、有客户端 `AHEAD_MAX`）；
/// - 点播 + 提前缓存：只要「已转出时长 − 电视已播估算时长」达到 `precache_ms` 就停读，
///   内容留在磁盘缓存里；电视暂停 / 断开时 `served_ms` 不动，转码持续推进到上限为止。
///   另设体积上限 `CACHE_MAX_BYTES` 防呆。
pub(crate) fn should_throttle(
    live: bool,
    precache_ms: i64,
    out_ms: i64,
    served_ms: i64,
    produced: u64,
    sent: u64,
    has_client: bool,
) -> bool {
    if live || precache_ms <= 0 {
        let ahead = produced.saturating_sub(sent) as usize;
        let limit = if has_client { AHEAD_MAX } else { PREBUF_MAX };
        return ahead >= limit;
    }
    let ahead_ms = out_ms.max(0).saturating_sub(served_ms.max(0));
    ahead_ms >= precache_ms || produced.saturating_sub(sent) >= CACHE_MAX_BYTES
}

struct Shared {
    ffmpeg: PathBuf,
    src: String,
    ua: String,
    referer: String,
    path: String,
    mode: Mode,
    /// 探测到的视频帧率（如 "25"）；重编码时用于恒定帧率归一
    fps: Option<String>,
    live: bool,
    dur_ms: i64,
    /// 片源起转位置（毫秒）：界面显示位置 = start_ms + out_ms；HLS 裁剪路径下为对齐到的分片起点
    start_ms: i64,
    /// 传给 ffmpeg 输入端的 `-ss`（毫秒；0 = 不跳转。HLS 裁剪路径已把起点写进播放列表）
    ss_ms: i64,
    /// 本机提供的裁剪播放列表路径（HLS 快速路径；空 = 不提供）
    playlist_path: String,
    /// 裁剪后的 HLS 播放列表内容（`Some` 时 ffmpeg 从本机 `/cast/<token>.m3u8` 取它）
    playlist_body: Option<String>,
    /// 提前缓存目标时长（毫秒；0 = 关闭）；运行中可通过 `Relay::set_precache_ms` 修改
    precache_ms: AtomicI64,
    /// 磁盘缓存文件路径（Shared 释放时删除）
    cache_path: PathBuf,
    st: Mutex<State>,
    cv: Condvar,
    child: Mutex<Option<Child>>,
    /// 在途客户端连接（`peer` → 克隆句柄）：换会话 / 停止中继时 `shutdown` 它们，
    /// 让阻塞在写上的连接线程立刻醒来退出（电视播放器缓冲满时会长时间不读 socket）。
    clients: Mutex<Vec<(SocketAddr, TcpStream)>>,
    /// 中继已被要求停止（v0.3.47）：`pump_output` 在背压等待里也要看它并及时退出——
    /// 否则「到达提前缓存上限后停读」的线程永远卡在等待循环里，持有 `Arc<Shared>` 不释放，
    /// 缓存文件（单集可达数百 MB）永远不会被 `Shared::drop` 删掉。
    stopped: AtomicBool,
    started: Instant,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.cache_path);
    }
}

/// 毫秒 → `mm:ss`（超过 1 小时为 `h:mm:ss`）。
pub fn fmt_ms(ms: i64) -> String {
    let secs = (ms.max(0) / 1000) as u64;
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

fn set_err(shared: &Shared, gen: u64, msg: String) {
    dbg_log(&format!("set_err gen={} msg={}", gen, msg));
    let mut st = shared.st.lock().unwrap();
    if st.gen == gen && st.err.is_empty() {
        st.err = msg;
    }
    shared.cv.notify_all();
}

fn kill_child(shared: &Shared) {
    let old = shared.child.lock().unwrap().take();
    if let Some(mut c) = old {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// 叫醒所有在途连接：`shutdown` 让阻塞在写上的连接线程立刻返回错误并退出。
/// 用于换会话（旧世代连接不再需要）与停止中继（绝不能漏下卡在 write 上的线程）。
fn shutdown_clients(shared: &Shared) {
    let list: Vec<(SocketAddr, TcpStream)> = std::mem::take(&mut *shared.clients.lock().unwrap());
    for (_, c) in list {
        let _ = c.shutdown(std::net::Shutdown::Both);
    }
}

/// 启动一次新的 ffmpeg 会话（先作废旧会话）。`fresh=true` 表示这是预缓冲会话（可被第一个 GET 接管）。
/// 返回 `(gen, epoch)`：转码世代与供流会话代号，供连接线程核对。
fn begin_session(shared: &Arc<Shared>, fresh: bool, has_client: bool, peer: &str) -> (u64, u64) {
    let (gen, epoch) = {
        let mut st = shared.st.lock().unwrap();
        st.gen += 1;
        st.epoch = st.epoch.wrapping_add(1);
        // 新会话从头转：截断磁盘缓存文件（同一句柄，锁内操作避免与旧读线程交叠）
        let _ = st.file.set_len(0);
        let _ = st.file.seek(SeekFrom::Start(0));
        st.produced = 0;
        st.sent = 0;
        st.has_client = has_client;
        st.had_client = has_client;
        st.fresh = fresh;
        st.finished = false;
        st.err.clear();
        st.out_ms = 0;
        st.dur_ms = shared.dur_ms;
        st.live = shared.live;
        st.last_log.clear();
        st.exit = None;
        st.waiting_ahead = false;
        st.played_ms = 0;
        if has_client {
            st.peer = peer.to_string();
        } else {
            st.peer.clear();
        }
        (st.gen, st.epoch)
    };
    // 旧进程在锁外杀掉（gen 已变，旧读线程不会再往新缓冲里写）
    shutdown_clients(shared);
    kill_child(shared);
    dbg_log(&format!(
        "begin_session gen={} epoch={} fresh={} has_client={} peer={} precache_ms={}",
        gen,
        epoch,
        fresh,
        has_client,
        peer,
        shared.precache_ms.load(Ordering::Relaxed)
    ));
    spawn_ffmpeg(shared, gen);
    (gen, epoch)
}

fn spawn_ffmpeg(shared: &Arc<Shared>, gen: u64) {
    let args = build_ffmpeg_args(shared.mode, &shared.src, &shared.ua, &shared.referer, shared.ss_ms, shared.fps.as_deref());
    let mut c = hidden_cmd(&shared.ffmpeg);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    match c.args(&args).spawn() {
        Ok(mut child) => {
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            *shared.child.lock().unwrap() = Some(child);
            if let Some(se) = stderr {
                let sh = shared.clone();
                let _ = std::thread::Builder::new()
                    .name("relay-progress".into())
                    .spawn(move || pump_progress(sh, se, gen));
            }
            if let Some(so) = stdout {
                let sh = shared.clone();
                let _ = std::thread::Builder::new()
                    .name("relay-out".into())
                    .spawn(move || pump_output(sh, so, gen));
            } else {
                set_err(shared, gen, "ffmpeg 没有输出管道".to_string());
            }
        }
        Err(e) => {
            set_err(shared, gen, format!("无法启动 ffmpeg：{}", e));
            let mut st = shared.st.lock().unwrap();
            if st.gen == gen {
                st.finished = true;
            }
            shared.cv.notify_all();
        }
    }
}

/// 读 ffmpeg 的 stdout（MPEG-TS），追加写入磁盘缓存；到提前缓存上限 / 领先太多时等待（背压）。
fn pump_output(shared: Arc<Shared>, mut out: impl Read, gen: u64) {
    let mut buf = [0u8; 32 * 1024];
    let mut io_err: Option<String> = None;
    loop {
        // 背压：提前缓存到上限（或旧模式的字节领先上限）时先不读 ffmpeg，管道写满后 ffmpeg 暂停产出
        {
            let mut st = shared.st.lock().unwrap();
            loop {
                if st.gen != gen || shared.stopped.load(Ordering::Relaxed) {
                    // 会话已换或中继已停止：必须退出等待循环，否则线程与 Arc<Shared> 会一直挂着
                    return;
                }
                let precache = shared.precache_ms.load(Ordering::Relaxed);
                let throttle = should_throttle(
                    st.live || shared.live,
                    precache,
                    st.out_ms,
                    st.played_ms,
                    st.produced,
                    st.sent,
                    st.has_client,
                );
                if !throttle {
                    break;
                }
                if !st.waiting_ahead {
                    st.waiting_ahead = true;
                    shared.cv.notify_all();
                }
                let (g, _) = shared.cv.wait_timeout(st, Duration::from_millis(100)).unwrap();
                st = g;
            }
            if st.waiting_ahead {
                st.waiting_ahead = false;
                shared.cv.notify_all();
            }
            if shared.stopped.load(Ordering::Relaxed) {
                return;
            }
        }
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                // 写缓存文件与读端共用 State 里的同一句柄：全程持锁，换会话时 truncate 不会与写交叠
                let mut st = shared.st.lock().unwrap();
                if st.gen != gen || shared.stopped.load(Ordering::Relaxed) {
                    return;
                }
                let off = st.produced;
                let wrote = match st.file.seek(SeekFrom::Start(off)) {
                    Ok(_) => st.file.write_all(&buf[..n]),
                    Err(e) => Err(e),
                };
                if let Err(e) = wrote {
                    io_err = Some(format!("缓存写入失败：{}", e));
                    break;
                }
                st.produced += n as u64;
                shared.cv.notify_all();
            }
            Err(_) => break,
        }
    }
    // stdout 结束：回收子进程，记录退出码（写缓存失败时先杀掉还在写管道的 ffmpeg）
    let code = {
        let mut g = shared.child.lock().unwrap();
        match g.take() {
            Some(mut c) => {
                if io_err.is_some() {
                    let _ = c.kill();
                }
                c.wait().ok().and_then(|s| s.code())
            }
            None => None,
        }
    };
    let mut st = shared.st.lock().unwrap();
    if st.gen == gen {
        if let Some(e) = io_err {
            if st.err.is_empty() {
                st.err = e;
            }
        }
        st.finished = true;
        st.waiting_ahead = false;
        st.exit = code;
        if code.unwrap_or(0) != 0 && st.err.is_empty() {
            let msg = if st.last_log.is_empty() {
                format!("转码进程异常退出（{}）", code.unwrap_or(-1))
            } else {
                st.last_log.clone()
            };
            st.err = msg;
        }
        dbg_log(&format!(
            "ffmpeg_exit gen={} code={:?} out_ms={} produced={} sent={} err={:?} last_log={:?}",
            gen, code, st.out_ms, st.produced, st.sent, st.err, st.last_log
        ));
    }
    shared.cv.notify_all();
}

/// 读 ffmpeg 的 stderr：`-progress` 键值对更新已转码时长；其它行记为最后一条日志。
fn pump_progress(shared: Arc<Shared>, err: impl Read, gen: u64) {
    let reader = BufReader::new(err);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(ms) = parse_progress_line(t) {
            let mut st = shared.st.lock().unwrap();
            if st.gen == gen {
                st.out_ms = ms.max(st.out_ms.max(0));
            }
            continue;
        }
        if t.contains('=') && !t.contains(' ') {
            continue; // 其它 progress 字段（total_size / speed / progress=…）
        }
        let mut st = shared.st.lock().unwrap();
        if st.gen == gen {
            st.last_log = if t.len() > 240 { t[t.len() - 240..].to_string() } else { t.to_string() };
        }
    }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 解析 HTTP 请求行，返回（大写方法, 去掉 query 的路径）。
pub fn parse_request_line(text: &str) -> Option<(String, String)> {
    let line = text.lines().next()?.trim();
    let mut it = line.split_whitespace();
    let m = it.next()?;
    let t = it.next()?;
    Some((m.to_ascii_uppercase(), t.split('?').next().unwrap_or("").to_string()))
}

/// 调试日志：设置环境变量 RUSTBOX_CAST_LOG=<文件路径> 时记录中继连接详情（排障用）。
pub(crate) fn dbg_log(msg: &str) {
    if let Ok(p) = std::env::var("RUSTBOX_CAST_LOG") {
        if p.is_empty() {
            return;
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            let _ = writeln!(f, "[{:?}] {}", std::time::SystemTime::now(), msg);
        }
    }
}

/// 连接就绪设置：切回阻塞模式 + 关闭 Nagle + 读超时（只用于读请求头）。
/// Windows 上从非阻塞监听套接字 accept 出来的连接会继承非阻塞模式，
/// 必须显式切回阻塞：否则写缓冲满时会直接报 WSAEWOULDBLOCK(10035) 断流，
/// 电视表现为一连上就断、反复重连（见测试 nonblocking_listener_conn_is_blocking）。
/// 写不设超时：电视播放器缓冲满后会暂停读 socket（TCP 窗口归零），这并非断线；
/// 若设了写超时，Windows 会以 10060 报错且连接不可再用，中继会误判电视断开而 20 秒重连一次
/// （片段卡顿）。阻塞写由「换会话 / 停止中继」时的 `shutdown_clients` 负责唤醒退出。
fn prepare_conn(sock: &TcpStream) {
    let _ = sock.set_nonblocking(false);
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = sock.set_write_timeout(None);
}

fn serve_client(shared: &Arc<Shared>, stop: &AtomicBool, sock: TcpStream, peer: SocketAddr) {
    serve_client_inner(shared, stop, sock, peer);
    // 线程退出（正常收尾 / 被 shutdown）：注销连接并唤醒等待方
    shared.clients.lock().unwrap().retain(|(p, _)| *p != peer);
    shared.cv.notify_all();
}

fn serve_client_inner(shared: &Arc<Shared>, stop: &AtomicBool, mut sock: TcpStream, peer: SocketAddr) {
    prepare_conn(&sock);
    let t_conn = std::time::Instant::now();
    // 读请求头（到 \r\n\r\n 或 8KB 上限）
    let mut req = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match sock.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                req.extend_from_slice(&tmp[..n]);
                if find_bytes(&req, b"\r\n\r\n").is_some() || req.len() >= 8192 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&req).into_owned();
    dbg_log(&format!(
        "conn peer={} req={:?}",
        peer,
        text.chars().take(700).collect::<String>().replace("\r\n", " | ")
    ));
    let Some((method, path)) = parse_request_line(&text) else {
        dbg_log(&format!("conn peer={} bad request, close", peer));
        return;
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\ntransferMode.dlna.org: Streaming\r\nAccept-Ranges: none\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    // HLS 裁剪播放列表（v0.3.27）：供本机 ffmpeg 取「从当前播放位置所在分片开始」的列表
    if let Some(body) = shared.playlist_body.as_ref() {
        if path == shared.playlist_path {
            let phead = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if method == "HEAD" {
                let _ = sock.write_all(phead.as_bytes());
                return;
            }
            if method != "GET" {
                let _ = sock.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return;
            }
            if sock.write_all(phead.as_bytes()).is_ok() {
                let _ = sock.write_all(body.as_bytes());
            }
            dbg_log(&format!("conn peer={} playlist served bytes={}", peer, body.len()));
            return;
        }
    }
    if path != shared.path {
        let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    if method == "HEAD" {
        let _ = sock.write_all(head.as_bytes());
        return;
    }
    if method != "GET" {
        let _ = sock.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }

    // 决定这次 GET 怎么供流（v0.3.47）：
    // 1) 预缓冲 / 预转码好的会话（fresh，还没人连过）→ 直接接管，从缓存偏移 0 开始发
    //    （已全部转完的 `finished` 也一样：数据都在缓存里，不再截断重转，避免电视干等 / 断连）；
    // 2) 已有缓存但上次连接已断（电视自己重连、切换失败恢复原内容等）→ 续供：不截断缓存、不重启转码，
    //    从「上次已发送位置」接着发，电视几乎立刻接着播，已缓存的几十分钟不丢；
    // 3) 整集已转完且上次已全部发完（电视看完 / 整集下载完）又再次 GET → 重看：直接从已有缓存从头再发，不重转；
    // 4) 只有转码出错时，才重开会话从头转。
    let (gen, epoch) = {
        let mut st = shared.st.lock().unwrap();
        let fresh_take = st.fresh && !st.has_client;
        let has_more = st.sent < st.produced || !st.finished;
        let healthy = st.gen > 0 && st.err.is_empty();
        let take = healthy && (st.produced > 0 || !st.finished) && (fresh_take || has_more);
        let replay = healthy
            && !take
            && st.finished
            && !st.live
            && st.produced > 0
            && st.sent >= st.produced;
        if take || replay {
            let g = st.gen;
            if replay {
                // 整集缓存都在：从 0 重新发给电视，进度估算一起归零（不截断缓存、不重启 ffmpeg）
                st.sent = 0;
                st.played_ms = 0;
            }
            let resume_from = st.sent;
            let produced = st.produced;
            let finished = st.finished;
            st.fresh = false;
            st.has_client = true;
            st.had_client = true;
            st.peer = peer.ip().to_string();
            st.epoch = st.epoch.wrapping_add(1);
            let e = st.epoch;
            shared.cv.notify_all();
            drop(st);
            if !fresh_take {
                // 叫醒旧连接线程（epoch 已变，它们不再改会话状态）；不杀 ffmpeg、不截断缓存
                shutdown_clients(shared);
            }
            dbg_log(&format!(
                "conn peer={} take gen={} epoch={} from={} fresh={} replay={} produced={} finished={}",
                peer.ip(),
                g,
                e,
                resume_from,
                fresh_take,
                replay,
                produced,
                finished
            ));
            (g, e)
        } else {
            drop(st);
            begin_session(shared, false, true, &peer.ip().to_string())
        }
    };
    if sock.write_all(head.as_bytes()).is_err() {
        let mut st = shared.st.lock().unwrap();
        if st.gen == gen && st.epoch == epoch {
            st.has_client = false;
        }
        shared.cv.notify_all();
        dbg_log(&format!("conn peer={} header write failed", peer));
        return;
    }
    // 登记本连接：换会话 / 停止中继时 `shutdown_clients` 靠它把可能阻塞在写上的本线程叫醒
    if let Ok(c) = sock.try_clone() {
        shared.clients.lock().unwrap().push((peer, c));
    }
    let mut total_written: u64 = 0;
    let mut write_chunks: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // 从磁盘缓存读下一块（最多 READ_CHUNK 字节）：缓存按 `produced` 增长，按 `sent` 偏移顺序读出；
        // 电视暂停读 socket 时阻塞在写里，`sent` 不走，转码继续往前缓存（到提前缓存上限为止）。
        let (chunk, done) = {
            let mut st = shared.st.lock().unwrap();
            loop {
                if st.gen != gen || st.epoch != epoch {
                    dbg_log(&format!(
                        "conn peer={} superseded gen={}->{} epoch={}->{} written={} chunks={} after={}ms",
                        peer,
                        gen,
                        st.gen,
                        epoch,
                        st.epoch,
                        total_written,
                        write_chunks,
                        t_conn.elapsed().as_millis()
                    ));
                    return;
                }
                if st.sent < st.produced || st.finished || stop.load(Ordering::Relaxed) {
                    break;
                }
                let (g, _) = shared.cv.wait_timeout(st, Duration::from_millis(200)).unwrap();
                st = g;
            }
            if st.gen != gen || st.epoch != epoch {
                dbg_log(&format!(
                    "conn peer={} superseded gen={}->{} epoch={}->{} written={} chunks={} after={}ms",
                    peer,
                    gen,
                    st.gen,
                    epoch,
                    st.epoch,
                    total_written,
                    write_chunks,
                    t_conn.elapsed().as_millis()
                ));
                return;
            }
            if st.sent < st.produced {
                let len = (st.produced - st.sent).min(READ_CHUNK as u64) as usize;
                let off = st.sent;
                let mut v = vec![0u8; len];
                let ok = match st.file.seek(SeekFrom::Start(off)) {
                    Ok(_) => st.file.read_exact(&mut v).is_ok(),
                    Err(_) => false,
                };
                if ok {
                    (v, false)
                } else {
                    // 缓存文件读取异常（不应发生）：记为错误并收尾
                    if st.err.is_empty() {
                        st.err = "缓存读取失败".to_string();
                    }
                    st.finished = true;
                    shared.cv.notify_all();
                    (Vec::new(), true)
                }
            } else {
                (Vec::new(), st.finished && st.sent >= st.produced)
            }
        };
        if !chunk.is_empty() {
            if let Err(e) = sock.write_all(&chunk) {
                // 写失败：电视真断开（RST）、被新会话取代、或中继停止（shutdown 唤醒）。
                // 停止发送并把「已发送」记到实际写出之前，后续转码自然被背压刹住。
                let mut st = shared.st.lock().unwrap();
                let superseded = st.gen != gen || st.epoch != epoch;
                dbg_log(&format!(
                    "conn peer={} write_err={} written={} chunks={} after={}ms gen={} superseded={} stopped={}",
                    peer,
                    e,
                    total_written,
                    write_chunks,
                    t_conn.elapsed().as_millis(),
                    gen,
                    superseded,
                    stop.load(Ordering::Relaxed)
                ));
                if st.gen == gen && st.epoch == epoch {
                    st.has_client = false;
                    st.fresh = false;
                }
                drop(st);
                shared.cv.notify_all();
                return;
            }
            total_written += chunk.len() as u64;
            write_chunks += 1;
            let mut st = shared.st.lock().unwrap();
            if st.gen == gen && st.epoch == epoch {
                st.sent += chunk.len() as u64;
                // 更新电视已播估算位置（单调递增；电视暂停 / 断开时 sent 不再增长，估算随之停住）
                let est = estimate_served_ms(st.out_ms, st.produced, st.sent);
                if est > st.played_ms {
                    st.played_ms = est;
                }
            }
            shared.cv.notify_all();
        }
        if done {
            dbg_log(&format!(
                "conn peer={} stream_done written={} chunks={} after={}ms",
                peer,
                total_written,
                write_chunks,
                t_conn.elapsed().as_millis()
            ));
            break;
        }
    }
    dbg_log(&format!(
        "conn peer={} end written={} chunks={} after={}ms",
        peer,
        total_written,
        write_chunks,
        t_conn.elapsed().as_millis()
    ));
    let mut st = shared.st.lock().unwrap();
    if st.gen == gen && st.epoch == epoch {
        st.has_client = false;
        st.fresh = false; // 已服务过客户端，下次 GET 从头重开会话（或续供剩余缓存）
    }
    shared.cv.notify_all();
}

fn accept_loop(shared: Arc<Shared>, listener: TcpListener, stop: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((sock, peer)) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                // 在独立线程里处理（闭包捕获 Arc）
                let sh2 = shared.clone();
                let st2 = stop.clone();
                let _ = std::thread::Builder::new().name("relay-conn".into()).spawn(move || {
                    serve_client(&sh2, &st2, sock, peer);
                });
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(30)),
        }
    }
}

/// 本机转码中继句柄：Drop 时停止 ffmpeg 与 HTTP 服务。
pub struct Relay {
    url: String,
    port: u16,
    path: String,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
}

impl Relay {
    /// 启动中继（自动查找 ffmpeg）。`src` 为片源地址，`dev_addr` 为投屏设备的 "ip:port"。
    /// 提前缓存时长取默认值 30 分钟（v0.3.24）。
    pub fn start(src: &str, ua: &str, referer: &str, dev_addr: &str) -> Result<Relay, String> {
        Relay::start_from(src, ua, referer, dev_addr, 0)
    }

    /// 启动中继并从片源第 `start_ms` 毫秒处开始转（拖动进度条 / 快进 / 自动续播用）。
    pub fn start_from(src: &str, ua: &str, referer: &str, dev_addr: &str, start_ms: i64) -> Result<Relay, String> {
        Relay::start_prefetch(src, ua, referer, dev_addr, start_ms, PRECACHE_DEFAULT_MS)
    }

    /// 启动中继并指定提前缓存时长（毫秒，v0.3.24；0 = 关闭提前缓存，退回旧的字节背压）。
    /// 同时用于当前集投屏与「下一集提前转码」（预转码用同一个实现，切集时可直接接管）。
    pub fn start_prefetch(
        src: &str,
        ua: &str,
        referer: &str,
        dev_addr: &str,
        start_ms: i64,
        precache_ms: i64,
    ) -> Result<Relay, String> {
        let ffmpeg = find_ffmpeg().ok_or_else(|| {
            "未找到转码组件 ffmpeg.exe（仅开启「老设备兼容」投屏时需要）：请到设置页「可选组件」下载，或把它放到 rustbox.exe 同目录（bin\\ffmpeg.exe）/ 加入 PATH 后重试".to_string()
        })?;
        Relay::start_prefetch_with_ffmpeg(&ffmpeg, src, ua, referer, dev_addr, start_ms, precache_ms)
    }

    /// 指定 ffmpeg 路径启动中继（测试与自定义路径用）。
    pub fn start_with_ffmpeg(
        ffmpeg: &Path,
        src: &str,
        ua: &str,
        referer: &str,
        dev_addr: &str,
    ) -> Result<Relay, String> {
        Relay::start_prefetch_with_ffmpeg(ffmpeg, src, ua, referer, dev_addr, 0, PRECACHE_DEFAULT_MS)
    }

    /// 指定 ffmpeg 路径 + 起点偏移启动中继（测试用）。
    pub fn start_from_with_ffmpeg(
        ffmpeg: &Path,
        src: &str,
        ua: &str,
        referer: &str,
        dev_addr: &str,
        start_ms: i64,
    ) -> Result<Relay, String> {
        Relay::start_prefetch_with_ffmpeg(ffmpeg, src, ua, referer, dev_addr, start_ms, PRECACHE_DEFAULT_MS)
    }

    /// 指定 ffmpeg 路径 + 起点偏移 + 提前缓存时长启动中继（测试用）。
    pub fn start_prefetch_with_ffmpeg(
        ffmpeg: &Path,
        src: &str,
        ua: &str,
        referer: &str,
        dev_addr: &str,
        start_ms: i64,
        precache_ms: i64,
    ) -> Result<Relay, String> {
        if src.trim().is_empty() {
            return Err("片源地址为空".to_string());
        }
        if !ffmpeg.is_file() {
            return Err(format!("ffmpeg 不存在：{}", ffmpeg.display()));
        }
        let ip = pick_local_ip(dev_addr).ok_or_else(|| "找不到与电视互通的本机 IPv4 地址".to_string())?;
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| format!("本机端口监听失败：{}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = random_token();
        let path = format!("/cast/{}.ts", token);
        let url = format!("http://{}:{}{}", ip, port, path);
        // HLS 裁剪播放列表由本机提供给 ffmpeg（用 127.0.0.1：ffmpeg 就在本机，不走外部代理）
        let playlist_path = format!("/cast/{}.m3u8", token);
        let playlist_local = format!("http://127.0.0.1:{}{}", port, playlist_path);
        // 起转方案（v0.3.27）：HLS 自己取 m3u8 裁剪后从目标分片起播（快、起点准）；否则退回 ffmpeg 探测
        let req_start_ms = start_ms;
        let plan = match plan_hls(ffmpeg, src, ua, referer, start_ms, &playlist_local) {
            Some(p) => p,
            None => plan_by_probe(ffmpeg, src, ua, referer, start_ms)?,
        };
        let SourcePlan { mode, live, dur_ms, start_ms, ss_ms, fps, input, playlist_body } = plan;
        // 磁盘缓存文件（v0.3.24）：提前转出的 MPEG-TS 落盘，电视按偏移读取；Shared 释放时删除
        let cache_dir = std::env::temp_dir().join("rustbox-cast-cache");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join(format!("{}-{}.ts", std::process::id(), token));
        let cache_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&cache_path)
            .map_err(|e| format!("创建缓存文件失败：{}", e))?;
        let precache_ms = precache_ms.max(0);
        let shared = Arc::new(Shared {
            ffmpeg: ffmpeg.to_path_buf(),
            src: input,
            ua: ua.to_string(),
            referer: referer.to_string(),
            path: path.clone(),
            mode,
            fps: fps.clone(),
            live,
            dur_ms,
            start_ms,
            ss_ms,
            playlist_path: if playlist_body.is_some() { playlist_path } else { String::new() },
            playlist_body,
            precache_ms: AtomicI64::new(precache_ms),
            cache_path,
            st: Mutex::new(State {
                gen: 0,
                file: cache_file,
                produced: 0,
                sent: 0,
                has_client: false,
                had_client: false,
                fresh: false,
                finished: false,
                err: String::new(),
                out_ms: 0,
                dur_ms,
                live,
                peer: String::new(),
                last_log: String::new(),
                exit: None,
                waiting_ahead: false,
                played_ms: 0,
                epoch: 0,
            }),
            cv: Condvar::new(),
            child: Mutex::new(None),
            clients: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            started: Instant::now(),
        });
        let stop = Arc::new(AtomicBool::new(false));
        {
            let sh = shared.clone();
            let st = stop.clone();
            std::thread::Builder::new()
                .name("relay-http".into())
                .spawn(move || accept_loop(sh, listener, st))
                .map_err(|e| format!("启动中继线程失败：{}", e))?;
        }
        // 立刻起转（有提前缓存时继续往前转，电视的 GET 一到就能从缓存里取数据）
        begin_session(&shared, true, false, "");
        dbg_log(&format!(
            "relay_start url={} mode={:?} live={} dur_ms={} req_start_ms={} start_ms={} ss_ms={} fps={:?} precache_ms={} trimmed={}",
            url,
            mode,
            live,
            dur_ms,
            req_start_ms,
            start_ms,
            ss_ms,
            fps,
            precache_ms,
            shared.playlist_body.is_some()
        ));
        Ok(Relay { url, port, path, shared, stop })
    }

    /// 调整提前缓存时长（毫秒，v0.3.24）：设置页修改后对正在运行的中继 / 下一集预转码立即生效。
    pub fn set_precache_ms(&self, precache_ms: i64) {
        self.shared.precache_ms.store(precache_ms.max(0), Ordering::Relaxed);
        self.shared.cv.notify_all();
    }

    /// 当前提前缓存目标（毫秒）。
    pub fn precache_ms(&self) -> i64 {
        self.shared.precache_ms.load(Ordering::Relaxed)
    }

    /// 中继是否已被要求停止（被新的中继替换 / 断开投屏）。后台线程在预热后据此放弃下发播放。
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// 等预缓冲够一段（`min_bytes` 字节或 `min_out_ms` 毫秒媒体）再让电视来取流。
    /// 拖动 / 快进后 ffmpeg 需要重新定位并起转（实测 5–9 秒才有首字节），电视若过早连上却迟迟收不到数据
    /// 会主动断开（10053）；先预热再下发播放可避免。转码结束 / 出错 / 超时也会返回。
    pub fn wait_ready(&self, min_bytes: u64, min_out_ms: i64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.st.lock().unwrap();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            if st.finished || !st.err.is_empty() {
                return true;
            }
            if st.produced >= min_bytes || st.out_ms >= min_out_ms {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let wait = (deadline - now).min(Duration::from_millis(100));
            let (g, _) = self.shared.cv.wait_timeout(st, wait).unwrap();
            st = g;
        }
    }

    /// 投屏给电视的地址。
    pub fn url(&self) -> &str {
        &self.url
    }
    /// 本机监听端口（测试用）。
    pub fn port(&self) -> u16 {
        self.port
    }
    /// 请求路径（测试用）。
    pub fn path(&self) -> &str {
        &self.path
    }
    /// 当前状态快照。
    pub fn status(&self) -> Status {
        let st = self.shared.st.lock().unwrap();
        let pc = self.shared.precache_ms.load(Ordering::Relaxed);
        let cached_ms = if pc > 0 && !st.live {
            st.out_ms.max(0).saturating_sub(st.played_ms.max(0))
        } else {
            0
        };
        Status {
            url: self.url.clone(),
            mode: Some(self.shared.mode),
            out_ms: st.out_ms,
            dur_ms: if st.dur_ms > 0 { st.dur_ms } else { self.shared.dur_ms },
            produced: st.produced,
            sent: st.sent,
            client: st.has_client,
            had_client: st.had_client,
            start_ms: self.shared.start_ms,
            peer: st.peer.clone(),
            finished: st.finished,
            live: st.live,
            err: st.err.clone(),
            elapsed_ms: self.shared.started.elapsed().as_millis() as u64,
            precache_ms: pc,
            cached_ms,
            throttled: st.waiting_ahead,
            played_ms: st.played_ms,
        }
    }
    /// 停止服务并结束 ffmpeg。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // 也标记到共享状态：卡在背压等待里的 pump 线程据此退出，否则 Arc<Shared> 不释放、缓存文件删不掉（v0.3.47）
        self.shared.stopped.store(true, Ordering::Relaxed);
        shutdown_clients(&self.shared);
        kill_child(&self.shared);
        self.shared.cv.notify_all();
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

// ───────────────────────────── 测试 ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_probe_hls_is_transcoded_to_normalize_discontinuities() {
        // HLS 即使编码是 H.264 + AAC 也一律重编码：切片播放列表可能在中间插播广告
        // （分辨率 / 帧率 / 时间戳突变），直拷会让老电视在广告边界处卡死断流。
        let text = "Input #0, hls, from 'https://x/a.m3u8':\n  Duration: 00:45:12.34, start: 0.000000, bitrate: 2500 kb/s\n  Stream #0:0: Video: h264 (High), yuv420p, 1920x1080, 25 fps, 25 tbr\n  Stream #0:1: Audio: aac (LC), 44100 Hz, stereo\n";
        let (mode, live, dur) = parse_probe(text);
        assert_eq!(mode, Mode::Transcode);
        assert!(!live);
        assert_eq!(dur, (45 * 60 + 12) as i64 * 1000 + 340);
        // DASH 同理
        let dash = "Input #0, dash, from 'https://x/a.mpd':\n  Duration: 00:10:00.00\n  Stream #0:0: Video: h264\n  Stream #0:1: Audio: aac\n";
        assert_eq!(parse_probe(dash).0, Mode::Transcode);
        // 单一文件（mp4 / flv 等）且 H.264 + AAC：直拷（无中途参数跳变风险）
        let mp4 = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'D:/v/a.mp4':\n  Duration: 00:45:12.34, start: 0.000000, bitrate: 2500 kb/s\n  Stream #0:0: Video: h264 (High), yuv420p, 1920x1080, 25 fps\n  Stream #0:1: Audio: aac (LC), 44100 Hz, stereo\n";
        let (mode, live, _) = parse_probe(mp4);
        assert_eq!(mode, Mode::Copy);
        assert!(!live);
    }

    #[test]
    fn parse_probe_fps_extracts_video_rate() {
        let t = "  Stream #0:0: Video: h264 (High), yuv420p, 1920x800, 25 fps, 25 tbr, 90k tbn\n  Stream #0:1: Audio: aac, 44100 Hz\n";
        assert_eq!(parse_probe_fps(t).as_deref(), Some("25"));
        let t2 = "  Stream #0:0: Video: h264, yuv420p, 1920x1080, 23.98 fps, 23.98 tbr\n";
        assert_eq!(parse_probe_fps(t2).as_deref(), Some("23.98"));
        assert_eq!(parse_probe_fps("  Stream #0:0: Video: h264, 1920x1080\n"), None);
        assert_eq!(parse_probe_fps("  Stream #0:0: Video: h264, 0.01 fps\n"), None);
    }

    #[test]
    fn parse_probe_other_codecs_transcode() {
        // HEVC 视频 → 转码
        let hevc = "  Duration: 00:01:00.00, start: 0\n  Stream #0:0: Video: hevc (Main), yuv420p\n  Stream #0:1: Audio: aac (LC)\n";
        assert_eq!(parse_probe(hevc).0, Mode::Transcode);
        // H.264 + AC3 → 音频要转 AAC，整体转码
        let ac3 = "  Duration: 00:01:00.00\n  Stream #0:0: Video: h264\n  Stream #0:1: Audio: ac3\n";
        assert_eq!(parse_probe(ac3).0, Mode::Transcode);
        // H.264 + MP3 → 直拷
        let mp3 = "  Duration: 00:01:00.00\n  Stream #0:0: Video: h264\n  Stream #0:1: Audio: mp3\n";
        assert_eq!(parse_probe(mp3).0, Mode::Copy);
        // 无音频的 H.264 流 → 直拷
        let silent = "  Duration: 00:01:00.00\n  Stream #0:0: Video: h264\n";
        assert_eq!(parse_probe(silent).0, Mode::Copy);
    }

    #[test]
    fn parse_probe_live_without_duration() {
        let live = "Input #0, hls, from 'http://x/live.m3u8':\n  Duration: N/A, start: 0.000000\n  Stream #0:0: Video: h264\n  Stream #0:1: Audio: aac\n";
        let (mode, is_live, dur) = parse_probe(live);
        assert_eq!(mode, Mode::Transcode);
        assert!(is_live);
        assert_eq!(dur, 0);
    }

    #[test]
    fn ffmpeg_args_put_input_options_before_i() {
        let a = build_ffmpeg_args(Mode::Copy, "https://x/a.m3u8", "UA/1", "https://ref/", 0, None);
        let i = a.iter().position(|s| s == "-i").unwrap();
        let ua = a.iter().position(|s| s == "-user_agent").unwrap();
        let rf = a.iter().position(|s| s == "-referer").unwrap();
        assert!(ua < i && rf < i, "输入选项必须在 -i 之前");
        assert_eq!(a[i + 1], "https://x/a.m3u8");
        assert!(a.windows(2).any(|w| w == ["-f", "mpegts"]));
        assert_eq!(a.last().map(String::as_str), Some("pipe:1"));
        assert!(a.windows(2).any(|w| w == ["-c", "copy"]));
        assert!(a.windows(2).any(|w| w == ["-flush_packets", "1"]));
        // 本地文件不加 http 专用选项；转码带恒定帧率与音频时间戳归一
        let b = build_ffmpeg_args(Mode::Transcode, "C:/x/a.m3u8", "UA/1", "https://ref/", 0, Some("25"));
        assert!(!b.iter().any(|s| s == "-user_agent" || s == "-rw_timeout"));
        assert!(b.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(b.windows(2).any(|w| w == ["-vf", "fps=25"]), "转码应按片源帧率归一：{:?}", b);
        assert!(b.windows(2).any(|w| w == ["-af", "asetpts=N/SR/TB"]));
        // 直拷不带滤镜；未知帧率时不加强制帧率
        assert!(!a.iter().any(|s| s == "-vf" || s == "-af"));
        let c0 = build_ffmpeg_args(Mode::Transcode, "C:/x/a.mp4", "", "", 0, None);
        assert!(!c0.iter().any(|s| s == "-vf"));
        // 带起点偏移：-ss 必须在 -i 之前（输入跳转），起点为 0 时不加 -ss
        assert!(!a.iter().any(|s| s == "-ss"));
        let c = build_ffmpeg_args(Mode::Copy, "https://x/a.m3u8", "", "", 12_500, None);
        let ci = c.iter().position(|s| s == "-i").unwrap();
        let ss = c.iter().position(|s| s == "-ss").expect("应带 -ss");
        assert!(ss < ci, "-ss 必须在 -i 之前");
        assert_eq!(c[ss + 1], "12.500");
    }

    #[test]
    fn progress_line_parsing() {
        assert_eq!(parse_progress_line("out_time_us=12500000"), Some(12500));
        assert_eq!(parse_progress_line("out_time_ms=2000000\n"), Some(2000));
        assert_eq!(parse_progress_line("out_time_us=N/A"), None);
        assert_eq!(parse_progress_line("progress=continue"), None);
    }

    #[test]
    fn request_line_parsing() {
        assert_eq!(
            parse_request_line("GET /cast/abc.ts?x=1 HTTP/1.1\r\nHost: 1.2.3.4\r\n\r\n"),
            Some(("GET".to_string(), "/cast/abc.ts".to_string()))
        );
        assert_eq!(
            parse_request_line("head /cast/abc.ts HTTP/1.0\r\n"),
            Some(("HEAD".to_string(), "/cast/abc.ts".to_string()))
        );
        assert_eq!(parse_request_line(""), None);
    }

    #[test]
    fn local_ip_prefers_same_subnet() {
        let ips = [Ipv4Addr::new(172, 16, 234, 21), Ipv4Addr::new(192, 168, 3, 24), Ipv4Addr::new(10, 0, 0, 2)];
        let dev = Some(Ipv4Addr::new(192, 168, 3, 23));
        assert_eq!(choose_local_ip(&ips, dev, Some(Ipv4Addr::new(172, 16, 234, 21))), Some(Ipv4Addr::new(192, 168, 3, 24)));
        // 没有同网段时用路由出口
        let dev2 = Some(Ipv4Addr::new(192, 168, 9, 7));
        assert_eq!(choose_local_ip(&ips, dev2, Some(Ipv4Addr::new(10, 0, 0, 2))), Some(Ipv4Addr::new(10, 0, 0, 2)));
        // 都没有时退回第一个非回环地址
        assert_eq!(choose_local_ip(&ips, None, None), Some(Ipv4Addr::new(172, 16, 234, 21)));
        assert_eq!(choose_local_ip(&[], dev, None), None);
    }

    #[test]
    fn same_subnet24_checks_first_three_octets() {
        assert!(same_subnet24(Ipv4Addr::new(192, 168, 3, 24), Ipv4Addr::new(192, 168, 3, 23)));
        assert!(!same_subnet24(Ipv4Addr::new(192, 168, 4, 24), Ipv4Addr::new(192, 168, 3, 23)));
    }

    /// 回归：非阻塞监听套接字 accept 出来的连接在 Windows 上会继承非阻塞模式，
    /// prepare_conn 必须把它切回阻塞；否则写入缓冲区满时 write_all 会立刻报
    /// WouldBlock(10035) 断流（真实电视表现为「一连上就断、反复重连」）。
    /// 判定方法：阻塞连接上 read 会等满读超时才返回；非阻塞连接会立即返回 WouldBlock。
    #[test]
    fn nonblocking_listener_conn_is_blocking() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let cli = std::thread::spawn(move || {
            let _c = TcpStream::connect(addr).unwrap();
            std::thread::sleep(Duration::from_millis(1200));
        });
        let mut sock = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("accept 失败: {}", e),
            }
        };
        prepare_conn(&sock);
        assert!(
            sock.write_timeout().unwrap().is_none(),
            "写不应设超时：电视缓冲满时暂停读 socket 并非断线，写超时会误判断开（10060）并每隔 20 秒重连一次"
        );
        sock.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let t0 = std::time::Instant::now();
        let mut b = [0u8; 16];
        let r = sock.read(&mut b);
        let elapsed = t0.elapsed();
        assert!(r.is_err(), "对端未发数据时 read 应超时，实际 {:?}", r);
        assert!(
            elapsed.as_millis() >= 250,
            "连接应为阻塞模式：read 应等满 300ms 超时，实际 {:?} 立即返回说明仍是非阻塞",
            elapsed
        );
        drop(sock);
        cli.join().unwrap();
    }

    /// 真实 ffmpeg 流式集成测试：生成一段 12 秒 H.264/AAC 的本地 HLS，用中继转成 MPEG-TS，
    /// 通过 HTTP GET 边转边读，检查：TS 同步字节、分多次到达、状态推进、结束后 finished。
    /// 本机没有 `bin/ffmpeg.exe` 时自动跳过。
    #[test]
    fn relay_streams_progressively_with_real_ffmpeg() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "12", "-c:v", "libx264", "-preset", "ultrafast", "-g", "50", "-c:a", "aac", "-b:a", "64k"])
            .args(["-f", "hls", "-hls_time", "2", "-hls_list_size", "0"])
            .arg("-hls_segment_filename")
            .arg(dir.join("seg%d.ts"))
            .arg(dir.join("index.m3u8"))
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 HLS 失败");
        let m3u8 = dir.join("index.m3u8");
        let relay = Relay::start_with_ffmpeg(&ff, m3u8.to_str().unwrap(), "", "", "192.168.3.23:9197").unwrap();
        assert!(relay.url().starts_with("http://"));
        assert!(relay.url().ends_with(".ts"));
        let st0 = relay.status();
        assert_eq!(st0.mode, Some(Mode::Transcode), "HLS 分段流应重编码归一（防插播广告等中途参数跳变）");
        assert!(!st0.live);
        assert!(st0.dur_ms > 9000 && st0.dur_ms < 15000, "时长解析应约为 12s，实际 {}", st0.dur_ms);

        let mut sock = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", relay.path()).unwrap();
        let mut all: Vec<u8> = Vec::new();
        let mut reads = 0usize;
        let mut buf = [0u8; 16 * 1024];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    all.extend_from_slice(&buf[..n]);
                    reads += 1;
                    if all.len() > 8_000_000 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        let head = String::from_utf8_lossy(&all[..sep]).to_string();
        assert!(head.starts_with("HTTP/1.1 200"), "head={}", head);
        assert!(head.to_ascii_lowercase().contains("content-type: video/mp2t"));
        let body = &all[sep + 4..];
        assert!(body.len() > 100_000, "应收到完整 TS（实际 {} 字节）", body.len());
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        // 抽查 TS 包同步字节（188 字节一包）
        let mut ok = 0;
        let mut total = 0;
        for i in (0..body.len().saturating_sub(188)).step_by(188) {
            total += 1;
            if body[i] == 0x47 {
                ok += 1;
            }
        }
        assert!(total > 100 && ok * 100 / total.max(1) >= 99, "TS 包同步率 {}/{}", ok, total);
        assert!(reads >= 5, "应分多块到达（边转边播），实际 {} 次读取", reads);
        let st = relay.status();
        assert!(st.finished, "读完后转码应已结束");
        assert!(st.out_ms > 8000, "进度应推进到接近片尾，实际 {}ms", st.out_ms);
        assert!(st.sent > 100_000);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真实 ffmpeg 转码集成测试：源文件是 MPEG-4 Part 2 视频（老电视不认），
    /// 中继应自动选择转码模式（libx264 + aac）输出 MPEG-TS，边转边读直至结束。
    #[test]
    fn relay_transcodes_incompatible_source_with_real_ffmpeg() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_tc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "6", "-c:v", "mpeg4", "-q:v", "5", "-c:a", "aac", "-b:a", "64k"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 MP4 失败");
        let relay =
            Relay::start_with_ffmpeg(&ff, src.to_str().unwrap(), "", "", "192.168.3.23:9197").unwrap();
        let st0 = relay.status();
        assert_eq!(st0.mode, Some(Mode::Transcode), "MPEG-4 视频应触发转码");
        assert!(!st0.live);
        assert!(st0.dur_ms > 4000 && st0.dur_ms < 9000, "时长应约 6s，实际 {}", st0.dur_ms);

        let mut sock = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", relay.path()).unwrap();
        let mut all: Vec<u8> = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        let body = &all[sep + 4..];
        assert!(body.len() > 50_000, "转码输出过小（实际 {} 字节）", body.len());
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        let mut ok = 0;
        let mut total = 0;
        for i in (0..body.len().saturating_sub(188)).step_by(188) {
            total += 1;
            if body[i] == 0x47 {
                ok += 1;
            }
        }
        assert!(total > 100 && ok * 100 / total.max(1) >= 99, "TS 包同步率 {}/{}", ok, total);
        let st = relay.status();
        assert!(st.finished, "读完后转码应已结束");
        assert!(st.err.is_empty(), "不应有错误：{}", st.err);
        assert!(st.out_ms > 4000, "进度应接近片尾，实际 {}ms", st.out_ms);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真实 ffmpeg 起点跳转集成测试（拖动进度条 / 快进）：`start_from` 从片源 6 秒处开始转，
    /// 应只输出剩余约 6 秒的 TS，`start_ms` 记录起点、`out_ms` 只算本段时长。
    #[test]
    fn relay_starts_from_offset_with_real_ffmpeg() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_ss_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "12", "-c:v", "libx264", "-preset", "ultrafast", "-g", "50", "-c:a", "aac", "-b:a", "64k"])
            .args(["-f", "hls", "-hls_time", "2", "-hls_list_size", "0"])
            .arg("-hls_segment_filename")
            .arg(dir.join("seg%d.ts"))
            .arg(dir.join("index.m3u8"))
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 HLS 失败");
        let m3u8 = dir.join("index.m3u8");
        let relay = Relay::start_from_with_ffmpeg(
            &ff,
            m3u8.to_str().unwrap(),
            "",
            "",
            "192.168.3.23:9197",
            6000,
        )
        .unwrap();
        let st0 = relay.status();
        assert_eq!(st0.mode, Some(Mode::Transcode), "本地 HLS 同样走重编码归一");
        assert_eq!(st0.start_ms, 6000, "应记录起点偏移");
        assert!(st0.dur_ms > 9000 && st0.dur_ms < 15000, "总时长仍是片源全长，实际 {}", st0.dur_ms);

        let mut sock = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", relay.path()).unwrap();
        let mut all: Vec<u8> = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        let body = &all[sep + 4..];
        assert!(body.len() > 30_000, "从 6 秒处起应有约 6 秒的 TS（实际 {} 字节）", body.len());
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        let st = relay.status();
        assert!(st.finished, "读完后转码应已结束");
        assert!(st.err.is_empty(), "不应有错误：{}", st.err);
        assert_eq!(st.start_ms, 6000);
        assert!(
            st.out_ms > 2500 && st.out_ms < 8000,
            "本段只应转出约 6 秒（out_ms 从 0 重新计时），实际 {}ms",
            st.out_ms
        );
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn precache_backpressure_stops_at_limit_and_live_keeps_byte_cap() {
        // 点播 + 提前缓存：已转出 20s、电视已播 5s、上限 10s → 领先 15s ≥ 10s 要等；
        // 电视暂停（sent 不增长 → 已播估算仍 5s）同样停住；电视看到 12s → 领先 8s < 10s 继续转
        assert!(should_throttle(false, 10_000, 20_000, 5_000, 2_000_000, 500_000, true));
        assert!(!should_throttle(false, 10_000, 20_000, 12_000, 2_000_000, 1_200_000, true));
        // 无客户端（电视未连 / 断开）：已播估算为 0，转码一直推进到「提前缓存时长」为止
        assert!(!should_throttle(false, 10_000, 9_000, 0, 900_000, 0, false));
        assert!(should_throttle(false, 10_000, 10_000, 0, 1_000_000, 0, false));
        // 体积上限防呆（高码率片源）：领先字节到 CACHE_MAX_BYTES 也停
        assert!(should_throttle(false, 3_600_000, 1_000, 0, CACHE_MAX_BYTES, 0, false));
        // 关闭提前缓存（0）/ 直播：沿用旧字节背压（无客户端 2MB、有客户端 8MB）
        assert!(!should_throttle(false, 0, 100_000, 100_000, PREBUF_MAX as u64 - 1, 0, false));
        assert!(should_throttle(false, 0, 100_000, 100_000, PREBUF_MAX as u64, 0, false));
        assert!(!should_throttle(true, 10_000, 0, 0, PREBUF_MAX as u64 - 1, 0, false));
        assert!(should_throttle(true, 10_000, 0, 0, AHEAD_MAX as u64, 0, true));
        assert!(!should_throttle(false, 0, 100_000, 0, AHEAD_MAX as u64 - 1, 0, true));
        // served 估算：按已发送字节比例；sent=0 / produced=0 为 0；不超过 out_ms
        assert_eq!(estimate_served_ms(10_000, 1_000, 0), 0);
        assert_eq!(estimate_served_ms(10_000, 0, 0), 0);
        assert_eq!(estimate_served_ms(10_000, 1_000, 500), 5_000);
        assert_eq!(estimate_served_ms(10_000, 1_000, 1_000), 10_000);
        assert_eq!(estimate_served_ms(10_000, 1_000, 2_000), 10_000);
        assert_eq!(estimate_served_ms(0, 1_000, 500), 0);
    }

    /// 真实 ffmpeg 提前缓存集成测试（v0.3.24）：提前缓存上限 4 秒、电视还没连上时，
    /// 转码应持续推进到上限后自动刹住（`throttled`、`produced` 不再增长），
    /// 电视连上后从磁盘缓存按偏移读完整个 TS（`out_ms` 继续推进到片尾、`finished`）。
    #[test]
    fn relay_precache_throttles_until_client_reads_then_finishes() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_pc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=size=640x480:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "30", "-c:v", "mpeg4", "-q:v", "4", "-c:a", "aac", "-b:a", "64k"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 MP4 失败");
        // 4 秒提前缓存：远小于片源 30 秒，转一小段后必须因达到上限而停读
        let relay = Relay::start_prefetch_with_ffmpeg(
            &ff,
            src.to_str().unwrap(),
            "",
            "",
            "192.168.3.23:9197",
            0,
            4_000,
        )
        .unwrap();
        let st0 = relay.status();
        assert_eq!(st0.mode, Some(Mode::Transcode), "MPEG-4 Part 2 视频应走重编码（也保证转码有足够耗时触发背压观察）");
        assert_eq!(st0.precache_ms, 4_000);
        assert!(!st0.live);
        assert!(st0.dur_ms > 25_000 && st0.dur_ms < 35_000, "时长应约 30s，实际 {}", st0.dur_ms);

        // 等它达到提前缓存上限（throttled）或结束（机器太快时只可能是前者：30s 片源 4s 上限）
        let mut throttled = false;
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            let st = relay.status();
            if st.throttled {
                throttled = true;
                break;
            }
            if st.finished {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        let st1 = relay.status();
        assert!(throttled, "应因达到提前缓存上限而暂停读片源（out_ms={} produced={}）", st1.out_ms, st1.produced);
        assert!(!st1.finished, "4 秒上限下不应把 30 秒片源一次转完");
        assert!(st1.out_ms >= 4_000, "至少应已提前转出 4 秒，实际 {}", st1.out_ms);
        assert!(st1.out_ms < 25_000, "应在远未到片尾时刹住，实际 {}", st1.out_ms);
        assert!(st1.cached_ms >= 4_000, "已提前缓存时长应≥上限，实际 {}", st1.cached_ms);
        assert!(st1.produced > 0 && st1.client == false);
        // 没有电视取流：停住后缓存文件不再增长，也不继续消耗 CPU
        std::thread::sleep(Duration::from_millis(700));
        let st2 = relay.status();
        assert_eq!(st2.produced, st1.produced, "达到上限后不应继续转出数据");
        assert!(!st2.finished);
        assert!(st2.err.is_empty(), "不应有错误：{}", st2.err);

        // 电视连上：从缓存偏移 0 开始顺序读完整个 TS，期间转码恢复并跑到片尾
        let mut sock = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", relay.path()).unwrap();
        let mut all: Vec<u8> = Vec::new();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        let body = &all[sep + 4..];
        assert!(body.len() > 200_000, "应收到完整 TS（实际 {} 字节）", body.len());
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        let mut ok = 0;
        let mut total = 0;
        for i in (0..body.len().saturating_sub(188)).step_by(188) {
            total += 1;
            if body[i] == 0x47 {
                ok += 1;
            }
        }
        assert!(total > 100 && ok * 100 / total.max(1) >= 99, "TS 包同步率 {}/{}", ok, total);
        let st = relay.status();
        assert!(st.finished, "读完后转码应已结束");
        assert!(st.err.is_empty(), "不应有错误：{}", st.err);
        assert!(st.out_ms > 22_000, "恢复后应转到接近片尾，实际 {}ms", st.out_ms);
        assert!(st.sent > 200_000);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ───────────── v0.3.27：HLS 播放列表快速探测 / 裁剪 ─────────────

    #[test]
    fn hls_master_picks_first_variant_and_resolves_relative_url() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=800000,RESOLUTION=1920x800\n3000k/hls/mixed.m3u8\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=1600000,RESOLUTION=1920x1080\nhi.m3u8\n";
        let v = pick_master_variant(master, "https://cdn.example/20261225/abc/index.m3u8").unwrap();
        assert_eq!(v, "https://cdn.example/20261225/abc/3000k/hls/mixed.m3u8");
        // 非 master 列表 → None
        assert_eq!(pick_master_variant("#EXTM3U\n#EXTINF:4.0,\na.ts\n", "https://x/y.m3u8"), None);
        // 绝对地址原样保留
        assert_eq!(resolve_url("https://x/a/b.m3u8", "https://y/c.ts"), "https://y/c.ts");
    }

    #[test]
    fn hls_parse_live_and_vod_flags() {
        let live = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:120\n#EXTINF:4.0,\nseg120.ts\n#EXTINF:4.0,\nseg121.ts\n";
        let pl = parse_hls_media(live, "https://x/live/index.m3u8").unwrap();
        assert!(!pl.is_vod(), "没有 ENDLIST 也没有 VOD 类型 → 直播");
        assert_eq!(pl.segments.len(), 2);
        assert_eq!(pl.media_sequence, 120);
        assert_eq!(pl.segments[0].url, "https://x/live/seg120.ts");
        assert_eq!(pl.segments[1].start_ms, 4000);
        // 声明 VOD 但没有 ENDLIST：仍按点播处理（裁剪时会补上 ENDLIST）
        let vod2 = "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:4.0,\na.ts\n";
        assert!(parse_hls_media(vod2, "https://x/v.m3u8").unwrap().is_vod());
        // 没有分片：无效
        assert!(parse_hls_media("#EXTM3U\n#EXT-X-ENDLIST\n", "https://x/e.m3u8").is_none());
    }

    #[test]
    fn hls_trim_playlist_starts_at_target_segment_keeps_discontinuity_and_absolutizes() {
        // 与真实片源（46:10 / 692 分片 / 5 处不连续点）同构的小列表：每片 4s，不连续点在 0 与 3
        let text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-TARGETDURATION:4\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000000,\nseg0.ts\n#EXTINF:4.000000,\nseg1.ts\n#EXTINF:4.000000,\nseg2.ts\n#EXT-X-DISCONTINUITY\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:4.000000,\nseg3.ts\n#EXTINF:4.000000,\nseg4.ts\n#EXTINF:4.000000,\nseg5.ts\n#EXT-X-ENDLIST\n");
        let pl = parse_hls_media(&text, "https://cdn.example/v/3000k/hls/mixed.m3u8").unwrap();
        assert_eq!(pl.segments.len(), 6);
        assert_eq!(pl.total_ms, 24_000);
        assert!(pl.segments[0].discontinuity && !pl.segments[1].discontinuity && pl.segments[3].discontinuity);
        assert_eq!(pl.segments[3].url, "https://cdn.example/v/3000k/hls/seg3.ts");
        // 起点 → 分片序号：分片起点 ≤ 目标位置 的最后一个分片
        assert_eq!(hls_start_index(&pl, 0), 0);
        assert_eq!(hls_start_index(&pl, 3_999), 0);
        assert_eq!(hls_start_index(&pl, 4_000), 1);
        assert_eq!(hls_start_index(&pl, 9_000), 2);
        assert_eq!(hls_start_index(&pl, 12_000), 3);
        assert_eq!(hls_start_index(&pl, 999_999), 5);
        // 从第 3 个分片（12000ms）开始裁剪
        let (body, start) = trim_hls_playlist(&pl, 3);
        assert_eq!(start, 12_000, "实际起点应为该分片起点");
        assert!(body.starts_with("#EXTM3U\n"));
        assert!(body.contains("#EXT-X-MEDIA-SEQUENCE:3\n"));
        assert!(body.contains("#EXT-X-PLAYLIST-TYPE:VOD\n"));
        assert!(body.contains("#EXT-X-ENDLIST\n"));
        assert!(!body.contains("seg0.ts") && !body.contains("seg1.ts") && !body.contains("seg2.ts"), "起始分片之前的不能出现在裁剪列表里：{}", body);
        assert!(body.contains("#EXT-X-DISCONTINUITY\n"), "起始分片前的不连续点标签要保留");
        assert!(body.contains("https://cdn.example/v/3000k/hls/seg3.ts\n"));
        assert!(body.contains("https://cdn.example/v/3000k/hls/seg5.ts\n"));
        // 密钥地址补全为绝对地址
        assert!(body.contains("URI=\"https://cdn.example/v/3000k/hls/key.bin\""), "{}", body);
        // 起始分片之后的顺序：3,4,5
        let i3 = body.find("seg3.ts").unwrap();
        let i4 = body.find("seg4.ts").unwrap();
        let i5 = body.find("seg5.ts").unwrap();
        assert!(i3 < i4 && i4 < i5);
        // 从头裁剪 = 全部分片
        let (all, s0) = trim_hls_playlist(&pl, 0);
        assert_eq!(s0, 0);
        assert_eq!(all.matches(".ts\n").count(), 6);
    }

    #[test]
    fn hls_trim_carries_key_and_map_state_across_start_index() {
        // 密钥在列表中间出现（起点在其后）：裁剪列表头部必须带上生效中的 KEY / MAP
        let text = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:10\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\na0.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k0.bin\"\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\na1.ts\n#EXTINF:4.0,\na2.ts\n#EXTINF:4.0,\na3.ts\n#EXT-X-ENDLIST\n";
        let pl = parse_hls_media(text, "https://cdn.example/a/list.m3u8").unwrap();
        let (body, start) = trim_hls_playlist(&pl, 2);
        assert_eq!(start, 8000);
        assert!(body.contains("#EXT-X-MEDIA-SEQUENCE:12\n"));
        assert!(body.contains("#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.example/a/k0.bin\"\n"), "{}", body);
        assert!(body.contains("#EXT-X-MAP:URI=\"https://cdn.example/a/init.mp4\"\n"), "{}", body);
        assert!(!body.contains("a0.ts") && !body.contains("a1.ts"), "{}", body);
        assert!(body.contains("https://cdn.example/a/a2.ts\n") && body.contains("https://cdn.example/a/a3.ts\n"));
        // KEY / MAP 应在第一个分片之前
        let ik = body.find("#EXT-X-KEY").unwrap();
        let i2 = body.find("a2.ts").unwrap();
        assert!(ik < i2);
    }

    #[test]
    fn clamp_start_keeps_start_when_duration_unknown_or_probe_timed_out() {
        // 直播：忽略起点
        assert_eq!(clamp_start(true, 0, 30_000), 0);
        assert_eq!(clamp_start(true, 100_000, 30_000), 0);
        // 点播已知时长：夹在 [0, 时长-1s]
        assert_eq!(clamp_start(false, 46_000, 1_800_000), 45_000);
        assert_eq!(clamp_start(false, 46_000, -5), 0);
        assert_eq!(clamp_start(false, 46_000, 45_500), 45_000);
        assert_eq!(clamp_start(false, 46_000, 20_000), 20_000);
        // 时长未知（探测超时 / 失败）：保留起点——不能因为不知道时长就从头开始
        assert_eq!(clamp_start(false, 0, 1_800_000), 1_800_000);
        assert_eq!(clamp_start(false, 0, 0), 0);
    }

    /// 测试用的极简 HTTP 文件服务器：记录每个请求（路径 + 头部原文），从 `dir` 提供文件。
    /// 返回 (监听地址, 请求日志)。`stop` 置 true 后线程退出。
    fn spawn_test_file_server(dir: PathBuf, stop: Arc<AtomicBool>) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        s.set_nonblocking(false).ok();
                        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            match s.read(&mut tmp) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 8192 {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let req = String::from_utf8_lossy(&buf).to_string();
                        let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
                        let path_only = path.split('?').next().unwrap_or("/").to_string();
                        log2.lock().unwrap().push(format!("{} || {}", path_only, req.replace("\r\n", " | ")));
                        let rel = path_only.trim_start_matches('/');
                        let file = dir.join(rel);
                        if let Ok(data) = std::fs::read(&file) {
                            let ct = if rel.ends_with(".m3u8") { "application/vnd.apple.mpegurl" } else { "video/mp2t" };
                            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", ct, data.len());
                            let _ = s.write_all(head.as_bytes());
                            let _ = s.write_all(&data);
                        } else {
                            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        (port, log)
    }

    /// 真实 ffmpeg 集成测试（v0.3.27）：HTTP 上的 HLS 片源 + 从 10 秒处（第 5 个 2 秒分片）起转。
    /// 走 HLS 快速路径：自己取 m3u8 并裁剪出「从第 5 个分片开始」的列表给 ffmpeg——
    /// 断言只请求目标分片及之后（不再先抓开头分片）、起点对齐到分片起点、UA/Referer 透传到分片请求、
    /// 输出是正常 TS。
    #[test]
    fn relay_hls_fast_path_requests_target_segment_first_with_real_ffmpeg() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_hls_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "20", "-c:v", "libx264", "-preset", "ultrafast", "-g", "50", "-c:a", "aac", "-b:a", "64k"])
            .args(["-f", "hls", "-hls_time", "2", "-hls_list_size", "0"])
            .arg("-hls_segment_filename")
            .arg(dir.join("seg%d.ts"))
            .arg(dir.join("index.m3u8"))
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 HLS 失败");
        let stop = Arc::new(AtomicBool::new(false));
        let (port, log) = spawn_test_file_server(dir.clone(), stop.clone());
        let src = format!("http://127.0.0.1:{}/index.m3u8", port);
        let relay = Relay::start_from_with_ffmpeg(&ff, &src, "TestUA/1", "https://ref.example/", "192.168.3.23:9197", 10_000)
            .unwrap();
        let st = relay.status();
        assert_eq!(st.mode, Some(Mode::Transcode), "HLS 一律转码");
        assert!(!st.live);
        assert_eq!(st.start_ms, 10_000, "起点应对齐到第 5 个分片起点（2s 分片）");
        assert!(st.dur_ms > 15_000 && st.dur_ms < 25_000, "时长应为整条片源（约 20s），实际 {}", st.dur_ms);

        // 等转码产出媒体（最多 15 秒）
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            let s = relay.status();
            if s.out_ms >= 2_000 || s.finished || !s.err.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let s = relay.status();
        assert!(s.err.is_empty(), "不应出错：{}", s.err);
        assert!(!s.finished, "从 10s 起还剩约 10s，不应已结束");
        assert!(s.out_ms >= 2_000, "应已转出至少 2 秒媒体，实际 {}ms", s.out_ms);

        let logs = log.lock().unwrap().clone();
        let playlist_reqs: Vec<&String> = logs.iter().filter(|l| l.starts_with("/index.m3u8 ||")).collect();
        assert!(!playlist_reqs.is_empty(), "快速路径应自己取播放列表：{:?}", logs);
        let pl_low = playlist_reqs[0].to_ascii_lowercase();
        assert!(pl_low.contains("user-agent: testua/1"), "取播放列表也应带 UA：{}", playlist_reqs[0]);
        assert!(pl_low.contains("referer: https://ref.example/"), "取播放列表也应带 Referer：{}", playlist_reqs[0]);

        let ts_reqs: Vec<String> = logs
            .iter()
            .filter_map(|l| l.strip_prefix('/').and_then(|r| r.split(" ||").next()).map(|p| p.to_string()))
            .filter(|p| p.ends_with(".ts"))
            .collect();
        assert!(!ts_reqs.is_empty(), "ffmpeg 应已开始抓分片：{:?}", logs);
        for early in ["seg0.ts", "seg1.ts", "seg2.ts", "seg3.ts", "seg4.ts"] {
            assert!(
                !ts_reqs.iter().any(|p| p == early),
                "不应先抓开头分片再跳转（{} 被请求了）：{:?}",
                early,
                ts_reqs
            );
        }
        assert_eq!(ts_reqs[0], "seg5.ts", "第一个应直接抓目标分片 seg5：{:?}", ts_reqs);
        let seg_line = logs.iter().find(|l| l.starts_with("/seg5.ts ||")).unwrap();
        let seg_low = seg_line.to_ascii_lowercase();
        assert!(seg_low.contains("user-agent: testua/1"), "分片请求应带 UA：{}", seg_line);
        assert!(seg_low.contains("referer: https://ref.example/"), "分片请求应带 Referer：{}", seg_line);

        // 电视取流：应是正常 TS
        let mut sock = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", relay.path()).unwrap();
        let mut all: Vec<u8> = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        while all.len() < 60_000 {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        let body = &all[sep + 4..];
        assert!(body.len() > 30_000, "应收到 TS 数据（实际 {} 字节）", body.len());
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        relay.stop();
        stop.store(true, Ordering::Relaxed);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真实 ffmpeg 集成测试（v0.3.27）：HLS 点播列表中间有 `#EXT-X-DISCONTINUITY`（插播 / 拼接点，
    /// 帧率可能突变）且从头起播时，快速路径应探测片源帧率并交给 `-vf fps=<帧率>` 归一。
    #[test]
    fn relay_hls_with_discontinuity_ahead_detects_fps_for_normalization() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_fps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 正片 25fps + 插播 30fps
        for (name, size, rate) in [("part0.ts", "320x240", "25"), ("part1.ts", "640x360", "30")] {
            let status = hidden_cmd(&ff)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(["-f", "lavfi", "-i", &format!("testsrc=size={}:rate={}", size, rate)])
                .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
                .args(["-t", "4", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-b:a", "64k"])
                .args(["-f", "mpegts"])
                .arg(dir.join(name))
                .status()
                .unwrap();
            assert!(status.success(), "生成测试分片失败");
        }
        std::fs::write(
            dir.join("index.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-TARGETDURATION:5\n#EXTINF:4.000000,\npart0.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000000,\npart1.ts\n#EXT-X-ENDLIST\n",
        )
        .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (port, _log) = spawn_test_file_server(dir.clone(), stop.clone());
        let src = format!("http://127.0.0.1:{}/index.m3u8", port);
        let relay = Relay::start_with_ffmpeg(&ff, &src, "", "", "192.168.3.23:9197").unwrap();
        let st = relay.status();
        assert!(!st.live && st.mode == Some(Mode::Transcode));
        assert_eq!(st.start_ms, 0);
        assert_eq!(
            relay.shared.fps.as_deref(),
            Some("25"),
            "后面有不连续点时应探测并归一帧率为正片帧率"
        );
        // 等转码启动并产出，确认带 fps 滤镜也能正常出流
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            let s = relay.status();
            if s.out_ms >= 1_000 || s.finished || !s.err.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let s = relay.status();
        assert!(s.err.is_empty(), "err={}", s.err);
        assert!(s.out_ms > 0 || s.finished, "应已开始转出");
        relay.stop();
        stop.store(true, Ordering::Relaxed);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// 真实 ffmpeg 集成测试（v0.3.29）：同一 HLS 片源第二次起转（模拟拖动进度条换位置）
    /// 复用缓存的点播分片表——不再请求 m3u8（省 1~3 秒），而是直接按新位置裁剪并抓分片。
    #[test]
    fn relay_hls_playlist_cache_reused_on_second_seek_with_real_ffmpeg() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_hls_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "12", "-c:v", "libx264", "-preset", "ultrafast", "-g", "50", "-c:a", "aac", "-b:a", "64k"])
            .args(["-f", "hls", "-hls_time", "2", "-hls_list_size", "0"])
            .arg("-hls_segment_filename")
            .arg(dir.join("seg%d.ts"))
            .arg(dir.join("index.m3u8"))
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 HLS 失败");
        let stop = Arc::new(AtomicBool::new(false));
        let (port, log) = spawn_test_file_server(dir.clone(), stop.clone());
        let src = format!("http://127.0.0.1:{}/index.m3u8", port);
        let wait_progress = |r: &Relay, min_ms: i64| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                let s = r.status();
                if s.out_ms >= min_ms || s.finished || !s.err.is_empty() {
                    return s;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            r.status()
        };
        // 第一次起转（0 秒）：取一次 m3u8
        let r1 = Relay::start_from_with_ffmpeg(&ff, &src, "UA/1", "https://ref.example/", "192.168.3.23:9197", 0).unwrap();
        let s1 = wait_progress(&r1, 1_000);
        assert!(s1.err.is_empty(), "第一次起转出错：{}", s1.err);
        r1.stop();
        drop(r1);
        let count_pl = || log.lock().unwrap().iter().filter(|l| l.starts_with("/index.m3u8 ||")).count();
        let after_first = count_pl();
        assert_eq!(after_first, 1, "第一次应只取一次 m3u8：{:?}", log.lock().unwrap());

        // 第二次起转（4 秒处，模拟拖动）：命中缓存，不再请求 m3u8，起点对齐到第 3 个 2 秒分片
        let r2 = Relay::start_from_with_ffmpeg(&ff, &src, "UA/1", "https://ref.example/", "192.168.3.23:9197", 4_000).unwrap();
        let st2 = r2.status();
        assert_eq!(st2.start_ms, 4_000, "新位置应对齐到分片起点");
        let s2 = wait_progress(&r2, 1_000);
        assert!(s2.err.is_empty(), "第二次起转出错：{}", s2.err);
        assert!(s2.out_ms > 0 || s2.finished, "第二次应能正常转出");
        assert_eq!(count_pl(), after_first, "第二次起转应复用缓存的播放列表（不再请求 m3u8）：{:?}", log.lock().unwrap());
        r2.stop();
        drop(r2);
        stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ───────────── v0.3.47：接管预转码完成的缓存 / 断线续供 / 停止后释放缓存 ─────────────

    /// 测试辅助：GET 中继地址并读完整响应体（跳过 HTTP 头）。读超时 30 秒。
    fn http_get_body(port: u16, path: &str) -> Vec<u8> {
        let mut sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(sock, "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", path).unwrap();
        let mut all = Vec::new();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let sep = find_bytes(&all, b"\r\n\r\n").expect("应有 HTTP 响应头");
        assert!(all.starts_with(b"HTTP/1.1 200"), "应返回 200");
        all[sep + 4..].to_vec()
    }

    /// 测试辅助：生成一段本地 MP4 并启动中继预转码（提前缓存足够大，转完即 finished），
    /// 返回 (relay, 临时目录, ffmpeg 路径)。
    fn start_finished_prefetch_relay(tag: &str) -> Option<(Relay, PathBuf, PathBuf)> {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return None;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "10", "-c:v", "mpeg4", "-q:v", "5", "-c:a", "aac", "-b:a", "64k"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 MP4 失败");
        let relay = Relay::start_prefetch_with_ffmpeg(
            &ff,
            src.to_str().unwrap(),
            "",
            "",
            "192.168.3.23:9197",
            0,
            60_000,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(40);
        while Instant::now() < deadline {
            let st = relay.status();
            if st.finished || !st.err.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let st = relay.status();
        assert!(st.err.is_empty(), "预转码出错：{}", st.err);
        assert!(st.finished, "10 秒片源应在超时前转完");
        Some((relay, dir, ff))
    }

    /// 回归（v0.3.47）：提前转完整集（`finished=true`、还没人连过）时电视首次 GET 必须直接接管缓存，
    /// 不能截断缓存重启 ffmpeg——换集接管下一集预转码中继时正因此前要求 `!finished` 而把整集缓存清掉重转，
    /// 电视长时间等不到数据而断连。
    #[test]
    fn finished_fresh_relay_is_taken_over_without_restart() {
        let Some((relay, dir, _ff)) = start_finished_prefetch_relay("fresh") else { return };
        let produced = relay.status().produced;
        let full = std::fs::read(&relay.shared.cache_path).unwrap();
        assert_eq!(full.len() as u64, produced);
        assert!(full.len() > 50_000, "测试片源转出过小：{}", full.len());
        let gen0 = relay.shared.st.lock().unwrap().gen;
        let body = http_get_body(relay.port(), relay.path());
        assert_eq!(body.len(), full.len(), "首次 GET 应收到整段已转好的缓存");
        assert_eq!(body, full, "应原样发送缓存内容");
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        let st = relay.status();
        assert_eq!(relay.shared.st.lock().unwrap().gen, gen0, "不应重启 ffmpeg 会话（gen 不变）");
        assert_eq!(st.produced, produced, "缓存不应被截断重转");
        assert!(st.sent == produced, "应把缓存全部发给电视：sent={} produced={}", st.sent, produced);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回归（v0.3.47）：上次连接已断（`fresh=false`、已发过一部分）后电视重连 GET，
    /// 必须从上次已发送位置续供剩余缓存——不截断缓存、不重启 ffmpeg，已预转/已缓存的内容不丢。
    #[test]
    fn reconnect_resumes_from_sent_offset_without_restart() {
        let Some((relay, dir, _ff)) = start_finished_prefetch_relay("resume") else { return };
        let produced = relay.status().produced;
        let full = std::fs::read(&relay.shared.cache_path).unwrap();
        assert_eq!(full.len() as u64, produced);
        let half = (produced / 2) as u64;
        assert!(half > 10_000);
        // 模拟上一次连接已经发到一半后断开
        {
            let mut st = relay.shared.st.lock().unwrap();
            st.fresh = false;
            st.has_client = false;
            st.had_client = true;
            st.sent = half;
        }
        let gen0 = relay.shared.st.lock().unwrap().gen;
        let body = http_get_body(relay.port(), relay.path());
        assert_eq!(body.len() as u64, produced - half, "重连应从 sent 续发剩余字节");
        assert_eq!(body, &full[half as usize..], "续发内容应正好是缓存 sent 之后的部分");
        assert_eq!(body[0], 0x47, "MPEG-TS 应以 0x47 同步字节开头");
        let st = relay.status();
        assert_eq!(relay.shared.st.lock().unwrap().gen, gen0, "续供不应重启 ffmpeg（gen 不变）");
        assert_eq!(st.produced, produced, "缓存不应被截断");
        assert_eq!(st.sent, produced);
        assert!(!st.client);
        assert!(st.had_client);
        // 整集已发完后再 GET（重看）：直接复用完整缓存从 0 重发，仍不重启 ffmpeg
        let st_mid_epoch = relay.shared.st.lock().unwrap().epoch;
        let again = http_get_body(relay.port(), relay.path());
        assert_eq!(again, full, "重看应直接从已有缓存从头再发整段");
        let st2 = relay.status();
        assert_eq!(relay.shared.st.lock().unwrap().gen, gen0, "重看也不应重启 ffmpeg（gen 不变）");
        assert!(relay.shared.st.lock().unwrap().epoch > st_mid_epoch, "重看应开启新的供流会话（epoch 递增）");
        assert_eq!(st2.sent, produced);
        assert_eq!(st2.played_ms, st2.out_ms, "重看后进度估算随重发字节重新推进到片尾");
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回归（v0.3.47）：中继停在背压等待（到达提前缓存上限、电视尚未连上）时被 stop 并丢弃，
    /// 读线程必须退出并释放 `Arc<Shared>`，让磁盘缓存文件被删除——否则单集几十分钟的缓存
    /// （数百 MB）会一直残留在临时目录里。
    #[test]
    fn stop_unblocks_throttled_pump_and_removes_cache_file() {
        let ff = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin").join("ffmpeg.exe");
        if !ff.is_file() {
            eprintln!("跳过：{} 不存在", ff.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustbox_relay_stopcache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let status = hidden_cmd(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=size=640x480:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args(["-t", "30", "-c:v", "mpeg4", "-q:v", "4", "-c:a", "aac", "-b:a", "64k"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success(), "生成测试 MP4 失败");
        // 4 秒提前缓存、30 秒片源：转一小段后必停在背压等待里
        let relay = Relay::start_prefetch_with_ffmpeg(
            &ff,
            src.to_str().unwrap(),
            "",
            "",
            "192.168.3.23:9197",
            0,
            4_000,
        )
        .unwrap();
        let cache = relay.shared.cache_path.clone();
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut throttled = false;
        while Instant::now() < deadline {
            let st = relay.status();
            if st.throttled {
                throttled = true;
                break;
            }
            if st.finished {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        assert!(throttled, "应停在提前缓存上限的背压等待里");
        assert!(cache.is_file(), "缓存文件应存在：{}", cache.display());
        // 停止并丢弃中继（等同切换 / 断开后 drop_relay）：读线程退出 → Arc<Shared> 归零 → 删缓存文件
        relay.stop();
        drop(relay);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && cache.exists() {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!cache.exists(), "停止后卡在背压等待的读线程应退出并删除缓存文件：{}", cache.display());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
