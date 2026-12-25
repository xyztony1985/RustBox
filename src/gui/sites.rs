//! 点播频道（= 配置里的站点）的显示名解析、标签统计、筛选与排序。
//!
//! 全部为纯函数，方便单元测试；界面层只负责绘制。

use std::collections::HashMap;

use crate::config::Site;

/// 站点显示信息：去掉 `[延迟|标签]` 前缀后的名称与标签。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SiteLabel {
    pub name: String,
    pub tag: String,
}

/// 解析形如 `[80ms|我的] 索尼资源` 的站名。
/// 规则：以 `[` 开头、方括号内含 `|`、且 `]` 之后还有非空名称 → 取 `|` 到 `]` 之间为标签、`]` 之后为名称；
/// 其余情况原样返回（标签为空）。
pub fn split_site_name(raw: &str) -> SiteLabel {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let inner = &rest[..end];
            if let Some((_, tag)) = inner.split_once('|') {
                let name = rest[end + 1..].trim();
                if !name.is_empty() {
                    return SiteLabel {
                        name: name.to_string(),
                        tag: tag.trim().to_string(),
                    };
                }
            }
        }
    }
    SiteLabel {
        name: s.to_string(),
        tag: String::new(),
    }
}

/// 单个频道的测速状态。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProbeState {
    Pending,
    Ok(u32),
    Fail,
}

/// 频道列表排序方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SortMode {
    /// 实测响应时间由短到长（默认）
    #[default]
    Latency,
    /// 配置里的原始顺序
    Default,
}

/// 标签的展示写法：URL 形式的标签（如 `https://clun.top/fun.json`）只保留域名 `clun.top`。
pub fn clean_tag(tag: &str) -> String {
    let t = tag.trim();
    for p in ["https://", "http://"] {
        if let Some(rest) = t.strip_prefix(p) {
            let host = rest.split('/').next().unwrap_or(rest);
            if !host.is_empty() {
                return host.to_string();
            }
        }
    }
    t.to_string()
}

/// 统计所有标签（按展示写法归并）：按出现次数降序，次数相同按首次出现顺序。
pub fn tags_of(labels: &[SiteLabel]) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for l in labels {
        let t = clean_tag(&l.tag);
        if t.is_empty() {
            continue;
        }
        match counts.iter_mut().find(|(x, _)| x == &t) {
            Some((_, n)) => *n += 1,
            None => counts.push((t, 1)),
        }
    }
    // 稳定排序：次数降序，同次数保持首次出现顺序
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    counts.into_iter().map(|(t, _)| t).collect()
}

