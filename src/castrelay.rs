//! 投屏「老设备兼容」本机转码中继（v0.3.4）。
//!
//! 旧电视 / 盒子不支持 HLS（m3u8）或片源带防盗链时，由本机调用 ffmpeg 把当前片源
//! **分块**转成一段连续的 MPEG-TS 流，再通过本机 HTTP 服务「边转边喂」给电视：
//! 电视连上来就能从第一块开始播，不必等整个文件转完，后续块转好后无缝接在后面。
//!
//! 流程：
//! 1. `Relay::start` 先用 `ffmpeg -i` 快速探测片源（视频 / 音频编码、时长、是否直播），
//!    决定「直拷」（H.264 + AAC/MP3，只换封装，几乎不占 CPU）还是「转码」（H.264/AAC 重编码）；
//! 2. 绑定 `0.0.0.0:0` 起最小 HTTP 服务，返回 `http://<与电视同网段的本机 IP>:<端口>/cast/<token>.ts`；
//!    同时立刻启动 ffmpeg 预转一小段（`PREBUF_MAX`），电视的 GET 一到就有数据可发；
//! 3. ffmpeg 写到 stdout 的 MPEG-TS 由读线程追加进共享缓冲；缓冲最多领先已发送字节
//!    `AHEAD_MAX`（无客户端时 `PREBUF_MAX`）——电视播到哪、转码就转到哪，内存有界；
//! 4. 电视的 GET 直接接管预缓冲会话；若中途断开后重新 GET，则丢弃旧会话、从头重新转码；
//! 5. `status()` 给出阶段 / 已转码时长 / 总时长 / 已发送字节 / 客户端地址 / 错误，供界面显示。
//!
//! 只用标准库 + 外部 `ffmpeg.exe`（放 `rustbox.exe` 同目录，或加入 PATH，或设环境变量 `RUSTBOX_FFMPEG`）。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// 没有电视连上时的预缓冲上限（先转出一点，电视一连上马上有数据）
pub const PREBUF_MAX: usize = 2 * 1024 * 1024;
/// 有电视连上时，转码最多领先已发送字节这么多（背压，内存有界）
pub const AHEAD_MAX: usize = 8 * 1024 * 1024;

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
}

// ───────────────────────────── 片源探测与参数 ─────────────────────────────

/// 判断 http(s) 源（只有网络协议才加 `-user_agent` / `-referer` / `-rw_timeout`）。
fn is_http(src: &str) -> bool {
    let s = src.trim_start().to_ascii_lowercase();
    s.starts_with("http://") || s.starts_with("https://")
}

/// 把 `ffmpeg -i <src>` 打出来的输入信息解析成（策略, 是否直播, 时长毫秒）。
/// 视频是 H.264 且音频是 AAC / MP3（或无音频）时直拷，其余转码；没有时长（N/A 或解析不到）视为直播。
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
    let copy_ok_v = vcodec == "h264";
    let copy_ok_a = acodec.is_empty() || acodec == "aac" || acodec == "mp3";
    let mode = if copy_ok_v && copy_ok_a { Mode::Copy } else { Mode::Transcode };
    (mode, live, dur_ms)
}

/// 生成 ffmpeg 参数：输入选项（UA / Referer / 读写超时）必须在 `-i` 之前，
/// 输出固定 `-f mpegts pipe:1` 并开 `-flush_packets 1`（每写完一个包就吐出来，边转边发）。
pub fn build_ffmpeg_args(mode: Mode, src: &str, ua: &str, referer: &str) -> Vec<String> {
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
                    "-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.0", "-c:a", "aac", "-b:a", "128k",
                    "-ac", "2", "-ar", "44100",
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
/// → 开发构建时向上找 `bin/ffmpeg.exe` → PATH 里的 `ffmpeg.exe`。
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
fn probe_source(ffmpeg: &Path, src: &str, ua: &str, referer: &str) -> Result<(Mode, bool, i64), String> {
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
            // 探测超时：杀掉 ffmpeg，按「直播 + 转码」继续（不阻塞投屏）
            let _ = child.kill();
            let _ = child.wait();
            return Ok((Mode::Transcode, true, 0));
        }
    };
    if !text.contains("Input #0") && !text.contains("Stream #") {
        // 取最后一行有内容的 stderr 作为原因（常见：403 / 404 / 连接超时）
        let last = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).last().unwrap_or("");
        let msg = if last.is_empty() { "ffmpeg 无法读取片源".to_string() } else { last.to_string() };
        return Err(msg);
    }
    Ok(parse_probe(&text))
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
    /// 待发送字节（含预缓冲）；`produced - sent` 即领先量
    buf: Vec<u8>,
    produced: u64,
    sent: u64,
    has_client: bool,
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
}

