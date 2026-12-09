use serde_json::{json, Value};
use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::Instant;
use weslack_core::daemon::{
    install_macos_app_launch_agent, install_macos_launch_agent, install_macos_ui_launch_agent,
    read_daemon_status, run_daemon_tick, spawn_background_daemon, uninstall_macos_app_launch_agent,
    uninstall_macos_launch_agent, uninstall_macos_ui_launch_agent,
};
use weslack_core::demo_seed::seed_demo_workspace;
use weslack_core::mcp_bridge::{handle_mcp_jsonrpc, mcp_tools_manifest};
use weslack_core::models::RawChatMessage;
use weslack_core::rpc::dispatch_rpc;
use weslack_core::storage::HybridStore;

fn main() {
    let args: Vec<String> = env::args().collect();
    let subcmd = args.get(1).map(String::as_str).unwrap_or("help");

    match subcmd {
        "rpc" => {
            let db = flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into());
            let method = flag_val(&args, "--method").unwrap_or_else(|| "bootstrap".into());
            let raw_params = flag_val(&args, "--params").unwrap_or_else(|| "{}".into());
            let params: Value = serde_json::from_str(&raw_params).unwrap_or_else(|_| json!({}));
            let out = dispatch_rpc(&PathBuf::from(db), &method, &params);
            println!("{}", serde_json::to_string(&out).unwrap_or_else(|_| "{}".into()));
        }
        // 常驻 RPC：一行一个请求（`{"id":1,"method":"bootstrap","params":{}}`），
        // 与 `rpc` 单发语义相同，但同一个进程长期持有 ACP 子进程与流式会话。
        "rpc-stdio" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            for line in stdin.lock().lines() {
                let Ok(line_str) = line else { break };
                let trimmed = line_str.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let request: Value = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = writeln!(
                            stdout,
                            "{}",
                            json!({ "id": Value::Null, "ok": false, "error": { "error_code": "ERR_INVALID_INPUT", "message": format!("请求不是合法 JSON: {e}"), "hint": "每行发送一个 JSON 请求。" } })
                        );
                        let _ = stdout.flush();
                        continue;
                    }
                };
                let method = request
                    .get("method")
                    .and_then(|v| v.as_str())
                    .unwrap_or("bootstrap")
                    .to_string();
                let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
                let out = dispatch_rpc(&db, &method, &params);
                let envelope = json!({
                    "id": request.get("id").cloned().unwrap_or(Value::Null),
                    "ok": out.get("ok").cloned().unwrap_or(Value::Bool(false)),
                    "data": out.get("data").cloned().unwrap_or(Value::Null),
                    "error": out.get("error").cloned().unwrap_or(Value::Null),
                });
                let _ = writeln!(stdout, "{}", serde_json::to_string(&envelope).unwrap_or_default());
                let _ = stdout.flush();
            }
        }
        "mcp-stdio" => {
            let db = flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into());
            let mut store = match HybridStore::open(&PathBuf::from(&db)) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("Failed to open store: {}", e);
                    std::process::exit(1);
                }
            };
            if store.list_sessions().map(|s| s.is_empty()).unwrap_or(false) {
                let _ = seed_demo_workspace(&mut store);
            }
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            for line in stdin.lock().lines() {
                let Ok(line_str) = line else { break };
                let trimmed = line_str.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let resp = match serde_json::from_str::<Value>(trimmed) {
                    Ok(req) => handle_mcp_jsonrpc(&store, &req),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                    }),
                };
                let _ = writeln!(stdout, "{}", serde_json::to_string(&resp).unwrap_or_default());
                let _ = stdout.flush();
            }
        }
        "mcp-tools" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&mcp_tools_manifest()).unwrap_or_else(|_| "{}".into())
            );
        }
        "mcp-call" => {
            let db = flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into());
            let tool_name = args.get(2).map(String::as_str).unwrap_or("");
            let raw_args = args.get(3).map(String::as_str).unwrap_or("{}");
            let parsed_args: Value = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
            let mut store = match HybridStore::open(&PathBuf::from(&db)) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("Failed to open store: {}", e);
                    std::process::exit(1);
                }
            };
            if store.list_sessions().map(|s| s.is_empty()).unwrap_or(false) {
                let _ = seed_demo_workspace(&mut store);
            }
            let req = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": parsed_args
                }
            });
            let resp = handle_mcp_jsonrpc(&store, &req);
            println!(
                "{}",
                serde_json::to_string_pretty(&resp).unwrap_or_else(|_| "{}".into())
            );
        }
        "bench" => {
            let count: usize = flag_val(&args, "--count")
                .and_then(|v| v.parse().ok())
                .unwrap_or(2000);
            let dir = env::temp_dir().join("weslack-bench-run");
            let _ = std::fs::remove_dir_all(&dir);
            let db_path = dir.join("bench.db");
            let mut store = HybridStore::open(&db_path).expect("open bench db");
            store
                .upsert_session("bench-grp", "外贸供应链压测群", true, 35, true, false)
                .expect("upsert bench session");

            let ingest_start = Instant::now();
            for i in 0..count {
                let raw = RawChatMessage {
                    message_id: format!("b-{}", i),
                    session_id: "bench-grp".into(),
                    session_title: "外贸供应链压测群".into(),
                    sender_id: format!("u-{}", i % 12),
                    sender_name: format!("业务员{}", i % 12),
                    timestamp: 1_795_000_000 + i as i64,
                    msg_type: "text".into(),
                    content: if i == count / 2 {
                        "张总刚确认宁波港 40HQ 不锈钢铰链含税单价 USD 1.85 周五前截关".into()
                    } else {
                        format!("第 {} 批常规跟单进度同步，仓库排产正常推进中", i)
                    },
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "bench".into(),
                };
                store.ingest_raw_message(&raw, None).expect("ingest bench row");
            }
            let ingest_ms = ingest_start.elapsed().as_secs_f64() * 1000.0;
            let search_res = store
                .hybrid_search("上周张总宁波港不锈钢铰链报价单", None, 10)
                .expect("bench hybrid search");
            let top_hit = search_res
                .hits
                .first()
                .map(|h| h.message.message_id.clone())
                .unwrap_or_default();
            let _ = std::fs::remove_dir_all(&dir);
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "corpus_messages": count,
                    "ingest_total_ms": (ingest_ms * 100.0).round() / 100.0,
                    "hybrid_search_ms": search_res.elapsed_ms,
                    "top_hit_id": top_hit,
                    "expected_hit_id": format!("b-{}", count / 2),
                    "exact_top1_match": top_hit == format!("b-{}", count / 2)
                }))
                .unwrap()
            );
        }
        "daemon" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            let once = args.iter().any(|a| a == "--once");
            let refresh_sources = args.iter().any(|a| a == "--refresh-sources");
            let notify = args.iter().any(|a| a == "--notify");
            if once {
                let now_ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                match run_daemon_tick(&db, now_ts, refresh_sources, notify) {
                    Ok(report) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
                        );
                    }
                    Err(e) => {
                        eprintln!("Daemon tick error: {}", e);
                        std::process::exit(1);
                    }
                }
            } else {
                let mut handle = spawn_background_daemon(db.clone(), |rev, pending| {
                    eprintln!("[weslack-daemon] proactive_rev={} pending={}", rev, pending);
                });
                eprintln!("[weslack-daemon] resident loop started for {}", db.display());
                let stdin = io::stdin();
                let mut quit_requested = false;
                for line in stdin.lock().lines() {
                    if let Ok(cmd) = line {
                        let trimmed = cmd.trim();
                        if trimmed == "quit" || trimmed == "stop" {
                            quit_requested = true;
                            break;
                        }
                    } else {
                        break;
                    }
                }
                if !quit_requested {
                    // launchd / detached mode sends immediate EOF on /dev/null stdin;
                    // stay resident until terminated by signal.
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(60));
                    }
                }
                handle.stop();
            }
        }
        "daemon-status" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            match HybridStore::open(&db) {
                Ok(store) => {
                    let st = read_daemon_status(&db, &store);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&st).unwrap_or_else(|_| "{}".into())
                    );
                }
                Err(e) => {
                    eprintln!("Failed to open store: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "install-autostart" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("weslack-cli"));
            match install_macos_launch_agent(&exe, &db, None) {
                Ok(p) => println!("{}", json!({ "installed": true, "plist": p })),
                Err(e) => {
                    eprintln!("Install autostart failed: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "uninstall-autostart" => match uninstall_macos_launch_agent(None) {
            Ok(removed) => println!("{}", json!({ "removed": removed })),
            Err(e) => {
                eprintln!("Uninstall autostart failed: {}", e);
                std::process::exit(1);
            }
        },
        "install-ui-autostart" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            let node = PathBuf::from(
                flag_val(&args, "--node").unwrap_or_else(|| "/Users/clarkfan/.local/bin/node".into()),
            );
            let script = PathBuf::from(
                flag_val(&args, "--script").unwrap_or_else(|| "scripts/preview-server.mjs".into()),
            );
            let port: u16 = flag_val(&args, "--port")
                .and_then(|v| v.parse().ok())
                .unwrap_or(4173);
            match install_macos_ui_launch_agent(&node, &script, &db, port, None) {
                Ok(p) => println!(
                    "{}",
                    json!({ "installed": true, "plist": p, "url": format!("http://127.0.0.1:{}", port) })
                ),
                Err(e) => {
                    eprintln!("Install UI autostart failed: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "uninstall-ui-autostart" => match uninstall_macos_ui_launch_agent(None) {
            Ok(removed) => println!("{}", json!({ "removed": removed })),
            Err(e) => {
                eprintln!("Uninstall UI autostart failed: {}", e);
                std::process::exit(1);
            }
        },
        "install-app-autostart" => {
            let db = PathBuf::from(
                flag_val(&args, "--db").unwrap_or_else(|| ".weslack-data/weslack.db".into()),
            );
            let app = PathBuf::from(
                flag_val(&args, "--app")
                    .unwrap_or_else(|| "/Applications/WeSlack.app/Contents/MacOS/weslack-desktop".into()),
            );
            match install_macos_app_launch_agent(&app, &db, None) {
                Ok(p) => println!("{}", json!({ "installed": true, "plist": p })),
                Err(e) => {
                    eprintln!("Install app autostart failed: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "uninstall-app-autostart" => match uninstall_macos_app_launch_agent(None) {
            Ok(removed) => println!("{}", json!({ "removed": removed })),
            Err(e) => {
                eprintln!("Uninstall app autostart failed: {}", e);
                std::process::exit(1);
            }
        },
        _ => {
            println!("weslack-cli commands:\n  rpc --db <path> --method <name> --params <json>\n  rpc-stdio [--db <path>]\n  daemon [--db <path>] [--once] [--refresh-sources] [--notify]\n  daemon-status [--db <path>]\n  install-autostart [--db <path>]\n  uninstall-autostart\n  mcp-stdio [--db <path>]\n  mcp-tools\n  mcp-call <tool_name> [args_json] [--db <path>]\n  bench [--count 2000]");
        }
    }
}

fn flag_val(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}
