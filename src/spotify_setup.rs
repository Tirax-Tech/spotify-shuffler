use axum::extract::Query;
use axum::routing::get;
use base64::Engine;
use percent_encoding::NON_ALPHANUMERIC;
use serde::Deserialize;
use tokio::sync::mpsc;
use uuid::Uuid;
use webbrowser;

const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const HOST_AND_PORT: &str = "127.0.0.1:8888";
const REDIRECT_URL: &str = "http://127.0.0.1:8888/callback";
const AUTH_TIMEOUT_SECS: u64 = 10 * 60;

// Shown in the browser after the redirect. `window.close()` is best-effort:
// browsers only let scripts close windows they opened, so it's usually ignored —
// the visible message is the reliable fallback.
const CALLBACK_HTML: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Authorization complete</title></head>
<body style="font-family: system-ui, sans-serif; text-align: center; padding-top: 3rem;">
  <h2>Authorization complete</h2>
  <p>You can close this tab and return to the app.</p>
  <script>window.close();</script>
</body>
</html>"#;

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
            axum::response::Html(CALLBACK_HTML)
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

pub async fn run(client_id: &str, client_secret: &str) -> anyhow::Result<String> {
    println!("=== Spotify Playlist Mover — Initial Setup ===\r\n");

    let state = Uuid::new_v4().simple().to_string();
    let auth_url = get_spotify_auth(client_id, &state);

    println!("Opening browser for Spotify authorization...");
    println!("If the browser doesn't open, visit:\n{auth_url}");
    println!();

    webbrowser::open(&auth_url)?;

    println!("Waiting for Spotify redirect... (up to 10 minutes; Ctrl+C to cancel)");
    let callback = match tokio::time::timeout(std::time::Duration::from_secs(AUTH_TIMEOUT_SECS), wait_callback(state)).await {
        Ok(callback) => callback,
        Err(_) => {
            return Err(anyhow::anyhow!(
                "timed out waiting for Spotify authorization (>{} minutes)",
                AUTH_TIMEOUT_SECS / 60
            ));
        }
    };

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
        .await?;

    let token = response.json::<crate::oauth::TokenResponse>().await?;

    let refresh_token = token
        .refresh_token
        .filter(|t| !t.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Spotify did not return a refresh token"))?;

    println!();
    println!("=== Setup Complete ===");

    Ok(refresh_token)
}
