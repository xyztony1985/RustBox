//! m3u8 广告过滤（v0.3.45）
//!
//! 订阅源里大量片源是「正片 m3u8 + 插播广告块」：广告平台把几十秒的广告片（常见 4~10 秒一段、
//! 3~8 段、合计 10~35 秒）插进正片分片列表开头 / 中间 / 结尾，通常用 `#EXT-X-DISCONTINUITY`
//! 把广告块夹住，或者来自另一个域名 / 目录。
//!
//! 本模块在 **m3u8 文本层**把广告分片整条删掉（连同它自己的标签行），播放器 / 转码器根本不会去下载。
//! 纯函数、不联网、零延迟；所有规则都「宁可漏不可误删」，任何解析异常 / 命中比例过高都原样返回。
//!
//! 规则（多条独立判定，逐个叠加，每条都过累计上限）：
//! 1. `ad-marker`        分片标签里带广告标记（如 `# ppvod-ad-injected`、`广告`）的整组删除；
//! 2. `discontinuity`    被 `#EXT-X-DISCONTINUITY` 夹住的短片组（1~8 段、3~35 秒、≤ 全片 10%）；
//! 3. `key-none`         整体 AES-128 加密的流里，中途 `METHOD=NONE` 的少数明文段（裸发广告）；
//! 4. `repeat-block`     同一组分片地址（3~6 段、≤ 30 秒）在整条列表里重复出现 ≥ 2 次（广告素材复用）；
//! 5. `minority-group`   按「主机 + 目录（+ 文件名数字归一样式）」分组后，占比很小的少数派（广告来自别处）。
//!
//! 去不掉的：服务端拼接（SSAI，同一主机同一目录、无断点无标记）、画面里烧录的角标 / 水印、
//! mp4 直链、直播流（无结束标记，不做过滤）。
//!
//! 开关：`enabled()` / `set_enabled()`（进程内原子量；GUI 在播放界面「更多」菜单里切换并落盘 native.json），
//! 默认开启。`filter_if_enabled()` 供代理与投屏中继直接调用：开关关闭 / 无命中时原样返回。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

static AD_FILTER_ON: AtomicBool = AtomicBool::new(true);

/// 广告过滤开关当前状态（默认开）。
pub fn enabled() -> bool {
    AD_FILTER_ON.load(Ordering::Relaxed)
}

/// 设置广告过滤开关（GUI 启动时按 native.json 同步、菜单切换时更新）。
pub fn set_enabled(on: bool) {
    AD_FILTER_ON.store(on, Ordering::Relaxed);
}

/// 过滤结果报告（日志 / 测试用）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilterReport {
    /// 原始分片数
    pub total: usize,
    /// 删除的分片数
    pub removed: usize,
    /// 删除的分片总时长（毫秒）
    pub removed_ms: i64,
    /// 原列表总时长（毫秒）
    pub total_ms: i64,
    /// 命中的规则名（按生效顺序去重）
    pub rules: Vec<&'static str>,
}

// 保守阈值（集中放置便于调整）
/// 断点短片组：段数上限
const DISC_MAX_SEGS: usize = 8;
/// 断点短片组：时长下限 / 上限（毫秒）
const DISC_MIN_MS: i64 = 3_000;
const DISC_MAX_MS: i64 = 35_000;
/// 断点短片组：不超过全片时长的 10%
const DISC_MAX_SHARE_PCT: i64 = 10;
/// 要尝试过滤，分片数至少这么多
const MIN_SEGS: usize = 12;
/// 累计上限：删除分片数 ≤ 总数 25%，删除时长 ≤ 总时长 20%
const MAX_REMOVED_COUNT_PCT: usize = 25;
const MAX_REMOVED_DUR_PCT: i64 = 20;
/// 明文少数派（key-none）：最多段数 / 时长 / 占比
const PLAIN_MAX_SEGS: usize = 30;
const PLAIN_MAX_MS: i64 = 120_000;
const PLAIN_MAX_PCT: usize = 10;
/// 重复块：块长范围与块时长上限
const REPEAT_MIN_LEN: usize = 3;
const REPEAT_MAX_LEN: usize = 6;
const REPEAT_MAX_MS: i64 = 30_000;
/// 少数派目录：组数上限 / 少数派段数占比 / 时长上限 / 相对主体时长比例
const MINORITY_MAX_GROUPS: usize = 12;
const MINORITY_MAX_COUNT_PCT: usize = 15;
const MINORITY_MAX_MS: i64 = 60_000;
const MINORITY_MIN_MS: i64 = 2_000;
const MINORITY_DOMINANT_PCT: usize = 75;

