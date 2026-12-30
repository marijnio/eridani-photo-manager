use eridani_core::config::{load_config, open_archive};
use eridani_core::models::OpenArchiveRequest;
use eridani_core::sandbox::initialize_sandbox;
use eridani_core::watcher::start_background_watchers;
use std::net::SocketAddr;

fn print_help() {
    println!(
        "Eridani Photo Manager ({})\n\
         \n\
         USAGE:\n\
           eridani-server [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --host <ADDR>     Bind address (default: $HOST or 127.0.0.1)\n\
           --port <PORT>     Port to listen on (default: $PORT or 3847)\n\
           --archive <PATH>  Open a specific photo archive folder on startup\n\
           --open            Open the app automatically in your default browser\n\
           --sandbox         Initialize and activate the safe local sandbox on startup\n\
           -V, --version     Print version information\n\
           -h, --help        Print this help message",
        env!("CARGO_PKG_VERSION")
    );
}

fn open_in_default_browser(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

#[tokio::main]
async fn main() {
    let mut host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3847);
    let mut auto_open = false;
    let mut use_sandbox = false;
    let mut archive_path: Option<String> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return;
            }
            "-V" | "--version" => {
                println!("eridani-server {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--open" => auto_open = true,
            "--sandbox" => use_sandbox = true,
            "--archive" => {
                if let Some(val) = args.next() {
                    archive_path = Some(val);
                } else {
                    eprintln!("Missing value for --archive");
                    std::process::exit(2);
                }
            }
            "--host" => {
                if let Some(val) = args.next() {
                    host = val;
                } else {
                    eprintln!("Missing value for --host");
                    std::process::exit(2);
                }
            }
            "--port" => {
                if let Some(val) = args.next() {
                    match val.parse::<u16>() {
                        Ok(p) => port = p,
                        Err(_) => {
                            eprintln!("Invalid port: {}", val);
                            std::process::exit(2);
                        }
                    }
                } else {
                    eprintln!("Missing value for --port");
                    std::process::exit(2);
                }
            }
            other => {
                eprintln!("Unknown argument: {} (try --help)", other);
                std::process::exit(2);
            }
        }
    }

    if let Some(path) = archive_path {
        if let Err(err) = open_archive(OpenArchiveRequest {
            path,
            name: None,
            roots: None,
            create_if_missing: Some(false),
        }) {
            eprintln!("Failed to open archive: {}", err);
            std::process::exit(2);
        }
    } else if use_sandbox && !load_config().sandbox_active {
        if let Err(err) = initialize_sandbox().await {
            eprintln!("Warning: failed to initialize sandbox: {}", err);
        }
    }

    let _watcher = start_background_watchers();

    let addr: SocketAddr = format!("{}:{}", host, port)
        .parse()
        .expect("Invalid HOST:PORT address");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|err| panic!("Failed to bind {}: {}", addr, err));
    let actual_addr = listener.local_addr().unwrap_or(addr);
    let url = format!("http://{}", actual_addr);

    println!("Eridani Photo Manager API (Rust) listening at {}", url);
    if auto_open {
        open_in_default_browser(&url);
    }

    eridani_server::serve(listener)
        .await
        .expect("Axum server failed");
}
