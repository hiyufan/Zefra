mod access;
mod chains;
mod changes;
mod clients;
mod deployment;
mod diagnostics;
mod drivers;
mod https_ingress;
#[cfg(target_os = "linux")]
mod managed;
mod model;
mod review;
#[cfg(unix)]
mod ssh;
mod storage;
#[cfg(target_os = "linux")]
mod update;

use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use model::{Fleet, Node};
use serde::Serialize;
use std::{env, fs, path::Path, process::ExitCode};

#[derive(Serialize)]
struct Preview {
    manifest: String,
    artifact: drivers::Artifact,
}

#[derive(serde::Deserialize)]
struct PreviewTarget {
    node: Option<String>,
}

async fn preview(
    axum::extract::Query(target): axum::extract::Query<PreviewTarget>,
    Json(fleet): Json<Fleet>,
) -> Result<Json<Preview>, (StatusCode, String)> {
    let mut fleet = fleet.resolve().map_err(bad_request)?;
    if let Some(name) = target.node {
        fleet.nodes.retain(|node| node.name == name);
    }
    if fleet.nodes.len() != 1 {
        return Err(bad_request("预览需要指定一个节点"));
    }
    let node = &fleet.nodes[0];
    Ok(Json(Preview {
        manifest: serde_yaml_ng::to_string(&fleet).map_err(bad_request)?,
        artifact: node.driver.render(node).map_err(bad_request)?,
    }))
}

fn bad_request(error: impl ToString) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, error.to_string())
}

fn javascript(source: &'static str) -> axum::routing::MethodRouter {
    get(move || async move {
        (
            [(
                axum::http::header::CONTENT_TYPE,
                "text/javascript; charset=utf-8",
            )],
            source,
        )
    })
}

async fn export_fleet(Json(fleet): Json<Fleet>) -> Result<String, (StatusCode, String)> {
    fleet.clone().resolve().map_err(bad_request)?;
    serde_yaml_ng::to_string(&fleet).map_err(bad_request)
}

#[derive(serde::Deserialize)]
struct PlanRequest {
    before: String,
    after: String,
}

async fn plan(
    Json(request): Json<PlanRequest>,
) -> Result<Json<Vec<changes::NodePlan>>, (StatusCode, String)> {
    changes::plan(&request.before, &request.after)
        .map(Json)
        .map_err(bad_request)
}