/// 解析出来的一个媒体分片。
#[derive(Clone, Debug)]
struct Seg {
    /// 属于这个分片的标签行（#EXTINF / #EXT-X-DISCONTINUITY / #EXT-X-KEY 等，原样保留）
    tags: Vec<String>,
    /// 分片地址行（原样，未做绝对化）
    url: String,
    /// 时长（毫秒）
    dur_ms: i64,
    /// 标签里带 `#EXT-X-DISCONTINUITY`（与上一段的衔接点）
    disc: bool,
    /// 本段生效的加密状态（true = 有 AES-128 等密钥；false = METHOD=NONE / 未声明）
    key_on: bool,
}

struct Parsed {
    /// 第一个分片之前的全局标签行（VERSION / TARGETDURATION / MEDIA-SEQUENCE / KEY / MAP …）
    header: Vec<String>,
    /// 最后一个分片之后的尾标签行（`#EXT-X-ENDLIST` 等）
    tail: Vec<String>,
    segs: Vec<Seg>,
}

/// 解析 m3u8 文本；不是媒体播放列表（master 列表、缺 EXTINF、时长非法等）返回 None。
fn parse(text: &str) -> Option<Parsed> {
    let mut header: Vec<String> = Vec::new();
    let mut tail: Vec<String> = Vec::new();
    let mut segs: Vec<Seg> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut cur_dur: Option<f64> = None;
    let mut cur_disc = false;
    let mut key_on = false;
    let mut ended = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            if ended {
                tail.push(line.to_string());
                continue;
            }
            if line.starts_with("#EXT-X-ENDLIST") {
                ended = true;
                tail.push(line.to_string());
                continue;
            }
            if line.starts_with("#EXT-X-KEY") {
                let up = line.to_ascii_uppercase();
                if up.contains("METHOD=NONE") {
                    key_on = false;
                } else if up.contains("METHOD=") {
                    key_on = true;
                }
            }
            if line.starts_with("#EXT-X-DISCONTINUITY") && !line.starts_with("#EXT-X-DISCONTINUITY-SEQUENCE")
            {
                cur_disc = true;
            }
            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                let d = rest.split(',').next().unwrap_or("").trim().parse::<f64>().ok()?;
                cur_dur = Some(d);
            }
            pending.push(line.to_string());
            continue;
        }
        // 分片地址行
        if ended {
            // ENDLIST 之后不该再有分片：异常列表 → 不处理
            return None;
        }
        let dur = cur_dur.take()?;
        if !(dur.is_finite() && dur > 0.0) {
            return None;
        }
        let dur_ms = (dur * 1000.0).round() as i64;
        if dur_ms <= 0 {
            return None;
        }
        let tags = std::mem::take(&mut pending);
        let disc = cur_disc;
        cur_disc = false;
        if segs.is_empty() {
            // 第一个分片：把 EXTINF 之前的标签切出来当全局头
            let pos = tags.iter().position(|t| t.starts_with("#EXTINF"))?;
            header = tags[..pos].to_vec();
            segs.push(Seg {
                tags: tags[pos..].to_vec(),
                url: line.to_string(),
                dur_ms,
                disc,
                key_on,
            });
        } else {
            segs.push(Seg {
                tags,
                url: line.to_string(),
                dur_ms,
                disc,
                key_on,
            });
        }
    }
    if segs.is_empty() {
        return None;
    }
    Some(Parsed { header, tail, segs })
}

/// 按 `#EXT-X-DISCONTINUITY` 把分片划成连续组（返回 `[start, end)` 区间）。
fn disc_groups(segs: &[Seg]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for i in 1..segs.len() {
        if segs[i].disc {
            out.push((start, i));
            start = i;
        }
    }
    out.push((start, segs.len()));
    out
}

