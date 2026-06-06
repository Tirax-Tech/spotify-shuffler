use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    pub spotify: SpotifyConfig,
}

#[derive(Deserialize)]
pub struct SpotifyConfig {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: Option<String>,
    pub source_playlist_id: String,
    pub target_playlist_id: String,
    pub polling_interval: jiff::Span,
}