async fn serve(port: u16, subscription: Option<std::path::PathBuf>) -> Result<(), String> {
    let setup = bind_panel(port, subscription.is_some()).await;
    #[cfg(target_os = "linux")]
    let (listener, public_host, routes) = match setup {
        Ok(bound) => bound,
        Err(error) => {
            return update::recover_startup(&env::args().skip(1).collect::<Vec<_>>(), error);
        }
    };
    #[cfg(not(target_os = "linux"))]
    let (listener, public_host, routes) = setup?;
    let panel_address = listener.local_addr().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let routes = routes.merge(ssh::routes());
    #[cfg(target_os = "linux")]
    let (routes, restart) = {
        let (updates, restart) = update::routes();
        (routes.merge(updates), restart)
    };
    let routes = routes
        .merge(ui_routes())
        .merge(clients::routes(subscription))
        .route(
            "/diagnostics/ports",
            post(diagnostics::ports).with_state(panel_address),
        )
        .route("/diagnostics/sni", post(diagnostics::tls))
        .route("/fleet/workspace", post(review::workspace))
        .route("/preview", post(preview))
        .route("/fleet/review", post(review::compare))
        .route("/fleet/export", post(export_fleet))
        .route(
            "/fleet/plan",
            post(plan).layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .layer(DefaultBodyLimit::max(256 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            public_host,
            access::enforce,
        ));
    #[cfg(target_os = "linux")]
    {
        let server = update::serve(listener, routes, restart);
        tokio::pin!(server);
        tokio::select! {
            ready = managed::check_frontend(panel_address, PANEL_HTML) => {
                if let Err(error) = ready {
                    return update::recover_startup(&env::args().skip(1).collect::<Vec<_>>(), error);
                }
            },
            result = &mut server => return result,
        }
        eprintln!("Zefra http://{panel_address}");
        server.await
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("Zefra http://{panel_address}");
        axum::serve(listener, routes)
            .await
            .map_err(|e| e.to_string())
    }
}

const PANEL_HTML: &str = include_str!("../web/index.html");

fn ui_routes() -> Router {
    async fn panel() -> Html<&'static str> {
        Html(PANEL_HTML)
    }
    Router::new()
        .route(
            "/machines.js",
            javascript(include_str!("../web/machines.js")),
        )
        .route(
            "/quick-client.js",
            javascript(include_str!("../web/quick-client.js")),
        )
        .route("/scenes.js", javascript(include_str!("../web/scenes.js")))
        .route("/backups", get(panel))
        .route("/backups.js", javascript(include_str!("../web/backups.js")))
        .route("/updates", get(panel))
        .route("/updates.js", javascript(include_str!("../web/updates.js")))
        .route("/", get(panel))
        .route("/nodes", get(panel))
        .route("/editor", get(panel))
        .route("/inbounds", get(panel))
        .route("/outbounds", get(panel))
        .route("/routes", get(panel))
        .route("/chains", get(panel))
        .route(
            "/examples/chain.yaml",
            get(|| async { include_str!("../examples/chain.yaml") }),
        )
        .route("/publish.js", javascript(include_str!("../web/publish.js")))
        .route("/chains.js", javascript(include_str!("../web/chains.js")))
        .route("/import.js", javascript(include_str!("../web/import.js")))
        .route("/network.js", javascript(include_str!("../web/network.js")))
        .route("/clients", get(panel))
        .route("/diagnostics", get(panel))
        .route(
            "/diagnostics.js",
            javascript(include_str!("../web/diagnostics.js")),
        )
        .route(
            "/fleet",
            get(|| async { axum::response::Redirect::permanent("/diagnostics#review") }),
        )
        .route("/changes.js", javascript(include_str!("../web/changes.js")))
        .route(
            "/example.yaml",
            get(|| async { include_str!("../examples/fleet.yaml") }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(axum::http::header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../web/style.css"),
                )
            }),
        )
        .route("/app.js", javascript(include_str!("../web/app.js")))
        .route("/editor.js", javascript(include_str!("../web/editor.js")))
}

async fn bind_panel(
    port: u16,
    publishing: bool,
) -> Result<
    (
        tokio::net::TcpListener,
        Option<axum::http::uri::Authority>,
        Router,
    ),
    String,
> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let public_host = env::var_os("ZEFRA_SUBSCRIPTION_HOST")
        .map(|value| access::subscription_host(value.to_str().ok_or("订阅主机名编码无效")?))
        .transpose()?;
    if public_host.is_some() && !publishing {
        return Err("设置 ZEFRA_SUBSCRIPTION_HOST 时请指定 --subscriptions 发布文件".into());
    }
    Ok((listener, public_host, storage::routes()?))
}

fn load_node(file: &str, name: &str) -> Result<Node, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let fleet = Fleet::from_yaml(&text)?.resolve()?;
    fleet
        .nodes
        .into_iter()
        .find(|n| n.name == name)
        .ok_or_else(|| format!("找不到节点 {name}"))
}

fn deploy_node(cmd: &str, file: &str, node: &str, file_out: &str) -> Result<(), String> {
    let node = load_node(file, node)?;
    let config = node.driver.render(&node)?;
    let output = Path::new(file_out);
    if cmd == "inspect" {
        let observation = deployment::inspect(&node, &config.content, output)
            .map_err(|e| format!("{file_out}: {e}"))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&observation).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    // The manifest is the source of truth, including when paths use symlinks.
    if fs::canonicalize(file_out).ok() == Some(fs::canonicalize(file).map_err(|e| e.to_string())?) {
        return Err("输出路径指向了源声明".into());
    }
    let validator = (cmd == "stage").then_some(node.driver);
    let changed = deployment::write_config(&config.content, output, validator)
        .map_err(|e| format!("{file_out}: {e}"))?;
    if cmd == "stage" {
        let result = if changed { "written" } else { "unchanged" };
        println!(
            "{}",
            serde_json::json!({
                "node": node.name, "driver": node.driver, "result": result,
                "sha256": deployment::revision(config.content.as_bytes())
            })
        );
    }
    Ok(())
}

