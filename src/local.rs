//! 本地视频（v0.3.53）：「本地」页的数据模型与纯逻辑——扫描文件夹、搜索过滤、高亮分段、
//! 未分组列表 / 文件夹列表的去重与上限。全部为纯函数 / 小数据操作，便于单测（不碰 GUI）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 单个文件夹最多收录的视频数
pub const LOCAL_SCAN_CAP: usize = 500;
/// 扫描时最多访问的目录项（防止超大目录把界面卡住）
pub const LOCAL_WALK_CAP: usize = 20_000;
/// 「未分组」（单独打开 / 拖入）文件上限（最新在前）
pub const LOCAL_FILES_CAP: usize = 200;
/// 已添加的文件夹上限
pub const LOCAL_FOLDERS_CAP: usize = 30;

/// 支持的本地视频扩展名（小写，不含点）
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mkv", "avi", "mov", "wmv", "flv", "webm", "ts", "m2ts", "mts", "mpg", "mpeg",
    "rmvb", "rm", "3gp", "vob", "ogv", "asf", "f4v", "divx",
];

/// 未分组本地视频（持久化到 native.json 的 local_files）
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LocalFile {
    pub path: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
}

/// 已添加的本地文件夹（持久化到 native.json 的 local_folders）
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LocalFolder {
    pub path: String,
    #[serde(default)]
    pub name: String,
}

/// 本地页列表里的一行（分组 + 搜索过滤后的结果）
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// 是否来自「未分组」（可单独 × 移出）；文件夹分组里的行只读（内容跟着磁盘变）
    pub ungrouped: bool,
}

impl Entry {
    pub fn from_file(f: &LocalFile, ungrouped: bool) -> Self {
        let name = if f.name.trim().is_empty() {
            file_name_of(Path::new(&f.path))
        } else {
            f.name.clone()
        };
        Self {
            path: f.path.clone(),
            name,
            size: f.size,
            ungrouped,
        }
    }
}

/// 扩展名是否视频（不区分大小写）
pub fn is_video_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// 文件名（带扩展名）
pub fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// 文件夹显示名：末尾目录名（根目录如 `D:\` 则退回完整路径）
pub fn folder_name_of(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// 一个已存在的视频文件的条目（不存在 / 不是文件 → None）
pub fn file_entry(path: &str) -> Option<LocalFile> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(LocalFile {
        path: path.to_string(),
        name: file_name_of(p),
        size: meta.len(),
    })
}

fn rel_lower(p: &Path, root: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().to_lowercase()
}

/// 递归扫描文件夹内的视频文件（跳过隐藏目录 / 不跟随符号链接目录；最多 `LOCAL_SCAN_CAP` 个视频、
/// 最多访问 `LOCAL_WALK_CAP` 个目录项）。结果按相对路径（不区分大小写）排序；目录不存在返回空表。
pub fn scan_folder(root: &Path) -> Vec<LocalFile> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut visited = 0usize;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd {
            if visited >= LOCAL_WALK_CAP || files.len() >= LOCAL_SCAN_CAP {
                break;
            }
            visited += 1;
            let Ok(e) = e else { continue };
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let p = e.path();
            // file_type 不跟随符号链接：目录链接不进入（避免环路）；普通文件 / 文件链接照收
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                stack.push(p);
            } else if is_video_ext(&p) {
                let is_file = std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false);
                if is_file {
                    files.push(p);
                }
            }
        }
        if visited >= LOCAL_WALK_CAP || files.len() >= LOCAL_SCAN_CAP {
            break;
        }
    }
    files.sort_by(|a, b| rel_lower(a, root).cmp(&rel_lower(b, root)));
    files.truncate(LOCAL_SCAN_CAP);
    files
        .into_iter()
        .filter_map(|p| file_entry(&p.to_string_lossy()))
        .collect()
}

