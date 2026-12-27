//! DLNA / UPnP AVTransport 投屏：SSDP 发现局域网里的 MediaRenderer 设备，再用 SOAP 控制它播放。
//!
//! 只用标准库做同步网络 IO（HTTP 只支持 `http://`，局域网设备描述与控制地址足够了），
//! 这样不引入额外依赖，也可以放在普通线程里跑，不占用界面线程。
//!
//! SSDP 发现必须**按本机每个 IPv4 接口分别发 M-SEARCH**：多网卡机器（Wi-Fi / 有线 /
//! WSL、虚拟机、VPN 虚拟网卡）上，只用一个默认 socket 发组播常常会从虚拟网卡发出，
//! 局域网里的电视永远收不到（v0.3.3 修复）。

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// 局域网里发现的一台可投屏设备（MediaRenderer）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CastDevice {
    /// 设备友好名称（如“客厅电视”）
    pub name: String,
    /// 型号
    pub model: String,
    /// 设备地址（ip:port）
    pub addr: String,
    /// 设备描述 XML 的完整 URL
    pub location: String,
    /// AVTransport 服务的控制 URL（已解析为绝对地址）
    pub control_url: String,
    /// AVTransport 服务类型（SOAPACTION 用）
    pub service: String,
    /// RenderingControl 服务的控制 URL（音量 / 静音，v0.3.42；设备未提供时为空）
    pub rc_control_url: String,
    /// RenderingControl 服务类型（SOAPACTION 用；设备未提供时为空）
    pub rc_service: String,
    /// 设备唯一标识
    pub udn: String,
}

impl CastDevice {
    /// 设备是否提供 RenderingControl（音量 / 静音控制）；不少盒子只做 AVTransport。
    pub fn has_rendering_control(&self) -> bool {
        !self.rc_control_url.trim().is_empty()
    }
}

// ───────────────────────────── SSDP 发现 ─────────────────────────────

const SSDP_ADDR: &str = "239.255.255.250:1900";

fn msearch(st: &str) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: 1\r\n\
         ST: {}\r\n\
         USER-AGENT: Windows/10 UPnP/1.0 RustBox/1.0 DLNADOC/1.50\r\n\r\n",
        st
    )
}

/// 从一条 SSDP 响应里取 `LOCATION`（不区分大小写）。只接受 200 且地址为 http:// 的响应。
fn parse_search_response(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let first = lines.next()?.trim();
    if !first.to_ascii_uppercase().starts_with("HTTP/1.1 200") && !first.to_ascii_uppercase().starts_with("HTTP/1.0 200")
    {
        return None;
    }
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("location") {
                let loc = v.trim().to_string();
                if loc.to_ascii_lowercase().starts_with("http://") {
                    return Some(loc);
                }
            }
        }
    }
    None
}

/// 本机所有「已启用且有 IPv4 地址」的网卡地址（Windows 用 GetAdaptersAddresses 枚举）。
#[cfg(windows)]
pub(crate) fn local_ipv4s() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST,
    };
    use windows_sys::Win32::Networking::WinSock::{SOCKADDR_IN, AF_INET};

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut out: Vec<Ipv4Addr> = Vec::new();
    let mut size: u32 = 16 * 1024;
    for _ in 0..4 {
        let mut buf: Vec<u8> = vec![0; size as usize];
        let rc = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if rc == 111 {
            // ERROR_BUFFER_OVERFLOW：size 已更新为所需大小，扩容后重试
            continue;
        }
        if rc != 0 {
            break;
        }
        unsafe {
            let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !p.is_null() {
                let a = &*p;
                // OperStatus 1 = IfOperStatusUp；IfType 24 = loopback、131 = tunnel，跳过
                if a.OperStatus == 1 && a.IfType != 24 && a.IfType != 131 {
                    let mut ua = a.FirstUnicastAddress;
                    while !ua.is_null() {
                        let sa = (*ua).Address.lpSockaddr;
                        if !sa.is_null() && (*sa).sa_family == AF_INET {
                            let sin = &*(sa as *const SOCKADDR_IN);
                            let ip = Ipv4Addr::from(sin.sin_addr.S_un.S_addr.to_ne_bytes());
                            // 跳过回环与 169.254.x.x（APIPA 链路本地地址：蓝牙 / 未连接的适配器）
                            if !ip.is_loopback() && !ip.is_link_local() && !out.contains(&ip) {
                                out.push(ip);
                            }
                        }
                        ua = (*ua).Next;
                    }
                }
                p = a.Next;
            }
        }
        break;
    }
    out
}

#[cfg(not(windows))]
pub(crate) fn local_ipv4s() -> Vec<Ipv4Addr> {
    Vec::new()
}