fn check_listeners(node: &Node, check_bind: bool) -> Result<(), String> {
    for inbound in &node.inbounds {
        let address = inbound.address();
        if check_bind {
            std::net::TcpListener::bind(address).map_err(|e| format!("{address}: {e}"))?;
            println!("{address} TCP 可绑定");
        } else {
            let address = inbound.probe_address();
            deployment::probe_port(address).map_err(|e| format!("{address}: {e}"))?;
            println!("{address} TCP 可连接");
        }
    }
    Ok(())
}

const USAGE: &str = "zefra                  首次安装 / 管理网页面板\nzefra start | stop | restart | status | logs\nzefra uninstall [--yes]\nzefra --version\nzefra install [--cores shoes,xray,sing-box|none]\nzefra serve [PORT] [--subscriptions PROFILE.json]\nzefra check-profile PROFILE.json\nzefra check-sni DOMAIN LOCAL_PORT\nzefra rank-sni [DOMAINS.txt [PORT]]\nzefra plan BEFORE.yaml AFTER.yaml\nzefra render FLEET.yaml NODE\nzefra check-ports FLEET.yaml NODE\nzefra health FLEET.yaml NODE\nzefra apply FLEET.yaml NODE OUTPUT\nzefra stage FLEET.yaml NODE OUTPUT\nzefra inspect FLEET.yaml NODE OUTPUT";

async fn run(args: &[String]) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if let Some(result) = managed::command(args) {
        return result;
    }
    match args {
        #[cfg(unix)]
        [cmd] if cmd == "machine-info" => {
            println!("{}", ssh::machine_info()?);
            Ok(())
        }
        [cmd] if cmd == "serve" => serve(8787, None).await,
        [cmd, port] if cmd == "serve" => serve(port.parse().map_err(|_| "端口无效")?, None).await,
        [cmd, port, flag, path] if cmd == "serve" && flag == "--subscriptions" => {
            serve(port.parse().map_err(|_| "端口无效")?, Some(path.into())).await
        }
        [cmd, file] if cmd == "check-profile" => {
            let bytes = fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            clients::check_profile(&bytes).map_err(|e| format!("{file}: {e}"))?;
            println!("订阅发布文件校验通过");
            Ok(())
        }
        [cmd, rest @ ..] if cmd == "rank-sni" => https_ingress::cli(rest).await,
        [cmd, domain, port] if cmd == "check-sni" => {
            diagnostics::check_sni(domain, port.parse().map_err(|_| "端口无效")?)?;
            println!("TLS 握手、证书链和域名验证通过");
            Ok(())
        }
        [cmd, before, after] if cmd == "plan" => {
            let read = |file: &str| fs::read_to_string(file).map_err(|e| format!("{file}: {e}"));
            let plan = changes::plan(&read(before)?, &read(after)?)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        [cmd, file, node] if cmd == "render" => {
            let node = load_node(file, node)?;
            print!("{}", node.driver.render(&node)?.content);
            Ok(())
        }
        [cmd, file, node] if cmd == "check-ports" || cmd == "health" => {
            check_listeners(&load_node(file, node)?, cmd == "check-ports")
        }
        [cmd, file, node, file_out] if matches!(cmd.as_str(), "apply" | "stage" | "inspect") => {
            deploy_node(cmd, file, node, file_out)
        }
        [cmd] if cmd == "--version" => {
            println!("zefra {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    #[cfg(unix)]
    if let Some(socket) = env::var_os(ssh::prompt::SOCKET)
        && let Some(prompt) = env::args().nth(1)
    {
        return if ssh::prompt::answer(socket.into(), &prompt).is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    match run(&env::args().skip(1).collect::<Vec<_>>()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
