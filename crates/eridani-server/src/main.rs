use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3847);

    let addr: SocketAddr = format!("{}:{}", host, port)
        .parse()
        .expect("Invalid HOST:PORT address");

    let app = eridani_server::build_router();
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|err| panic!("Failed to bind {}: {}", addr, err));

    println!("Eridani Photo Manager API (Rust) listening at http://{}", addr);
    axum::serve(listener, app)
        .await
        .expect("Axum server failed");
}