/// 把 socket 的组播出口固定到指定接口（Windows 上 bind 到接口地址并不保证组播走这个接口）。
#[cfg(windows)]
fn set_multicast_if(sock: &UdpSocket, ip: Ipv4Addr) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_MULTICAST_IF};
    let oct = ip.octets();
    unsafe {
        let _ = setsockopt(
            sock.as_raw_socket() as usize,
            IPPROTO_IP,
            IP_MULTICAST_IF,
            oct.as_ptr(),
            oct.len() as i32,
        );
    }
}

#[cfg(not(windows))]
fn set_multicast_if(_sock: &UdpSocket, _ip: Ipv4Addr) {}

/// 为每个局域网 IPv4 接口各建一个非阻塞 UDP socket（绑定接口地址 + 固定组播出口）。
/// 一个接口都枚举不到时退回 `0.0.0.0:0`（非 Windows / 枚举失败时的兜底）。
fn scan_sockets() -> Vec<UdpSocket> {
    let mut socks = Vec::new();
    for ip in local_ipv4s() {
        if let Ok(s) = UdpSocket::bind((ip, 0)) {
            set_multicast_if(&s, ip);
            let _ = s.set_nonblocking(true);
            socks.push(s);
        }
    }
    if socks.is_empty() {
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            let _ = s.set_nonblocking(true);
            socks.push(s);
        }
    }
    socks
}