struct Shared {
    ffmpeg: PathBuf,
    src: String,
    ua: String,
    referer: String,
    path: String,
    mode: Mode,
    live: bool,
    dur_ms: i64,
    st: Mutex<State>,
    cv: Condvar,
    child: Mutex<Option<Child>>,
    started: Instant,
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

/// 启动一次新的 ffmpeg 会话（先作废旧会话）。`fresh=true` 表示这是预缓冲会话（可被第一个 GET 接管）。
fn begin_session(shared: &Arc<Shared>, fresh: bool, has_client: bool, peer: &str) -> u64 {
    let gen = {
        let mut st = shared.st.lock().unwrap();
        st.gen += 1;
        st.buf.clear();
        st.produced = 0;
        st.sent = 0;
        st.has_client = has_client;
        st.fresh = fresh;
        st.finished = false;
        st.err.clear();
        st.out_ms = 0;
        st.dur_ms = shared.dur_ms;
        st.live = shared.live;
        st.last_log.clear();
        st.exit = None;
        if has_client {
            st.peer = peer.to_string();
        } else {
            st.peer.clear();
        }
        st.gen
    };
    // 旧进程在锁外杀掉（gen 已变，旧读线程不会再往新缓冲里写）
    kill_child(shared);
    dbg_log(&format!("begin_session gen={} fresh={} has_client={} peer={}", gen, fresh, has_client, peer));
    spawn_ffmpeg(shared, gen);
    gen
}

fn spawn_ffmpeg(shared: &Arc<Shared>, gen: u64) {
    let args = build_ffmpeg_args(shared.mode, &shared.src, &shared.ua, &shared.referer);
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

/// 读 ffmpeg 的 stdout（MPEG-TS），追加到共享缓冲；领先太多时等待（背压）。
fn pump_output(shared: Arc<Shared>, mut out: impl Read, gen: u64) {
    let mut buf = [0u8; 32 * 1024];
    loop {
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut st = shared.st.lock().unwrap();
                loop {
                    if st.gen != gen {
                        return;
                    }
                    let ahead = st.produced.saturating_sub(st.sent) as usize;
                    let limit = if st.has_client { AHEAD_MAX } else { PREBUF_MAX };
                    if ahead < limit || st.finished {
                        break;
                    }
                    let (g, _) = shared.cv.wait_timeout(st, Duration::from_millis(100)).unwrap();
                    st = g;
                }
                if st.gen != gen {
                    return;
                }
                st.buf.extend_from_slice(&buf[..n]);
                st.produced += n as u64;
                shared.cv.notify_all();
            }
            Err(_) => break,
        }
    }
    // stdout 结束：回收子进程，记录退出码
    let code = {
        let mut g = shared.child.lock().unwrap();
        match g.take() {
            Some(mut c) => c.wait().ok().and_then(|s| s.code()),
            None => None,
        }
    };
    let mut st = shared.st.lock().unwrap();
    if st.gen == gen {
        st.finished = true;
        st.exit = code;
        if code.unwrap_or(0) != 0 && st.err.is_empty() {
            let msg = if st.last_log.is_empty() {
                format!("转码进程异常退出（{}）", code.unwrap_or(-1))
            } else {
                st.last_log.clone()
            };
            st.err = msg;
        }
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
fn dbg_log(msg: &str) {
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

/// 连接就绪设置：切回阻塞模式 + 关闭 Nagle + 读写超时。
/// Windows 上从非阻塞监听套接字 accept 出来的连接会继承非阻塞模式，
/// 必须显式切回阻塞：否则 write_all 在缓冲区满时会直接报 WSAEWOULDBLOCK(10035) 断流，
/// 电视表现为一连上就断、反复重连（见测试 nonblocking_listener_conn_is_blocking）。
fn prepare_conn(sock: &TcpStream) {
    let _ = sock.set_nonblocking(false);
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(20)));
}

fn serve_client(shared: &Arc<Shared>, stop: &AtomicBool, mut sock: TcpStream, peer: SocketAddr) {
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

    // 接管预缓冲会话；否则重启一次转码（从头出流）
    let gen = {
        let mut st = shared.st.lock().unwrap();
        if st.fresh && !st.has_client && !st.finished && st.gen > 0 {
            st.fresh = false;
            st.has_client = true;
            st.peer = peer.ip().to_string();
            shared.cv.notify_all();
            st.gen
        } else {
            drop(st);
            begin_session(shared, false, true, &peer.ip().to_string())
        }
    };
    if sock.write_all(head.as_bytes()).is_err() {
        let mut st = shared.st.lock().unwrap();
        if st.gen == gen {
            st.has_client = false;
        }
        shared.cv.notify_all();
        dbg_log(&format!("conn peer={} header write failed", peer));
        return;
    }
    let mut total_written: u64 = 0;
    let mut write_chunks: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let (chunk, done) = {
            let mut st = shared.st.lock().unwrap();
            loop {
                if st.gen != gen {
                    dbg_log(&format!(
                        "conn peer={} superseded gen={}->{} written={} chunks={} after={}ms",
                        peer,
                        gen,
                        st.gen,
                        total_written,
                        write_chunks,
                        t_conn.elapsed().as_millis()
                    ));
                    return;
                }
                if !st.buf.is_empty() || st.finished || stop.load(Ordering::Relaxed) {
                    break;
                }
                let (g, _) = shared.cv.wait_timeout(st, Duration::from_millis(200)).unwrap();
                st = g;
            }
            if st.gen != gen {
                dbg_log(&format!(
                    "conn peer={} superseded gen={}->{} written={} chunks={} after={}ms",
                    peer,
                    gen,
                    st.gen,
                    total_written,
                    write_chunks,
                    t_conn.elapsed().as_millis()
                ));
                return;
            }
            let chunk = std::mem::take(&mut st.buf);
            let done = st.finished && chunk.is_empty();
            (chunk, done)
        };
        if !chunk.is_empty() {
            if let Err(e) = sock.write_all(&chunk) {
                // 电视断开：停止发送并把「已发送」记到实际写出之前，后续转码自然被背压刹住
                dbg_log(&format!(
                    "conn peer={} write_err={} written={} chunks={} after={}ms gen={}",
                    peer,
                    e,
                    total_written,
                    write_chunks,
                    t_conn.elapsed().as_millis(),
                    gen
                ));
                let mut st = shared.st.lock().unwrap();
                if st.gen == gen {
                    st.has_client = false;
                    st.fresh = false;
                }
                shared.cv.notify_all();
                return;
            }
            total_written += chunk.len() as u64;
            write_chunks += 1;
            let mut st = shared.st.lock().unwrap();
            if st.gen == gen {
                st.sent += chunk.len() as u64;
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
    if st.gen == gen {
        st.has_client = false;
        st.fresh = false; // 已服务过客户端，下次 GET 需要重启会话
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
    pub fn start(src: &str, ua: &str, referer: &str, dev_addr: &str) -> Result<Relay, String> {
        let ffmpeg = find_ffmpeg().ok_or_else(|| {
            "未找到 ffmpeg：请把 ffmpeg.exe 放到 rustbox.exe 同目录（bin\\ffmpeg.exe），或加入 PATH 后重试".to_string()
        })?;
        Relay::start_with_ffmpeg(&ffmpeg, src, ua, referer, dev_addr)
    }

    /// 指定 ffmpeg 路径启动中继（测试与自定义路径用）。
    pub fn start_with_ffmpeg(
        ffmpeg: &Path,
        src: &str,
        ua: &str,
        referer: &str,
        dev_addr: &str,
    ) -> Result<Relay, String> {
        if src.trim().is_empty() {
            return Err("片源地址为空".to_string());
        }
        if !ffmpeg.is_file() {
            return Err(format!("ffmpeg 不存在：{}", ffmpeg.display()));
        }
        let (mode, live, dur_ms) = probe_source(ffmpeg, src, ua, referer)?;
        let ip = pick_local_ip(dev_addr).ok_or_else(|| "找不到与电视互通的本机 IPv4 地址".to_string())?;
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| format!("本机端口监听失败：{}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = random_token();
        let path = format!("/cast/{}.ts", token);
        let url = format!("http://{}:{}{}", ip, port, path);
        let shared = Arc::new(Shared {
            ffmpeg: ffmpeg.to_path_buf(),
            src: src.to_string(),
            ua: ua.to_string(),
            referer: referer.to_string(),
            path: path.clone(),
            mode,
            live,
            dur_ms,
            st: Mutex::new(State {
                gen: 0,
                buf: Vec::new(),
                produced: 0,
                sent: 0,
                has_client: false,
                fresh: false,
                finished: false,
                err: String::new(),
                out_ms: 0,
                dur_ms,
                live,
                peer: String::new(),
                last_log: String::new(),
                exit: None,
            }),
            cv: Condvar::new(),
            child: Mutex::new(None),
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
        // 立刻预转一小段，电视的 GET 一到就有数据
        begin_session(&shared, true, false, "");
        Ok(Relay { url, port, path, shared, stop })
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
        Status {
            url: self.url.clone(),
            mode: Some(self.shared.mode),
            out_ms: st.out_ms,
            dur_ms: if st.dur_ms > 0 { st.dur_ms } else { self.shared.dur_ms },
            produced: st.produced,
            sent: st.sent,
            client: st.has_client,
            peer: st.peer.clone(),
            finished: st.finished,
            live: st.live,
            err: st.err.clone(),
            elapsed_ms: self.shared.started.elapsed().as_millis() as u64,
        }
    }
    /// 停止服务并结束 ffmpeg。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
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
    fn parse_probe_h264_aac_is_copy_with_duration() {
        let text = "Input #0, hls, from 'https://x/a.m3u8':\n  Duration: 00:45:12.34, start: 0.000000, bitrate: 2500 kb/s\n  Stream #0:0: Video: h264 (High), yuv420p, 1920x1080\n  Stream #0:1: Audio: aac (LC), 44100 Hz, stereo\n";
        let (mode, live, dur) = parse_probe(text);
        assert_eq!(mode, Mode::Copy);
        assert!(!live);
        assert_eq!(dur, (45 * 60 + 12) as i64 * 1000 + 340);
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
        assert_eq!(mode, Mode::Copy);
        assert!(is_live);
        assert_eq!(dur, 0);
    }

    #[test]
    fn ffmpeg_args_put_input_options_before_i() {
        let a = build_ffmpeg_args(Mode::Copy, "https://x/a.m3u8", "UA/1", "https://ref/");
        let i = a.iter().position(|s| s == "-i").unwrap();
        let ua = a.iter().position(|s| s == "-user_agent").unwrap();
        let rf = a.iter().position(|s| s == "-referer").unwrap();
        assert!(ua < i && rf < i, "输入选项必须在 -i 之前");
        assert_eq!(a[i + 1], "https://x/a.m3u8");
        assert!(a.windows(2).any(|w| w == ["-f", "mpegts"]));
        assert_eq!(a.last().map(String::as_str), Some("pipe:1"));
        assert!(a.windows(2).any(|w| w == ["-c", "copy"]));
        assert!(a.windows(2).any(|w| w == ["-flush_packets", "1"]));
        // 本地文件不加 http 专用选项
        let b = build_ffmpeg_args(Mode::Transcode, "C:/x/a.m3u8", "UA/1", "https://ref/");
        assert!(!b.iter().any(|s| s == "-user_agent" || s == "-rw_timeout"));
        assert!(b.windows(2).any(|w| w == ["-c:a", "aac"]));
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
        assert_eq!(st0.mode, Some(Mode::Copy), "H.264 + AAC 应选择直拷");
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
}