/// 标签行是不是广告标记注释（非标准 EXT 注释，明确写着广告 / ad-injected 等）。
fn is_ad_marker(tag: &str) -> bool {
    if !tag.starts_with('#') || tag.starts_with("#EXT") {
        return false;
    }
    let low = tag.to_ascii_lowercase();
    [
        "ad-injected",
        "ad_injected",
        "adinsert",
        "ad-insert",
        "ad_insert",
        "ppvod-ad",
        "广告",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// 规则 1：分片标签里带广告标记注释 → 它所在的整个不连续组都是广告。
fn rule_ad_marker(segs: &[Seg], removed: &[bool]) -> Vec<usize> {
    let mut out = Vec::new();
    for (a, b) in disc_groups(segs) {
        let marked = (a..b).any(|i| !removed[i] && segs[i].tags.iter().any(|t| is_ad_marker(t)));
        if marked {
            out.extend((a..b).filter(|&i| !removed[i]));
        }
    }
    out
}

/// 规则 2：`#EXT-X-DISCONTINUITY` 夹住的短片组（1~8 段、3~35 秒、≤ 全片 10%，且外面还有足够正片）。
fn rule_discontinuity_short(segs: &[Seg], removed: &[bool], total_ms: i64) -> Vec<usize> {
    let n = segs.len();
    let groups = disc_groups(segs);
    if groups.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (a, b) in groups {
        let alive: Vec<usize> = (a..b).filter(|&i| !removed[i]).collect();
        let cnt = alive.len();
        if cnt == 0 || cnt > DISC_MAX_SEGS {
            continue;
        }
        let dur: i64 = alive.iter().map(|&i| segs[i].dur_ms).sum();
        if !(DISC_MIN_MS..=DISC_MAX_MS).contains(&dur) {
            continue;
        }
        if dur * 100 > total_ms * DISC_MAX_SHARE_PCT {
            continue;
        }
        if n.saturating_sub(cnt) < MIN_SEGS {
            continue;
        }
        out.extend(alive);
    }
    out
}

/// 规则 3：整体加密的流里，中途 `METHOD=NONE` 的少数明文段。
fn rule_key_none(segs: &[Seg], removed: &[bool]) -> Vec<usize> {
    let kept: Vec<usize> = (0..segs.len()).filter(|&i| !removed[i]).collect();
    let nk = kept.len();
    if nk < MIN_SEGS {
        return Vec::new();
    }
    let enc = kept.iter().filter(|&&i| segs[i].key_on).count();
    if enc * 100 < nk * 80 {
        return Vec::new();
    }
    let plain: Vec<usize> = kept.iter().copied().filter(|&i| !segs[i].key_on).collect();
    if plain.is_empty() || plain.len() > PLAIN_MAX_SEGS || plain.len() * 100 > nk * PLAIN_MAX_PCT {
        return Vec::new();
    }
    let plain_dur: i64 = plain.iter().map(|&i| segs[i].dur_ms).sum();
    if plain_dur > PLAIN_MAX_MS {
        return Vec::new();
    }
    // 第一个明文段之前必须已有加密段（否则只是整条流没加密 / 开头明文，不处理）
    let first = plain[0];
    if !(0..first).any(|i| !removed[i] && segs[i].key_on) {
        return Vec::new();
    }
    plain
}

/// 分片地址去掉 query / fragment 后的形式（同一素材重复出现时 query 可能带随机参数）。
fn url_no_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url).trim()
}

/// 规则 4：同一组分片地址（3~6 段、≤ 30 秒）在整条列表里重复出现 ≥ 2 次 → 都是广告（素材复用）。
fn rule_repeat_block(segs: &[Seg], removed: &[bool]) -> Vec<usize> {
    let n = segs.len();
    let tokens: Vec<&str> = segs.iter().map(|s| url_no_query(&s.url)).collect();
    let mut deleted = vec![false; n];
    for l in (REPEAT_MIN_LEN..=REPEAT_MAX_LEN).rev() {
        if n < l * 2 {
            continue;
        }
        let mut map: HashMap<String, Vec<usize>> = HashMap::new();
        for i in 0..=(n - l) {
            let blocked = (i..i + l).any(|j| removed[j] || deleted[j]);
            if blocked {
                continue;
            }
            let dur: i64 = (i..i + l).map(|j| segs[j].dur_ms).sum();
            if dur > REPEAT_MAX_MS {
                continue;
            }
            let sig = tokens[i..i + l].join("\n");
            map.entry(sig).or_default().push(i);
        }
        for (_, starts) in map {
            // 取互不重叠的出现位置
            let mut occ: Vec<usize> = Vec::new();
            for s in starts {
                if occ.last().map(|&p| s >= p + l).unwrap_or(true) {
                    occ.push(s);
                }
            }
            if occ.len() < 2 {
                continue;
            }
            for s in occ {
                for j in s..s + l {
                    deleted[j] = true;
                }
            }
        }
    }
    (0..n).filter(|&i| deleted[i] && !removed[i]).collect()
}