fn norm_cmp_key(s: &str) -> String {
    s.trim()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

/// 路径比较（Windows 语义：忽略大小写与末尾分隔符）
pub fn same_path(a: &str, b: &str) -> bool {
    norm_cmp_key(a) == norm_cmp_key(b)
}

/// 往「未分组」列表加一个文件：去重（已存在返回 false）；新加的放最前，超过上限裁掉最旧的。
pub fn push_ungrouped(list: &mut Vec<LocalFile>, f: LocalFile) -> bool {
    if f.path.trim().is_empty() {
        return false;
    }
    if list.iter().any(|x| same_path(&x.path, &f.path)) {
        return false;
    }
    list.insert(0, f);
    if list.len() > LOCAL_FILES_CAP {
        list.truncate(LOCAL_FILES_CAP);
    }
    true
}

/// 往文件夹列表加一个文件夹：去重 / 上限（返回 false 表示已存在或已满）。
pub fn push_folder(list: &mut Vec<LocalFolder>, path: &str) -> bool {
    let p = path.trim();
    if p.is_empty() {
        return false;
    }
    if list.iter().any(|x| same_path(&x.path, p)) {
        return false;
    }
    if list.len() >= LOCAL_FOLDERS_CAP {
        return false;
    }
    list.push(LocalFolder {
        path: p.to_string(),
        name: folder_name_of(Path::new(p)),
    });
    true
}

/// 搜索词拆分：按空白分词并转小写（空串 → 空表）
pub fn query_terms(q: &str) -> Vec<String> {
    q.split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// 搜索过滤：所有词都出现在文件名或所在路径中（不区分大小写，多词 AND）；空查询返回全部。
pub fn filter_entries(entries: &[Entry], q: &str) -> Vec<Entry> {
    let terms = query_terms(q);
    if terms.is_empty() {
        return entries.to_vec();
    }
    entries
        .iter()
        .filter(|e| {
            let name = e.name.to_lowercase();
            let path = e.path.to_lowercase();
            terms
                .iter()
                .all(|t| name.contains(t.as_str()) || path.contains(t.as_str()))
        })
        .cloned()
        .collect()
}

/// 高亮分段：把 `text` 按 `terms`（已小写）拆成 `[(片段, 是否命中)]`。
/// 匹配按 ASCII 不区分大小写（中文不受影响）；相邻同状态的字符合并成一段。
pub fn hl_spans(text: &str, terms: &[String]) -> Vec<(String, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    let low = text.to_ascii_lowercase();
    let mut hit = vec![false; text.len()];
    for t in terms {
        if t.is_empty() {
            continue;
        }
        let tl = t.to_ascii_lowercase();
        let mut from = 0usize;
        while let Some(i) = low[from..].find(&tl) {
            let s = from + i;
            let e = s + tl.len();
            for h in &mut hit[s..e] {
                *h = true;
            }
            from = e;
        }
    }
    let mut out: Vec<(String, bool)> = Vec::new();
    for (i, ch) in text.char_indices() {
        let h = hit[i];
        match out.last_mut() {
            Some((s, last)) if *last == h => s.push(ch),
            _ => out.push((ch.to_string(), h)),
        }
    }
    out
}

/// 本地视频的续播进度记录键（与点播的 `site|id|ep` 键区分开）
pub fn resume_key(path: &str) -> String {
    format!("local|{}", path)
}

/// 文件大小的人读文本（B / KB / MB / GB，保留 1 位小数）；0 → 空串
pub fn fmt_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{} B", bytes)
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    fn tmp_dir(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!(
            "rustbox-local-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(name: &str, path: &str) -> Entry {
        Entry {
            path: path.to_string(),
            name: name.to_string(),
            size: 1,
            ungrouped: false,
        }
    }

    #[test]
    fn video_ext_detection_is_case_insensitive() {
        for p in ["a.mp4", "b.MKV", "c.M2ts", "d.webm", "e.TS", "f.AVI"] {
            assert!(is_video_ext(Path::new(p)), "{p}");
        }
        for p in ["a.txt", "b.jpg", "c.mp3", "d.srt", "noext", "e.mp4.part"] {
            assert!(!is_video_ext(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn scan_folder_finds_nested_videos_sorted_and_skips_hidden_and_other_files() {
        let root = tmp_dir("scan");
        std::fs::write(root.join("b.TS"), b"1").unwrap();
        std::fs::write(root.join("a.mp4"), b"12").unwrap();
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub").join("C.mkv"), b"123").unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".hidden").join("h.mp4"), b"x").unwrap();

        let got = scan_folder(&root);
        let names: Vec<&str> = got.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["a.mp4", "b.TS", "C.mkv"], "relative-name order, hidden dir skipped");
        assert_eq!(got[0].size, 2);
        assert!(got.iter().all(|f| Path::new(&f.path).is_file()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_folder_missing_dir_is_empty() {
        let root = tmp_dir("missing");
        let gone = root.join("nope");
        assert!(scan_folder(&gone).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn push_ungrouped_dedups_and_keeps_newest_first_with_cap() {
        let mut list: Vec<LocalFile> = Vec::new();
        let mk = |p: &str| LocalFile {
            path: p.to_string(),
            name: file_name_of(Path::new(p)),
            size: 0,
        };
        assert!(push_ungrouped(&mut list, mk(r"D:\Movies\A.mp4")));
        assert!(!push_ungrouped(&mut list, mk(r"d:\movies\a.MP4")), "same path case-insensitive");
        assert!(push_ungrouped(&mut list, mk(r"E:\B.mkv")));
        assert_eq!(list[0].path, r"E:\B.mkv", "newest first");
        assert_eq!(list.len(), 2);
        // 上限
        let mut big: Vec<LocalFile> = Vec::new();
        for i in 0..(LOCAL_FILES_CAP + 5) {
            assert!(push_ungrouped(&mut big, mk(&format!(r"D:\v\f{}.mp4", i))));
        }
        assert_eq!(big.len(), LOCAL_FILES_CAP);
        assert_eq!(big[0].path, format!(r"D:\v\f{}.mp4", LOCAL_FILES_CAP + 4));
    }

    #[test]
    fn push_folder_dedups_and_caps() {
        let mut list: Vec<LocalFolder> = Vec::new();
        assert!(push_folder(&mut list, r"D:\Movies"));
        assert!(!push_folder(&mut list, r"d:\movies\"), "trailing slash + case");
        assert!(push_folder(&mut list, r"E:\Videos\测试"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].name, "测试");
        for i in 0..100 {
            push_folder(&mut list, &format!(r"F:\dir{}", i));
        }
        assert_eq!(list.len(), LOCAL_FOLDERS_CAP);
    }

    #[test]
    fn filter_entries_requires_all_terms_in_name_or_path_case_insensitive() {
        let es = vec![
            entry("流浪地球2.2023.2160p.mp4", r"D:\Movies\科幻\流浪地球2.2023.2160p.mp4"),
            entry("测试视频.mkv", r"E:\Videos\测试\测试视频.mkv"),
            entry("Holiday.MOV", r"F:\Clips\Holiday.MOV"),
        ];
        let names = |q: &str| -> Vec<String> {
            filter_entries(&es, q).into_iter().map(|e| e.name).collect()
        };
        assert_eq!(names("").len(), 3, "empty query returns all");
        assert_eq!(names("   ").len(), 3);
        assert_eq!(names("流浪"), vec!["流浪地球2.2023.2160p.mp4"]);
        assert_eq!(names("holiday"), vec!["Holiday.MOV"], "case-insensitive");
        assert_eq!(names("e:\\videos"), vec!["测试视频.mkv"], "matches path");
        assert_eq!(names("测试 mkv"), vec!["测试视频.mkv"], "space separated AND");
        assert_eq!(names("测试 mp4").len(), 0, "all terms must match");
        assert!(names("不存在").is_empty());
    }

    #[test]
    fn hl_spans_marks_matched_parts_and_merges_runs() {
        let t = |s: &str| query_terms(s);
        let spans = hl_spans("流浪地球2.2023.mp4", &t("流浪"));
        assert_eq!(spans, vec![("流浪".to_string(), true), ("地球2.2023.mp4".to_string(), false)]);
        // ASCII 大小写不敏感
        let spans = hl_spans("Holiday.MOV", &t("day"));
        assert_eq!(spans, vec![("Holi".to_string(), false), ("day".to_string(), true), (".MOV".to_string(), false)]);
        // 多词 + 连续命中合并
        let spans = hl_spans("ab测试cd", &t("ab 测试"));
        assert_eq!(spans, vec![("ab测试".to_string(), true), ("cd".to_string(), false)]);
        // 无命中 / 空词
        assert_eq!(hl_spans("abc", &t("zzz")), vec![("abc".to_string(), false)]);
        assert_eq!(hl_spans("abc", &Vec::<String>::new()), vec![("abc".to_string(), false)]);
        assert!(hl_spans("", &t("a")).is_empty());
    }

    #[test]
    fn fmt_size_is_human_readable() {
        assert_eq!(fmt_size(0), "");
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(2048), "2 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(fmt_size(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn resume_key_is_distinct_from_vod_keys() {
        let k = resume_key(r"D:\Movies\a.mp4");
        assert!(k.starts_with("local|"));
        assert_eq!(k.matches('|').count(), 1, "only one separator so it cannot look like site|id|ep");
    }
}