/// 按筛选条件与排序方式得到要显示的频道下标（`sites` 下标）。
/// - `filter`：名称 / 标签 / 原始站名的子串匹配（不区分大小写）
/// - `tag`：标签精确匹配，空串 = 不限
/// - `sort`：`Latency` 时 `Ok(ms)` 升序 → 未测 → 失败；稳定排序
pub fn channel_order(
    sites: &[Site],
    labels: &[SiteLabel],
    probes: &HashMap<String, ProbeState>,
    filter: &str,
    tag: &str,
    sort: SortMode,
) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<usize> = Vec::new();
    for (i, s) in sites.iter().enumerate() {
        let label = labels.get(i);
        let tag_ok = tag.is_empty()
            || label
                .map(|l| l.tag == tag || clean_tag(&l.tag) == tag)
                .unwrap_or(false);
        if !tag_ok {
            continue;
        }
        if !needle.is_empty() {
            let name = label.map(|l| l.name.as_str()).unwrap_or("");
            let ltag = label.map(|l| l.tag.as_str()).unwrap_or("");
            let hit = name.to_lowercase().contains(&needle)
                || ltag.to_lowercase().contains(&needle)
                || clean_tag(ltag).to_lowercase().contains(&needle)
                || s.name.to_lowercase().contains(&needle);
            if !hit {
                continue;
            }
        }
        out.push(i);
    }
    if sort == SortMode::Latency {
        out.sort_by_key(|&i| {
            let st = probes
                .get(&sites[i].key)
                .copied()
                .unwrap_or(ProbeState::Pending);
            match st {
                ProbeState::Ok(ms) => (0u8, ms),
                ProbeState::Pending => (1u8, 0),
                ProbeState::Fail => (2u8, 0),
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(key: &str, name: &str) -> Site {
        Site {
            key: key.to_string(),
            name: name.to_string(),
            group: String::new(),
            kind: crate::config::SiteKind::HttpCms,
            supported: true,
            reason: String::new(),
            api: format!("https://{key}.example/api.php/provide/vod/"),
            searchable: true,
            quick_search: false,
            filterable: true,
            hide: false,
            ext: Vec::new(),
            index: 0,
        }
    }

    #[test]
    fn split_real_names() {
        assert_eq!(
            split_site_name("[80ms|我的] 索尼资源"),
            SiteLabel { name: "索尼资源".into(), tag: "我的".into() }
        );
        assert_eq!(
            split_site_name("[672ms|直播] 🐝索尼资源"),
            SiteLabel { name: "🐝索尼资源".into(), tag: "直播".into() }
        );
        assert_eq!(
            split_site_name("[153ms|https://clun.top/fun.json] 奶香 | 采集"),
            SiteLabel { name: "奶香 | 采集".into(), tag: "https://clun.top/fun.json".into() }
        );
    }

    #[test]
    fn split_edge_cases() {
        // 普通名称原样返回
        assert_eq!(
            split_site_name("Apple 测试站"),
            SiteLabel { name: "Apple 测试站".into(), tag: String::new() }
        );
        // 标签为空
        assert_eq!(
            split_site_name("[12ms|] 演示站"),
            SiteLabel { name: "演示站".into(), tag: String::new() }
        );
        // 方括号里没有竖线：不当成标签
        assert_eq!(
            split_site_name("[电影] 演示站"),
            SiteLabel { name: "[电影] 演示站".into(), tag: String::new() }
        );
        // `]` 后面没有名称：原样返回
        assert_eq!(
            split_site_name("[12ms|我的]"),
            SiteLabel { name: "[12ms|我的]".into(), tag: String::new() }
        );
        // 前后空白
        assert_eq!(
            split_site_name("  [96ms|vv] 影视 • 360  "),
            SiteLabel { name: "影视 • 360".into(), tag: "vv".into() }
        );
    }

    #[test]
    fn tags_sorted_by_count_then_first_seen() {
        let labels = vec![
            SiteLabel { name: "a".into(), tag: "apple".into() },
            SiteLabel { name: "b".into(), tag: "我的".into() },
            SiteLabel { name: "c".into(), tag: "".into() },
            SiteLabel { name: "d".into(), tag: "我的".into() },
            SiteLabel { name: "e".into(), tag: "apple".into() },
            SiteLabel { name: "f".into(), tag: "vv".into() },
            SiteLabel { name: "g".into(), tag: "我的".into() },
        ];
        assert_eq!(tags_of(&labels), vec!["我的", "apple", "vv"]);
        assert!(tags_of(&[]).is_empty());
    }

    fn demo() -> (Vec<Site>, Vec<SiteLabel>, HashMap<String, ProbeState>) {
        let raws = [
            ("s_a", "[999ms|我的] 甲站"),
            ("s_b", "[1ms|apple] 乙站"),
            ("s_c", "[50ms|我的] 丙站"),
            ("s_d", "[2ms|vv] 丁站"),
            ("s_e", "[3ms|apple] 戊站"),
        ];
        let sites: Vec<Site> = raws.iter().map(|(k, n)| site(k, n)).collect();
        let labels: Vec<SiteLabel> = raws.iter().map(|(_, n)| split_site_name(n)).collect();
        let mut probes = HashMap::new();
        probes.insert("s_a".to_string(), ProbeState::Ok(320));
        // s_b 未测
        probes.insert("s_c".to_string(), ProbeState::Ok(80));
        probes.insert("s_d".to_string(), ProbeState::Fail);
        probes.insert("s_e".to_string(), ProbeState::Ok(80));
        (sites, labels, probes)
    }

    #[test]
    fn latency_sort_ok_asc_pending_fail_stable() {
        let (sites, labels, probes) = demo();
        let ord = channel_order(&sites, &labels, &probes, "", "", SortMode::Latency);
        // 80ms 的丙(c) 与 戊(e) 保持原顺序 c 在 e 前；再 320ms 甲(a)；未测 乙(b)；失败 丁(d)
        assert_eq!(ord, vec![2, 4, 0, 1, 3]);
    }

    #[test]
    fn default_sort_keeps_config_order() {
        let (sites, labels, probes) = demo();
        let ord = channel_order(&sites, &labels, &probes, "", "", SortMode::Default);
        assert_eq!(ord, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn filter_by_text_name_or_tag() {
        let (sites, labels, probes) = demo();
        // 命中显示名
        let ord = channel_order(&sites, &labels, &probes, "丁", "", SortMode::Latency);
        assert_eq!(ord, vec![3]);
        // 命中标签（不区分大小写）
        let ord = channel_order(&sites, &labels, &probes, "APPLE", "", SortMode::Latency);
        assert_eq!(ord, vec![4, 1]); // 80ms 的戊(e) 排在未测的乙(b) 前
        // 命中原始站名里的前缀
        let ord = channel_order(&sites, &labels, &probes, "999ms", "", SortMode::Latency);
        assert_eq!(ord, vec![0]);
        // 没有命中
        let ord = channel_order(&sites, &labels, &probes, "不存在的频道", "", SortMode::Latency);
        assert!(ord.is_empty());
    }

    #[test]
    fn tag_url_is_shown_as_host_and_still_filters() {
        assert_eq!(clean_tag("https://clun.top/fun.json"), "clun.top");
        assert_eq!(clean_tag("http://a.b/c"), "a.b");
        assert_eq!(clean_tag("我的"), "我的");
        let labels = vec![
            SiteLabel { name: "甲".into(), tag: "https://clun.top/fun.json".into() },
            SiteLabel { name: "乙".into(), tag: "clun.top".into() },
            SiteLabel { name: "丙".into(), tag: "我的".into() },
        ];
        // 两种写法归并成同一个展示标签 clun.top，出现 2 次排在前面
        assert_eq!(tags_of(&labels), vec!["clun.top", "我的"]);
        let sites: Vec<Site> = ["s1", "s2", "s3"].iter().map(|k| site(k, "x")).collect();
        let probes = HashMap::new();
        let ord = channel_order(&sites, &labels, &probes, "", "clun.top", SortMode::Default);
        assert_eq!(ord, vec![0, 1]);
        let ord = channel_order(&sites, &labels, &probes, "clun", "", SortMode::Default);
        assert_eq!(ord, vec![0, 1]);
    }

    #[test]
    fn filter_by_tag_and_combined_with_text() {
        let (sites, labels, probes) = demo();
        let ord = channel_order(&sites, &labels, &probes, "", "我的", SortMode::Latency);
        assert_eq!(ord, vec![2, 0]);
        let ord = channel_order(&sites, &labels, &probes, "甲", "我的", SortMode::Latency);
        assert_eq!(ord, vec![0]);
        let ord = channel_order(&sites, &labels, &probes, "甲", "apple", SortMode::Latency);
        assert!(ord.is_empty(), "文本与标签是「与」关系");
    }
}