/// 分组键：主机 + 目录（`with_name` 时再加「文件名数字段归一成 #」的样式）。
fn dir_key(url: &str, with_name: bool) -> String {
    let noq = url_no_query(url);
    let (host, path) = match noq.find("://") {
        Some(p) => {
            let rest = &noq[p + 3..];
            match rest.find('/') {
                Some(s) => (&rest[..s], &rest[s..]),
                None => (rest, ""),
            }
        }
        None => ("", noq),
    };
    let dir = match path.rfind('/') {
        Some(p) => &path[..=p],
        None => "",
    };
    if !with_name {
        return format!("{}{}", host, dir);
    }
    let name = &path[dir.len()..];
    let mut norm = String::new();
    let mut in_digits = false;
    for ch in name.chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                norm.push('#');
                in_digits = true;
            }
        } else {
            norm.push(ch);
            in_digits = false;
        }
    }
    format!("{}{}{}", host, dir, norm)
}

/// 规则 5：按分组键聚类，主体占绝对多数时，占比很小的少数派（来自别的主机 / 目录 / 命名样式）视为广告。
fn rule_minority_group(segs: &[Seg], removed: &[bool]) -> Vec<usize> {
    let kept: Vec<usize> = (0..segs.len()).filter(|&i| !removed[i]).collect();
    let nk = kept.len();
    if nk < MIN_SEGS {
        return Vec::new();
    }
    for with_name in [true, false] {
        let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
        for &i in &kept {
            groups.entry(dir_key(&segs[i].url, with_name)).or_default().push(i);
        }
        if groups.len() < 2 || groups.len() > MINORITY_MAX_GROUPS {
            continue;
        }
        let Some((dom_key, dom)) = groups
            .iter()
            .max_by_key(|(_, v)| v.len())
            .map(|(k, v)| (k.clone(), v.clone()))
        else {
            continue;
        };
        if dom.len() * 100 < nk * MINORITY_DOMINANT_PCT {
            continue;
        }
        let dom_or_same: i64 = dom.iter().map(|&i| segs[i].dur_ms).sum();
        let mut cand: Vec<usize> = Vec::new();
        let mut cand_ms = 0i64;
        for (k, v) in &groups {
            if *k == dom_key {
                continue;
            }
            let dur: i64 = v.iter().map(|&i| segs[i].dur_ms).sum();
            if !(MINORITY_MIN_MS..=MINORITY_MAX_MS).contains(&dur) {
                continue;
            }
            if v.len() * 100 > nk * MINORITY_MAX_COUNT_PCT {
                continue;
            }
            if dur * 10 > dom_or_same {
                continue;
            }
            cand.extend(v.iter().copied());
            cand_ms += dur;
        }
        if !cand.is_empty() && cand_ms < dom_or_same {
            return cand;
        }
    }
    Vec::new()
}