/// 发现局域网里的可投屏设备（阻塞 `timeout`，建议 2.5~3 秒）：
/// 对每个本机 IPv4 接口各发 M-SEARCH（MediaRenderer + upnp:rootdevice 两种 ST，
/// 约 1/3 超时后补发一次），再把收到的 LOCATION 并行取设备描述、筛出带 AVTransport 服务的设备。
pub fn discover(timeout: Duration) -> Vec<CastDevice> {
    let socks = scan_sockets();
    let msgs = [
        msearch("urn:schemas-upnp-org:device:MediaRenderer:1"),
        msearch("upnp:rootdevice"),
    ];
    let send_all = |socks: &[UdpSocket], msgs: &[String]| {
        for m in msgs {
            for s in socks {
                let _ = s.send_to(m.as_bytes(), SSDP_ADDR);
            }
        }
    };
    send_all(&socks, &msgs);
    let start = Instant::now();
    let deadline = start + timeout;
    let resend_at = timeout / 3;
    let mut resent = false;
    let mut locations: Vec<String> = Vec::new();
    let mut buf = [0u8; 4096];
    while Instant::now() < deadline {
        // 约 1/3 超时后补发一次：UDP 可能丢包，电视也可能还没准备好应答
        if !resent && start.elapsed() >= resend_at {
            send_all(&socks, &msgs);
            resent = true;
        }
        for s in &socks {
            loop {
                match s.recv_from(&mut buf) {
                    Ok((n, _)) => {
                        let text = String::from_utf8_lossy(&buf[..n.min(buf.len())]);
                        if let Some(loc) = parse_search_response(&text) {
                            if !locations.contains(&loc) {
                                locations.push(loc);
                            }
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // 并行取设备描述（单台超时不串联累加），再按 UDN / 控制地址去重
    locations.truncate(24);
    let mut out: Vec<CastDevice> = Vec::new();
    if !locations.is_empty() {
        let found: Vec<CastDevice> = std::thread::scope(|sc| {
            let handles: Vec<_> = locations
                .iter()
                .map(|loc| {
                    let loc = loc.as_str();
                    sc.spawn(move || probe_device(loc))
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().unwrap_or(None)).collect()
        });
        for dev in found {
            let dup = out.iter().any(|d: &CastDevice| {
                (!dev.udn.is_empty() && d.udn == dev.udn) || d.control_url == dev.control_url
            });
            if !dup {
                out.push(dev);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn probe_device(location: &str) -> Option<CastDevice> {
    // 扫描阶段单台设备限时短一些：连接 0.9s、读写 1.5s，避免个别慢设备拖长整次扫描
    let (status, xml) = http_request_t(
        location,
        "GET",
        &[("User-Agent", "RustBox/1.0 UPnP/1.0".to_string())],
        "",
        Duration::from_millis(900),
        Duration::from_millis(1500),
    )
    .ok()?;
    if status != 200 {
        return None;
    }
    parse_device_desc(&xml, location)
}

// ───────────────────────────── 设备描述解析 ─────────────────────────────

/// 取第一个 `<tag>...</tag>`（允许带命名空间前缀与属性）的内部文本，未解码实体。
fn first_tag(xml: &str, tag: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(
        r"(?is)<(?:[\w.-]+:)?{tag}(?:\s[^>]*)?>(.*?)</(?:[\w.-]+:)?{tag}\s*>"
    ))
    .ok()?;
    re.captures(xml).map(|c| c[1].to_string())
}

fn resolve_url(base: &str, rel: &str) -> Option<String> {
    let rel = rel.trim();
    if rel.to_ascii_lowercase().starts_with("http://") || rel.to_ascii_lowercase().starts_with("https://") {
        return Some(rel.to_string());
    }
    let b = url::Url::parse(base).ok()?;
    b.join(rel).ok().map(|u| u.to_string()).filter(|s| s.starts_with("http://") || s.starts_with("https://"))
}

fn addr_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{}:{}", h, p),
            (Some(h), None) => h.to_string(),
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

/// 解析 UPnP 设备描述 XML，找到 AVTransport 服务。
pub fn parse_device_desc(xml: &str, location: &str) -> Option<CastDevice> {
    let name = first_tag(xml, "friendlyName")
        .map(|s| html_escape::decode_html_entities(s.trim()).trim().to_string())
        .filter(|s| !s.is_empty())?;
    let model = first_tag(xml, "modelName")
        .map(|s| html_escape::decode_html_entities(s.trim()).trim().to_string())
        .unwrap_or_default();
    let udn = first_tag(xml, "UDN").map(|s| s.trim().to_string()).unwrap_or_default();
    let re = regex::Regex::new(r"(?is)<service\b[^>]*>(.*?)</service\s*>").ok()?;
    let mut avt: Option<(String, String)> = None;
    let mut rc: Option<(String, String)> = None;
    for cap in re.captures_iter(xml) {
        let block = &cap[1];
        let st = first_tag(block, "serviceType").unwrap_or_default();
        let is_avt = st.contains("AVTransport");
        let is_rc = st.contains("RenderingControl");
        if (!is_avt && !is_rc) || (is_avt && avt.is_some()) || (is_rc && rc.is_some()) {
            continue;
        }
        let cu = first_tag(block, "controlURL").unwrap_or_default();
        if let Some(abs) = resolve_url(location, &cu) {
            let pair = (st.trim().to_string(), abs);
            if is_avt {
                avt = Some(pair);
            } else {
                rc = Some(pair);
            }
        }
    }
    let (service, control_url) = avt?;
    let (rc_service, rc_control_url) = rc.unwrap_or_default();
    let rc_service = if rc_service.is_empty() && !rc_control_url.is_empty() {
        "urn:schemas-upnp-org:service:RenderingControl:1".to_string()
    } else {
        rc_service
    };
    Some(CastDevice {
        name,
        model,
        addr: addr_of(location),
        location: location.to_string(),
        control_url,
        service: if service.is_empty() {
            "urn:schemas-upnp-org:service:AVTransport:1".to_string()
        } else {
            service
        },
        rc_control_url,
        rc_service,
        udn,
    })
}

// ───────────────────────────── 极简 HTTP 客户端 ─────────────────────────────

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn decode_chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        let Some(rel) = find_bytes(&body[i..], b"\r\n") else { break };
        let line = String::from_utf8_lossy(&body[i..i + rel]);
        let hex = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(hex, 16) else { break };
        i += rel + 2;
        if size == 0 {
            break;
        }
        let end = i + size;
        if end > body.len() {
            break; // 响应被截断：丢弃不完整的最后一块
        }
        out.extend_from_slice(&body[i..end]);
        i = end;
        if body.get(i) == Some(&b'\r') && body.get(i + 1) == Some(&b'\n') {
            i += 2;
        }
    }
    out
}

/// 同步 HTTP（仅 http://）请求，返回 (状态码, 响应正文)。连接 1.8s、读写 3.5s 超时（SOAP 控制用）。
fn http_request(url: &str, method: &str, headers: &[(&str, String)], body: &str) -> Result<(u16, String), String> {
    http_request_t(
        url,
        method,
        headers,
        body,
        Duration::from_millis(1800),
        Duration::from_millis(3500),
    )
}

/// 带自定义超时的 HTTP 请求。读到「头里写明的 Content-Length」或 chunked 结束块就收尾，
/// 不依赖设备主动断开连接（不少电视的描述 / 控制响应保持 keep-alive，等断开会白等到超时）。
fn http_request_t(
    url: &str,
    method: &str,
    headers: &[(&str, String)],
    body: &str,
    connect_to: Duration,
    io_to: Duration,
) -> Result<(u16, String), String> {
    let u = url::Url::parse(url).map_err(|e| format!("设备地址非法：{}", e))?;
    if u.scheme() != "http" {
        return Err("设备控制地址不是 http".to_string());
    }
    let host = u.host_str().ok_or_else(|| "设备地址缺少主机名".to_string())?;
    let port = u.port().unwrap_or(80);
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("无法解析设备地址：{}", e))?
        .collect();
    let mut stream: Option<TcpStream> = None;
    for a in addrs {
        if let Ok(s) = TcpStream::connect_timeout(&a, connect_to) {
            stream = Some(s);
            break;
        }
    }
    let mut s = stream.ok_or_else(|| "连接设备超时".to_string())?;
    let _ = s.set_read_timeout(Some(io_to));
    let _ = s.set_write_timeout(Some(io_to));
    let mut path = u.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    if let Some(q) = u.query() {
        path.push('?');
        path.push_str(q);
    }
    let host_hdr = match u.port() {
        Some(p) => format!("{}:{}", host, p),
        None => host.to_string(),
    };
    let mut req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", method, path, host_hdr);
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if !body.is_empty() || method.eq_ignore_ascii_case("POST") {
        req.push_str(&format!("Content-Length: {}\r\n", body.as_bytes().len()));
    }
    req.push_str("\r\n");
    if !body.is_empty() {
        req.push_str(body);
    }
    s.write_all(req.as_bytes()).map_err(|e| format!("向设备发送请求失败：{}", e))?;
    // 按「Content-Length 已读满 / chunked 结束块 / 对端关闭 / 读超时」收尾
    let mut raw: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut head_end: Option<usize> = None;
    let mut want_len: Option<usize> = None;
    let mut is_chunked = false;
    loop {
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&tmp[..n]);
                if head_end.is_none() {
                    if let Some(sep) = find_bytes(&raw, b"\r\n\r\n") {
                        head_end = Some(sep + 4);
                        let head = String::from_utf8_lossy(&raw[..sep]).to_ascii_lowercase();
                        is_chunked = head.contains("transfer-encoding: chunked");
                        if !is_chunked {
                            want_len = head.lines().find_map(|l| {
                                l.trim()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            });
                        }
                    }
                }
                if let Some(h) = head_end {
                    if let Some(w) = want_len {
                        if raw.len().saturating_sub(h) >= w {
                            break;
                        }
                    }
                    if is_chunked && (raw[h..].ends_with(b"0\r\n\r\n") || raw[h..].ends_with(b"\r\n0\r\n\r\n")) {
                        break;
                    }
                }
            }
            // 读超时 / 出错：用已读到的数据（设备可能不按 Content-Length 断开）
            Err(_) => break,
        }
    }
    if raw.is_empty() {
        return Err("设备没有响应".to_string());
    }
    let Some(sep) = find_bytes(&raw, b"\r\n\r\n") else {
        return Err("设备响应格式异常".to_string());
    };
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let mut resp_body = raw[sep + 4..].to_vec();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
    if chunked {
        resp_body = decode_chunked(&resp_body);
    }
    Ok((status, String::from_utf8_lossy(&resp_body).into_owned()))
}

// ───────────────────────────── SOAP / AVTransport ─────────────────────────────

fn esc(s: &str) -> String {
    html_escape::encode_text(s).into_owned()
}

fn soap_action(dev: &CastDevice, action: &str, args: &str) -> Result<String, String> {
    soap_call(&dev.control_url, &dev.service, action, args)
}

/// 调用 RenderingControl（音量 / 静音）。设备未提供该服务时直接报错，不发请求。
fn rc_action(dev: &CastDevice, action: &str, args: &str) -> Result<String, String> {
    if !dev.has_rendering_control() {
        return Err("该设备不支持音量控制".to_string());
    }
    soap_call(&dev.rc_control_url, &dev.rc_service, action, args)
}

fn soap_call(control_url: &str, service: &str, action: &str, args: &str) -> Result<String, String> {
    let svc = esc(service);
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{svc}\">{args}</u:{action}></s:Body></s:Envelope>",
        action = action,
        svc = svc,
        args = args
    );
    let hdrs = [
        ("Content-Type", "text/xml; charset=\"utf-8\"".to_string()),
        ("SOAPACTION", format!("\"{}#{}\"", service, action)),
    ];
    let (status, resp) = http_request(control_url, "POST", &hdrs, &body)?;
    if (200..300).contains(&status) {
        Ok(resp)
    } else {
        let code = first_tag(&resp, "errorCode")
            .map(|s| html_escape::decode_html_entities(s.trim()).trim().to_string())
            .unwrap_or_default();
        let desc = first_tag(&resp, "errorDescription")
            .map(|s| html_escape::decode_html_entities(s.trim()).trim().to_string())
            .unwrap_or_default();
        if !code.is_empty() {
            Err(format!("设备拒绝（{} {}）", code, desc).trim().to_string())
        } else {
            Err(format!("设备返回 HTTP {}", status))
        }
    }
}

/// 按地址后缀猜一个 DLNA 能接受的 MIME。
pub fn mime_of(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".flv") {
        "video/x-flv"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".mkv") {
        "video/x-matroska"
    } else {
        "video/mp4"
    }
}

/// 生成 SetAVTransportURI 用的 DIDL-Lite 元数据（设备显示片名、识别协议用）。
pub fn didl_meta(title: &str, url: &str) -> String {
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>object.item.videoItem</upnp:class>\
         <res protocolInfo=\"http-get:*:{}:*\">{}</res></item></DIDL-Lite>",
        esc(title),
        mime_of(url),
        esc(url)
    )
}

/// 毫秒 → `HH:MM:SS`（DLNA Seek 的 REL_TIME / ABS_TIME 目标格式）。
pub(crate) fn fmt_hms(ms: i64) -> String {
    let total = (ms.max(0) / 1000) as u64;
    format!("{:02}:{:02}:{:02}", total / 3600, (total % 3600) / 60, total % 60)
}

/// 解析 `HH:MM:SS` / `MM:SS`（可带小数秒）为毫秒；空串 / `NOT_IMPLEMENTED` / 非法值返回 None。
pub(crate) fn parse_hms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("NOT_IMPLEMENTED") {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut total = 0f64;
    for (i, part) in parts.iter().enumerate() {
        let v: f64 = part.trim().parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        total += v * 60f64.powi((parts.len() - 1 - i) as i32);
    }
    Some((total * 1000.0).round() as i64)
}

fn tag_trim(resp: &str, tag: &str) -> String {
    first_tag(resp, tag)
        .map(|s| html_escape::decode_html_entities(s.trim()).trim().to_string())
        .unwrap_or_default()
}

/// 查询设备当前传输状态（`STOPPED` / `PLAYING` / `PAUSED_PLAYBACK` / `TRANSITIONING` / `NO_MEDIA_PRESENT` …）。
fn get_transport_state(dev: &CastDevice) -> Result<String, String> {
    let resp = soap_action(dev, "GetTransportInfo", "<InstanceID>0</InstanceID>")?;
    let st = tag_trim(&resp, "CurrentTransportState");
    if st.is_empty() {
        Err("设备未返回播放状态".to_string())
    } else {
        Ok(st)
    }
}

/// 查询设备当前传输状态，失败返回空串。
fn transport_state(dev: &CastDevice) -> String {
    get_transport_state(dev).unwrap_or_default()
}

/// 查询 TV 报告的播放位置与媒体时长（毫秒，相对设备本次播放的媒体时间轴；未知为 0）。
fn get_position_info(dev: &CastDevice) -> Result<(i64, i64), String> {
    let resp = soap_action(dev, "GetPositionInfo", "<InstanceID>0</InstanceID>")?;
    let pos = parse_hms(&tag_trim(&resp, "RelTime")).unwrap_or(0).max(0);
    let dur = parse_hms(&tag_trim(&resp, "TrackDuration")).unwrap_or(0).max(0);
    Ok((pos, dur))
}

/// 发送 `Play`（701 / 705 等「状态未就绪」类错误稍等重试）。
fn send_play(dev: &CastDevice) -> Result<(), String> {
    let mut last = String::new();
    for i in 0..3 {
        match soap_action(dev, "Play", "<InstanceID>0</InstanceID><Speed>1</Speed>") {
            Ok(_) => return Ok(()),
            Err(e) => {
                let retryable = e.contains("701") || e.contains("705");
                last = e;
                if !retryable {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300 + 250 * i as u64));
            }
        }
    }
    Err(last)
}

