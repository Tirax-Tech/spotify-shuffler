use axum::extract::Query;
use axum::routing::get;
use base64::Engine;
use percent_encoding::{NON_ALPHANUMERIC};
use serde::Deserialize;
use tokio::sync::mpsc;
use uuid::Uuid;
use webbrowser;

const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const HOST_AND_PORT: &str = "127.0.0.1:8888";
const REDIRECT_URL: &str = "http://127.0.0.1:8888/callback";

const SCOPES: &str = concat!(
    "user-read-currently-playing%20",
    "user-read-playback-state%20",
    "playlist-read-private%20",
    "playlist-read-collaborative%20",
    "playlist-modify-public%20",
    "playlist-modify-private"
);

#[derive(Debug, Deserialize)]
struct Callback {
    code: String,
    state: String,
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct TokenResponse {
    access_token: String,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

fn get_spotify_auth(client_id: &str, state: &str) -> String {
    let mut auth_url = String::with_capacity(1024);
    auth_url.push_str(AUTHORIZE_URL);
    auth_url.push_str("?response_type=code");
    auth_url.push_str("&client_id=");
    auth_url.push_str(client_id);
    auth_url.push_str("&scope=");
    auth_url.push_str(SCOPES);
    auth_url.push_str("&redirect_uri=");
    auth_url.push_str(percent_encoding::utf8_percent_encode(REDIRECT_URL, NON_ALPHANUMERIC).to_string().as_str());
    auth_url.push_str("&state=");
    auth_url.push_str(state);
    auth_url
}

async fn wait_callback(state: String) -> Callback {
    let (result_tx, mut result_rx) = mpsc::channel::<Callback>(1);
    let (tx, mut rx) = mpsc::channel::<()>(1);

    let app = axum::Router::new().route(
        "/callback",
        get(async move |Query(cb): Query<Callback>| {
            println!("Got state: {}", cb.state);
            if cb.state != state {
                println!("Warning: Invalid state received, expected: {}, got: {}", state, cb.state);
            }

            result_tx.send(cb).await.unwrap();
            tx.send(()).await.unwrap();
            "done"
        }),
    );

    let listener = tokio::net::TcpListener::bind(HOST_AND_PORT).await.unwrap();

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            rx.recv().await;
        })
        .await
        .unwrap();

    result_rx.recv().await.unwrap()
}

pub async fn run(client_id: &str, client_secret: &str) {
    println!("=== Spotify Playlist Mover — Initial Setup ===\r\n");

    let state = Uuid::new_v4().simple().to_string();
    let auth_url = get_spotify_auth(client_id, &state);

    println!("Opening browser for Spotify authorization...");
    println!("If the browser doesn't open, visit:\n{auth_url}");
    println!();

    webbrowser::open(&auth_url).unwrap();

    println!("Waiting for Spotify redirect... (Ctrl+C to cancel)");
    let callback = wait_callback(state).await;

    println!("Code is {}", callback.code);
    println!("Exchanging authorization code for access token...");

    let credentials = base64::prelude::BASE64_STANDARD.encode(format!("{client_id}:{client_secret}"));

    let http = reqwest::Client::new();
    let content = [
        ("grant_type", "authorization_code"),
        ("code", callback.code.as_str()),
        ("redirect_uri", REDIRECT_URL),
    ];
    let response = http
        .post(TOKEN_URL)
        .header("Authorization", format!("Basic {credentials}"))
        .form(&content)
        .send()
        .await
        .unwrap();

    let token = response.json::<TokenResponse>().await.unwrap();

    println!();
    println!("=== Setup Complete ===");
    println!("Access Token: {}...", &token.access_token[..20]);
    println!("Refresh Token: {}", token.refresh_token.unwrap_or("(none)".to_owned()));
}