/// 过滤一条 m3u8 文本。返回 (过滤后的文本, 报告)：
/// 开关不在这里检查（调用方用 `filter_if_enabled`）；未删任何段时原样返回输入文本。
/// 非点播（直播 / master 列表）/ 解析失败 / 命中比例超上限 → 原样返回。
pub fn filter_m3u8(text: &str) -> (String, FilterReport) {
    let unchanged = |total: usize| {
        (
            text.to_string(),
            FilterReport {
                total,
                ..Default::default()
            },
        )
    };
    if !text.contains("#EXTM3U") {
        return unchanged(0);
    }
    let Some(parsed) = parse(text) else {
        return unchanged(0);
    };
    let n = parsed.segs.len();
    let total_ms: i64 = parsed.segs.iter().map(|s| s.dur_ms).sum();
    // master 列表 / 非点播（直播）不处理
    if parsed.header.iter().any(|t| t.starts_with("#EXT-X-STREAM-INF")) {
        return unchanged(n);
    }
    let is_vod = parsed.tail.iter().any(|t| t.starts_with("#EXT-X-ENDLIST"))
        || parsed
            .header
            .iter()
            .any(|t| t.to_ascii_uppercase().starts_with("#EXT-X-PLAYLIST-TYPE:") && t.to_ascii_uppercase().contains("VOD"));
    if !is_vod || n < MIN_SEGS || total_ms <= 0 {
        return unchanged(n);
    }

    let segs = &parsed.segs;
    let mut removed = vec![false; n];
    let mut rem_cnt = 0usize;
    let mut rem_ms = 0i64;
    let mut rules: Vec<&'static str> = Vec::new();
    let steps: [(&'static str, Vec<usize>); 5] = [
        ("ad-marker", rule_ad_marker(segs, &removed)),
        ("discontinuity", rule_discontinuity_short(segs, &removed, total_ms)),
        ("key-none", rule_key_none(segs, &removed)),
        ("repeat-block", rule_repeat_block(segs, &removed)),
        ("minority-group", rule_minority_group(segs, &removed)),
    ];
    for (name, cand) in steps {
        // 去重 + 过滤已删
        let mut seen = vec![false; n];
        let mut uniq: Vec<usize> = Vec::new();
        for i in cand {
            if i < n && !removed[i] && !seen[i] {
                seen[i] = true;
                uniq.push(i);
            }
        }
        if uniq.is_empty() {
            continue;
        }
        let c = uniq.len();
        let d: i64 = uniq.iter().map(|&i| segs[i].dur_ms).sum();
        // 累计上限：任何一条规则让删除数超过 25% 或删除时长超过 20% 就整条放弃（宁可漏不可误删）
        if (rem_cnt + c) * 100 > n * MAX_REMOVED_COUNT_PCT {
            continue;
        }
        if (rem_ms + d) * 100 > total_ms * MAX_REMOVED_DUR_PCT {
            continue;
        }
        for &i in &uniq {
            removed[i] = true;
        }
        rem_cnt += c;
        rem_ms += d;
        if !rules.contains(&name) {
            rules.push(name);
        }
    }
    if rem_cnt == 0 {
        return unchanged(n);
    }

    // 重建列表：头（MEDIA-SEQUENCE 按删掉的开头段数顺延）+ 保留分片 + 尾
    let mut lead_removed = 0usize;
    while lead_removed < n && removed[lead_removed] {
        lead_removed += 1;
    }
    let mut out = String::with_capacity(text.len());
    for h in &parsed.header {
        if lead_removed > 0 {
            if let Some(rest) = h.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                if let Ok(v) = rest.trim().parse::<u64>() {
                    out.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{}\n", v + lead_removed as u64));
                    continue;
                }
            }
        }
        out.push_str(h);
        out.push('\n');
    }
    for i in 0..n {
        if removed[i] {
            continue;
        }
        for t in &segs[i].tags {
            out.push_str(t);
            out.push('\n');
        }
        out.push_str(&segs[i].url);
        out.push('\n');
    }
    for t in &parsed.tail {
        out.push_str(t);
        out.push('\n');
    }
    (
        out,
        FilterReport {
            total: n,
            removed: rem_cnt,
            removed_ms: rem_ms,
            total_ms,
            rules,
        },
    )
}