/// 让设备播放指定地址：Stop → SetAVTransportURI → 等设备脱离 TRANSITIONING → Play（701 等可重试错误重试）。
/// 三星等电视若上一轮停在 TRANSITIONING / PLAYING，直接 Play 会返回 701 Transition not available；
/// 换源后也需要一点时间稳定，所以先 Stop 再等状态就绪。
pub fn play(dev: &CastDevice, url: &str, title: &str) -> Result<(), String> {
    if url.trim().is_empty() {
        return Err("播放地址为空".to_string());
    }
    let didl = didl_meta(title, url);
    let args = format!(
        "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        esc(url),
        esc(&didl)
    );
    // 1) 先把设备停下来，清掉上一轮的 TRANSITIONING / PLAYING 状态（失败忽略）
    let _ = soap_action(dev, "Stop", "<InstanceID>0</InstanceID>");
    // 2) 设置播放地址；偶发 7xx 错误时稍等重试一次
    if let Err(first) = soap_action(dev, "SetAVTransportURI", &args) {
        std::thread::sleep(Duration::from_millis(250));
        soap_action(dev, "SetAVTransportURI", &args).map_err(|_| first)?;
    }
    // 3) 等设备脱离过渡状态（最多约 1.2 秒）
    let t0 = Instant::now();
    loop {
        let st = transport_state(dev);
        if st.is_empty() || st != "TRANSITIONING" {
            break;
        }
        if t0.elapsed() >= Duration::from_millis(1200) {
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    // 4) Play：701 / 705 等「状态未就绪」类错误稍等重试
    send_play(dev)
}

/// 暂停播放（v0.3.42：投屏面板控制）。
pub fn pause(dev: &CastDevice) -> Result<(), String> {
    soap_action(dev, "Pause", "<InstanceID>0</InstanceID>").map(|_| ())
}

/// 继续播放（v0.3.42：暂停后恢复，不改地址；状态未就绪时自动重试）。
pub fn resume(dev: &CastDevice) -> Result<(), String> {
    send_play(dev)
}

/// 让设备按相对时间跳转到 `ms` 毫秒（v0.3.42：普通投屏的进度拖动；是否支持由电视决定）。
pub fn seek(dev: &CastDevice, ms: i64) -> Result<(), String> {
    let target = fmt_hms(ms.max(0));
    let args = format!(
        "<InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>{}</Target>",
        target
    );
    soap_action(dev, "Seek", &args).map(|_| ())
}

/// 设置主声道音量（0–100，v0.3.42）。
pub fn set_volume(dev: &CastDevice, vol: u8) -> Result<(), String> {
    let v = vol.min(100);
    let args = format!(
        "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{}</DesiredVolume>",
        v
    );
    rc_action(dev, "SetVolume", &args).map(|_| ())
}

/// 设置主声道静音开关（v0.3.42）。
pub fn set_mute(dev: &CastDevice, mute: bool) -> Result<(), String> {
    let args = format!(
        "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredMute>{}</DesiredMute>",
        if mute { 1 } else { 0 }
    );
    rc_action(dev, "SetMute", &args).map(|_| ())
}

/// 读取主声道音量（0–100）。
fn get_volume(dev: &CastDevice) -> Result<u8, String> {
    let resp = rc_action(
        dev,
        "GetVolume",
        "<InstanceID>0</InstanceID><Channel>Master</Channel>",
    )?;
    let v: i64 = tag_trim(&resp, "CurrentVolume")
        .parse()
        .map_err(|_| "设备未返回音量".to_string())?;
    Ok(v.clamp(0, 100) as u8)
}

/// 读取主声道静音开关。
fn get_mute(dev: &CastDevice) -> Result<bool, String> {
    let resp = rc_action(
        dev,
        "GetMute",
        "<InstanceID>0</InstanceID><Channel>Master</Channel>",
    )?;
    match tag_trim(&resp, "CurrentMute").to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => Err("设备未返回静音状态".to_string()),
    }
}

/// 投屏中电视回报的播放状态（v0.3.42：投屏面板状态行 / 进度 / 控制按钮）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteStatus {
    pub state: String,
    /// TV 报告的播放位置（毫秒，相对其本次媒体时间轴）
    pub position_ms: i64,
    pub duration_ms: i64,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
}

