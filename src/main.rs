//! RustBox —— TVBox 兼容的影视聚合 / 直播 / 播放客户端（Rust 实现）
//!
//! v0.3 起更名 RustBox：默认以原生窗口运行（egui 自绘界面 + libmpv 嵌入播放）；
//! 加 `--web` 可回到 v0.1 的「本地 HTTP 服务 + 浏览器」模式，供局域网里的电视/手机访问。

mod cache;
mod castrelay;
mod cms;
mod config;
mod dlna;
mod error;
mod gui;
mod httpc;
mod live;
mod mpv;
mod parse;
mod proxy;
mod server;
mod util;
mod win;

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use crate::config::ConfigSource;
use crate::server::AppState;

#[derive(Parser, Debug)]
#[command(
    name = "rustbox",
    version,
    about = "RustBox：TVBox 兼容的影视聚合 / 直播客户端（Rust 原生窗口）"
)]
struct Cli {
    /// 监听端口（仅 --web 模式使用）
    #[arg(short, long, default_value_t = 9527)]
    port: u16,
    /// 监听地址（仅 --web 模式使用；0.0.0.0 允许局域网里的电视/手机访问）
    #[arg(short = 'H', long, default_value = "0.0.0.0")]
    host: String,
    /// 配置来源：http(s) 订阅地址 或 本地 JSON 文件路径（不传则沿用上次保存的配置）
    #[arg(short, long)]
    config: Option<String>,
    /// 数据目录（保存当前配置来源、配置缓存、收藏与历史）
    #[arg(long, default_value = "data")]
    data_dir: PathBuf,
    /// 以浏览器/HTTP 服务模式运行（v0.1 行为，局域网设备可用浏览器访问）
    #[arg(long)]
    web: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// 只加载并检查配置（不启动界面/服务）
    Probe {
        /// 配置地址（URL 或本地文件）
        config: String,
    },
}

fn print_banner(host: &str, port: u16, state: &AppState) {
    let ip = util::local_ip().unwrap_or_else(|| "127.0.0.1".to_string());
    println!();
    println!("  RustBox v{} 已启动（浏览器模式）", env!("CARGO_PKG_VERSION"));
    println!("  ─────────────────────────────────────────────");
    println!("  本机访问 : http://127.0.0.1:{}", port);
    if host == "0.0.0.0" || host == "::" {
        println!("  电视访问 : http://{}:{}   (需在同一局域网)", ip, port);
    }
    let meta = state.meta.read().unwrap().clone();
    match &meta.source {
        Some(s) => println!("  配置来源 : {}", s.label()),
        None => println!("  配置来源 : 未加载（请在网页「设置」里填写配置地址）"),
    }
    println!("  数据目录 : {}", state.data_dir.display());
    println!();
}

fn print_probe(cfg: &config::AppConfig) {
    let total = cfg.sites.len();
    let ok: Vec<_> = cfg.sites.iter().filter(|s| s.supported).collect();
    println!("站点：共 {} 个，其中 HTTP CMS 可用 {} 个", total, ok.len());
    for s in ok.iter().take(40) {
        println!("  + {:<20} {}", util::short(&s.name, 20), util::short(&s.api, 78));
    }
    if ok.len() > 40 {
        println!("  … 其余 {} 个省略", ok.len() - 40);
    }
    let bad: Vec<_> = cfg.sites.iter().filter(|s| !s.supported).collect();
    if !bad.is_empty() {
        println!("暂不支持（csp/JAR 等）{} 个，例如：", bad.len());
        for s in bad.iter().take(8) {
            println!("  - {:<20} {}", util::short(&s.name, 20), util::short(&s.api, 60));
        }
    }
    println!("直播源：{} 个", cfg.lives.len());
    for l in cfg.lives.iter().take(20) {
        println!("  · {:<22} {}", util::short(&l.name, 22), util::short(&l.url, 78));
    }
    println!("解析器：{} 个", cfg.parses.len());
    for (i, p) in cfg.parses.iter().enumerate().take(30) {
        println!(
            "  [{}] {:<16} type={} {}",
            i,
            util::short(&p.name, 16),
            p.ptype,
            util::short(&p.url, 60)
        );
    }
}

async fn run_web(state: AppState, host: &str, port: u16) {
    let app = server::app_router(state.clone());
    let addr: SocketAddr = match format!("{}:{}", host, port).parse() {
        Ok(a) => a,
        Err(_) => {
            eprintln!("监听地址非法: {}:{}", host, port);
            std::process::exit(1);
        }
    };
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("无法监听 {}: {}（端口被占用？换个 --port 试试）", addr, e);
            std::process::exit(1);
        }
    };
    print_banner(host, port, &state);
    let _ = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
}

fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,tvbox=info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();

    let cli = Cli::parse();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("创建异步运行时失败");
    let http = httpc::build_client();

    // 子命令：probe
    if let Some(Cmd::Probe { config }) = &cli.command {
        let src = ConfigSource::auto(config);
        match rt.block_on(config::load_config(&http, &src)) {
            Ok(l) => print_probe(&l.cfg),
            Err(e) => {
                eprintln!("配置加载失败: {}", e.msg);
                std::process::exit(1);
            }
        }
        return;
    }

    let _ = std::fs::create_dir_all(&cli.data_dir);
    let state = AppState::new(http, cli.data_dir.clone(), cli.port);

    // 配置来源优先级：命令行 --config > 上次保存的配置
    let src_opt: Option<(ConfigSource, bool)> = if let Some(c) = &cli.config {
        Some((ConfigSource::auto(c), true))
    } else {
        state.read_saved_source().map(|s| (s, false))
    };
    if let Some((src, explicit)) = src_opt {
        if let Err(e) = rt.block_on(server::load_and_apply(&state, src)) {
            if explicit {
                eprintln!("配置加载失败: {}", e.msg);
                std::process::exit(1);
            } else {
                tracing::warn!("上次保存的配置加载失败: {}", e.msg);
            }
        }
    }

    if cli.web {
        rt.block_on(run_web(state, &cli.host, cli.port));
    } else {
        // 原生窗口模式（默认）
        if let Err(e) = gui::run(rt, state, cli.data_dir.clone()) {
            eprintln!("原生界面启动失败: {e}");
            eprintln!("提示：可以改用 `rustbox --web` 以浏览器模式运行。");
            std::process::exit(1);
        }
    }
}