/// 按当前开关处理 m3u8 文本：开关开 → 过滤（有删除时写日志）；关闭 / 无命中 → 原样返回。
pub fn filter_if_enabled(text: &str) -> String {
    if !enabled() {
        return text.to_string();
    }
    let (out, rep) = filter_m3u8(text);
    if rep.removed > 0 {
        tracing::info!(
            "[adfilter] 已过滤广告分片 {}/{} 段（共 {} 秒，规则：{}）",
            rep.removed,
            rep.total,
            rep.removed_ms / 1000,
            rep.rules.join("+")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个 6 秒一段的正片列表；`ad` 指定要插进去的广告分片（url, 时长秒）。
    fn content_list(n: usize, prefix: &str) -> String {
        let mut s = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:100\n");
        for i in 0..n {
            s.push_str(&format!("#EXTINF:6.000000,\n{}{:04}.ts\n", prefix, i));
        }
        s.push_str("#EXT-X-ENDLIST\n");
        s
    }

    #[test]
    fn discontinuity_ad_group_is_removed_and_sequence_kept() {
        // 120 段正片（12 分钟）中间插一段 5 段 × 4 秒的广告，前后各一个 DISCONTINUITY
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:7\n");
        for i in 0..60 {
            m.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-DISCONTINUITY\n");
        for i in 0..5 {
            m.push_str(&format!("#EXTINF:4.000000,\nad/{:02}.ts\n", i));
        }
        m.push_str("#EXT-X-DISCONTINUITY\n");
        for i in 60..120 {
            m.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.total, 125);
        assert_eq!(rep.removed, 5);
        assert_eq!(rep.removed_ms, 20_000);
        assert!(rep.rules.contains(&"discontinuity"), "{:?}", rep.rules);
        assert!(!out.contains("ad/"), "广告分片应全部删掉");
        assert!(!out.contains("EXTINF:4.000000"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 120);
        assert!(out.contains("#EXT-X-MEDIA-SEQUENCE:7\n"), "开头没删段，序号不变");
        assert!(out.contains("#EXT-X-ENDLIST\n"));
        // 后面那段正片前仍保留不连续点（时间戳重置）
        assert_eq!(out.matches("#EXT-X-DISCONTINUITY\n").count(), 1);
    }

    #[test]
    fn preroll_discontinuity_group_removed_and_media_sequence_shifted() {
        // 片头广告在前 4 段，随后一个 DISCONTINUITY 接正片；MEDIA-SEQUENCE 要顺延 4
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:100\n");
        for i in 0..4 {
            m.push_str(&format!("#EXTINF:5.000000,\nhttps://ad.example/preroll{}.ts\n", i));
        }
        m.push_str("#EXT-X-DISCONTINUITY\n");
        for i in 0..80 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.example/main/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 4);
        assert!(!out.contains("preroll"));
        assert!(out.contains("#EXT-X-MEDIA-SEQUENCE:104\n"), "{}", out.lines().take(6).collect::<Vec<_>>().join("|"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 80);
    }

    #[test]
    fn minority_dir_and_host_ads_removed_without_discontinuity() {
        // 正片 100 段同一目录；4 段广告来自另一主机、没有 DISCONTINUITY
        let mut m = content_list(100, "https://cdn.example/20260101/video/seg_");
        m = m.replace("#EXT-X-ENDLIST\n", "");
        for i in 0..4 {
            m.push_str(&format!("#EXTINF:5.000000,\nhttps://ads.other.example/adv/a{:02}.ts\n", i));
        }
        for i in 100..140 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.example/20260101/video/seg_{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 4, "{:?}", rep);
        assert!(rep.rules.contains(&"minority-group"), "{:?}", rep.rules);
        assert!(!out.contains("ads.other.example"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 140);
    }

    #[test]
    fn same_dir_differently_named_ads_removed_by_name_pattern() {
        // 广告和正片同主机同目录，但文件名样式不同（ad_01.ts vs seg_0001.ts）
        let mut m = content_list(100, "https://cdn.example/v/seg_");
        m = m.replace("#EXT-X-ENDLIST\n", "");
        for i in 0..4 {
            m.push_str(&format!("#EXTINF:4.000000,\nhttps://cdn.example/v/ad_{:02}.ts\n", i));
        }
        for i in 100..160 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.example/v/seg_{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 4, "{:?}", rep);
        assert!(!out.contains("ad_"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 160);
    }

    #[test]
    fn repeated_ad_block_removed_at_every_occurrence() {
        // 同一 4 段广告（每条 5 秒）出现两次（片中 + 片尾）
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n");
        let ad = |s: &mut String| {
            for i in 0..4 {
                s.push_str(&format!("#EXTINF:5.000000,\nhttps://ads.x/loop_{}.ts\n", i));
            }
        };
        for i in 0..40 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        ad(&mut m);
        for i in 40..90 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        ad(&mut m);
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 8, "{:?}", rep);
        assert!(rep.rules.contains(&"repeat-block"), "{:?}", rep.rules);
        assert!(!out.contains("loop_"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 90);
    }

    #[test]
    fn key_none_plain_segments_removed_in_encrypted_stream() {
        // 加密流里 4 段明文（METHOD=NONE），随后恢复 AES-128
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.x/key.bin\"\n");
        for i in 0..50 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-KEY:METHOD=NONE\n");
        for i in 0..4 {
            m.push_str(&format!("#EXTINF:5.000000,\nhttps://cdn.x/v/plain{}.ts\n", i));
        }
        m.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.x/key.bin\"\n");
        for i in 50..100 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 4, "{:?}", rep);
        assert!(rep.rules.contains(&"key-none"), "{:?}", rep.rules);
        assert!(!out.contains("plain"));
        assert!(!out.contains("METHOD=NONE"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 100);
    }

    #[test]
    fn ad_marker_comment_deletes_its_group_even_if_short() {
        // 带 `# ppvod-ad-injected` 注释的组（只有 1 段 2 秒，达不到时长门槛）也删掉
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n");
        for i in 0..60 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-DISCONTINUITY\n# ppvod-ad-injected\n#EXTINF:2.000000,\nhttps://cdn.x/v/promo.ts\n#EXT-X-DISCONTINUITY\n");
        for i in 60..100 {
            m.push_str(&format!("#EXTINF:6.000000,\nhttps://cdn.x/v/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 1, "{:?}", rep);
        assert!(rep.rules.contains(&"ad-marker"), "{:?}", rep.rules);
        assert!(!out.contains("promo.ts") && !out.contains("ppvod-ad-injected"));
        assert_eq!(out.matches("#EXTINF:6.000000").count(), 100);
    }

    #[test]
    fn live_master_and_short_lists_are_left_untouched() {
        // 直播（无 ENDLIST、无 VOD 类型）即使有不连续点也不动
        let mut live = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:1\n");
        for i in 0..30 {
            live.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        live.push_str("#EXT-X-DISCONTINUITY\n#EXTINF:4.000000,\nad/1.ts\n");
        let (out, rep) = filter_m3u8(&live);
        assert_eq!(rep.removed, 0);
        assert_eq!(out, live);
        // master 列表不动
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nlow/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1600000\nhigh/index.m3u8\n";
        let (out, rep) = filter_m3u8(master);
        assert_eq!(rep.removed, 0);
        assert_eq!(out, master);
        // 不连续组占全片比例过大（短片里的长插播）→ 不删
        let mut clip = String::from("#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n");
        for i in 0..10 {
            clip.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        clip.push_str("#EXT-X-DISCONTINUITY\n");
        for i in 0..5 {
            clip.push_str(&format!("#EXTINF:5.000000,\nad/{:02}.ts\n", i));
        }
        clip.push_str("#EXT-X-ENDLIST\n");
        let (out, rep) = filter_m3u8(&clip);
        assert_eq!(rep.removed, 0, "25 秒广告在 85 秒片子里占 29%，必须放弃");
        assert_eq!(out, clip);
    }

    #[test]
    fn normal_vod_without_ads_is_byte_identical() {
        let m = content_list(50, "https://cdn.example/v/seg");
        let (out, rep) = filter_m3u8(&m);
        assert_eq!(rep.removed, 0);
        assert_eq!(out, m);
    }

    #[test]
    fn global_cap_keeps_majority_content() {
        // 两段不连续广告组合计 60 秒，在 10 分钟片子里占 10% 可删；把正片缩到 4 分钟（10%→20% 边界）
        // 这里验证累计上限：删除时长不得超过 20%
        let mut m = String::from("#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:6\n");
        for i in 0..40 {
            m.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        // 三个 30 秒广告组（各 6 段 × 5 秒）→ 合计 90 秒 / 全片 330 秒 = 27% > 20%：最多只能吃到上限内
        for g in 0..3 {
            m.push_str("#EXT-X-DISCONTINUITY\n");
            for i in 0..6 {
                m.push_str(&format!("#EXTINF:5.000000,\nad{}/{}.ts\n", g, i));
            }
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let (_, rep) = filter_m3u8(&m);
        assert!(rep.removed_ms * 100 <= rep.total_ms * MAX_REMOVED_DUR_PCT, "{:?}", rep);
        assert!(rep.removed < 18, "不能把三段全删光（超上限的要放弃）：{:?}", rep);
    }

    #[test]
    fn filter_if_enabled_respects_switch() {
        // 全局开关是进程级状态：测试里切换后要还原，避免影响其它用例
        let mut m = String::from("#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n");
        for i in 0..30 {
            m.push_str(&format!("#EXTINF:6.000000,\nmain/{:04}.ts\n", i));
        }
        m.push_str("#EXT-X-DISCONTINUITY\n");
        for i in 0..4 {
            m.push_str(&format!("#EXTINF:5.000000,\nad/{}.ts\n", i));
        }
        m.push_str("#EXT-X-ENDLIST\n");
        let was = enabled();
        set_enabled(false);
        assert_eq!(filter_if_enabled(&m), m);
        set_enabled(true);
        let out = filter_if_enabled(&m);
        assert!(!out.contains("ad/"));
        set_enabled(was);
        // 默认开启
        assert!(enabled());
    }
}