/// 一次轮询查询播放状态 / 进度 / 音量（v0.3.42）。状态查询失败视为设备无响应（Err）；
/// 进度与音量属于附加信息，单项不支持时忽略。`with_volume=false` 时不访问 RenderingControl。
pub fn query_status(dev: &CastDevice, with_volume: bool) -> Result<RemoteStatus, String> {
    let state = get_transport_state(dev)?;
    let (position_ms, duration_ms) = get_position_info(dev).unwrap_or((0, 0));
    let volume = if with_volume { get_volume(dev).ok() } else { None };
    let muted = if with_volume { get_mute(dev).ok() } else { None };
    Ok(RemoteStatus {
        state,
        position_ms,
        duration_ms,
        volume,
        muted,
    })
}

/// 让设备停止播放（断开投屏时调用）。
pub fn stop(dev: &CastDevice) -> Result<(), String> {
    soap_action(dev, "Stop", "<InstanceID>0</InstanceID>").map(|_| ())
}

// ───────────────────────────── 测试 ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>客厅电视 &amp; 盒子</friendlyName>
    <manufacturer>Demo</manufacturer>
    <modelName>TB-1</modelName>
    <UDN>uuid:1234-5678</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/rc/control</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>avt/control</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;

    #[test]
    fn parse_device_desc_finds_avtransport_and_resolves_relative_url() {
        let d = parse_device_desc(DESC, "http://192.168.1.20:49152/desc.xml").unwrap();
        assert_eq!(d.name, "客厅电视 & 盒子", "实体应解码");
        assert_eq!(d.model, "TB-1");
        assert_eq!(d.udn, "uuid:1234-5678");
        // 相对 controlURL 应基于描述地址所在目录解析
        assert_eq!(d.control_url, "http://192.168.1.20:49152/avt/control");
        assert_eq!(d.service, "urn:schemas-upnp-org:service:AVTransport:1");
        // v0.3.42：同一份描述里的 RenderingControl 也一并解析（音量 / 静音）
        assert_eq!(d.rc_service, "urn:schemas-upnp-org:service:RenderingControl:1");
        assert_eq!(d.rc_control_url, "http://192.168.1.20:49152/rc/control");
        assert!(d.has_rendering_control());
        assert_eq!(d.addr, "192.168.1.20:49152");
    }

    #[test]
    fn parse_device_desc_without_rendering_control_leaves_rc_empty() {
        let xml = r#"<root><device><friendlyName>老盒子</friendlyName><serviceList><service>
            <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
            <controlURL>/avt</controlURL></service></serviceList></device></root>"#;
        let d = parse_device_desc(xml, "http://192.168.1.31:9197/dmr").unwrap();
        assert_eq!(d.control_url, "http://192.168.1.31:9197/avt");
        assert!(!d.has_rendering_control());
        assert!(d.rc_control_url.is_empty() && d.rc_service.is_empty());
    }

    #[test]
    fn hms_format_parse_roundtrip_and_tolerance() {
        assert_eq!(fmt_hms(0), "00:00:00");
        assert_eq!(fmt_hms(610_000), "00:10:10");
        assert_eq!(fmt_hms(3_725_000), "01:02:05");
        assert_eq!(fmt_hms(-5), "00:00:00");
        assert_eq!(parse_hms("00:10:30"), Some(630_000));
        assert_eq!(parse_hms("1:02:05"), Some(3_725_000));
        assert_eq!(parse_hms("10:30"), Some(630_000));
        assert_eq!(parse_hms(" 00:00:01.500 "), Some(1500));
        assert_eq!(parse_hms("NOT_IMPLEMENTED"), None);
        assert_eq!(parse_hms(""), None);
        assert_eq!(parse_hms("abc"), None);
        assert_eq!(parse_hms("-1:00:00"), None);
        // 解析再格式化（Seek 目标）保持秒级一致
        assert_eq!(fmt_hms(parse_hms("00:10:10").unwrap()), "00:10:10");
    }

    #[test]
    fn parse_device_desc_without_avtransport_is_none() {
        let xml = r#"<root><device><friendlyName>音箱</friendlyName>
            <serviceList><service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
            <controlURL>/rc</controlURL></service></serviceList></device></root>"#;
        assert!(parse_device_desc(xml, "http://192.168.1.30:80/d.xml").is_none());
        assert!(parse_device_desc("<root></root>", "http://192.168.1.30/d.xml").is_none());
    }

    #[test]
    fn absolute_control_url_is_kept() {
        let xml = r#"<root><device><friendlyName>TV</friendlyName><serviceList><service>
            <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
            <controlURL>http://192.168.1.40:9197/upnp/control/AVTransport1</controlURL>
            </service></serviceList></device></root>"#;
        let d = parse_device_desc(xml, "http://192.168.1.40:9197/desc.xml").unwrap();
        assert_eq!(d.control_url, "http://192.168.1.40:9197/upnp/control/AVTransport1");
        assert_eq!(d.name, "TV");
    }

    #[test]
    fn parse_search_response_reads_location_case_insensitively() {
        let r = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLocation: http://192.168.1.20:49152/desc.xml\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
        assert_eq!(parse_search_response(r).as_deref(), Some("http://192.168.1.20:49152/desc.xml"));
        // 非 200 或缺 LOCATION 或非 http 都不要
        assert_eq!(parse_search_response("HTTP/1.1 404 Not Found\r\nLOCATION: http://x/d.xml\r\n"), None);
        assert_eq!(parse_search_response("HTTP/1.1 200 OK\r\nST: upnp:rootdevice\r\n"), None);
        assert_eq!(parse_search_response("HTTP/1.1 200 OK\r\nLOCATION: https://x/d.xml\r\n"), None);
    }

    #[test]
    fn msearch_targets_media_renderer() {
        let m = msearch("urn:schemas-upnp-org:device:MediaRenderer:1");
        assert!(m.starts_with("M-SEARCH * HTTP/1.1\r\n"));
        assert!(m.contains("HOST: 239.255.255.250:1900\r\n"));
        assert!(m.contains("MAN: \"ssdp:discover\"\r\n"));
        assert!(m.contains("ST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n"));
        assert!(m.ends_with("\r\n\r\n"));
    }

    #[test]
    fn mime_and_didl_meta() {
        assert_eq!(mime_of("https://a/b/index.m3u8?token=1"), "application/vnd.apple.mpegurl");
        assert_eq!(mime_of("http://a/v.mp4"), "video/mp4");
        assert_eq!(mime_of("http://a/live"), "video/mp4");
        let d = didl_meta("A & B <测试>", "http://a/x.m3u8?x=1&y=2");
        assert!(d.contains("<dc:title>A &amp; B &lt;测试&gt;</dc:title>"));
        assert!(d.contains("protocolInfo=\"http-get:*:application/vnd.apple.mpegurl:*\""));
        assert!(d.contains(">http://a/x.m3u8?x=1&amp;y=2</res>"));
    }

    #[test]
    fn chunked_body_is_decoded() {
        let raw = b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\n\r\n";
        assert_eq!(String::from_utf8(decode_chunked(raw)).unwrap(), "hello world");
        // 不完整数据也尽量解出已有部分，不 panic
        assert_eq!(String::from_utf8(decode_chunked(b"3\r\nabc\r\n9\r\nxy")).unwrap(), "abc");
        let _ = find_bytes(b"abc", b"bc");
    }

    /// 真实三星电视（UA65JU6800, 192.168.3.23:9197/dmr）的设备描述结构：
    /// 多级命名空间、AVTransport 排在 RenderingControl / ConnectionManager 之后、controlURL 为站内绝对路径。
    #[test]
    fn parse_samsung_tv_description() {
        let xml = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0" xmlns:pnpx="http://schemas.microsoft.com/windows/pnpx/2005/11" xmlns:sec="http://www.sec.co.kr/dlna">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>[TV] UA65JU6800</friendlyName>
    <manufacturer>Samsung Electronics</manufacturer>
    <modelName>UA65JU6800</modelName>
    <UDN>uuid:11a0d959-7ec5-4b2d-a9c3-c0fe3cd2b375</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/upnp/control/RenderingControl1</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType>
        <controlURL>/upnp/control/ConnectionManager1</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/upnp/control/AVTransport1</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;
        let d = parse_device_desc(xml, "http://192.168.3.23:9197/dmr").unwrap();
        assert_eq!(d.name, "[TV] UA65JU6800");
        assert_eq!(d.model, "UA65JU6800");
        assert_eq!(d.service, "urn:schemas-upnp-org:service:AVTransport:1");
        assert_eq!(d.control_url, "http://192.168.3.23:9197/upnp/control/AVTransport1");
        assert_eq!(d.addr, "192.168.3.23:9197");
        // 三星：RenderingControl 排在 AVTransport 之前，也要按站内绝对路径解析
        assert_eq!(d.rc_service, "urn:schemas-upnp-org:service:RenderingControl:1");
        assert_eq!(d.rc_control_url, "http://192.168.3.23:9197/upnp/control/RenderingControl1");
    }

    /// 设备响应带 Content-Length 但保持连接不关：应在读满正文后立刻返回，而不是等读超时。
    #[test]
    fn http_request_stops_at_content_length_without_waiting_for_close() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let body = "<root></root>";
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body.as_bytes());
                let _ = s.flush();
                // 模拟电视不主动断开连接（比读超时长得多）
                std::thread::sleep(Duration::from_millis(1500));
            }
        });
        let t0 = Instant::now();
        let (st, body) = http_request_t(
            &format!("http://127.0.0.1:{}/desc.xml", port),
            "GET",
            &[],
            "",
            Duration::from_millis(500),
            Duration::from_millis(3000),
        )
        .unwrap();
        let el = t0.elapsed();
        assert_eq!(st, 200);
        assert_eq!(body, "<root></root>");
        assert!(
            el < Duration::from_millis(1000),
            "应按 Content-Length 及时返回，不等设备断开（实际 {:?}）",
            el
        );
        let _ = h.join();
    }

    /// 本机接口枚举：不应包含回环 / 链路本地地址，且不重复（枚举不到时允许为空）。
    #[test]
    fn local_ipv4s_are_usable_addresses() {
        let ips = local_ipv4s();
        for ip in &ips {
            assert!(!ip.is_loopback(), "不应包含回环地址 {}", ip);
            assert!(!ip.is_link_local(), "不应包含 169.254 链路本地地址 {}", ip);
        }
        let mut uniq = ips.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), ips.len(), "接口地址不应重复");
        assert!(!scan_sockets().is_empty(), "至少应有一个可用的扫描 socket（枚举失败时回退 0.0.0.0）");
    }

    /// 手动验证用（默认忽略）：在真实局域网里跑一次发现，打印枚举到的接口与发现的设备。
    #[test]
    #[ignore]
    fn manual_lan_discover() {
        println!("local_ipv4s = {:?}", local_ipv4s());
        let v = discover(Duration::from_millis(2600));
        println!("found {} devices:", v.len());
        for d in &v {
            println!("  name={:?} model={:?} addr={} ctrl={} udn={}", d.name, d.model, d.addr, d.control_url, d.udn);
        }
    }
}
