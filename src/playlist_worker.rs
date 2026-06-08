use std::io::Write;
use crate::configuration;
use crate::oauth::Authenticator;
use anyhow::{Context, ensure};
use const_format::concatcp;
use jiff::Zoned;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const BASE_URL: &str = "https://api.spotify.com/v1";
const GET_CURRENTLY_PLAYING: &str = concatcp!(BASE_URL, "/me/player/currently-playing");

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct ArtistObject {
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct TrackObject {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub artists: Vec<ArtistObject>,
    pub duration_ms: u32,
}

impl TrackObject {
    pub fn display_name(&self) -> String {
        if self.artists.is_empty() {
            return self.name.clone();
        }
        let mut result = String::with_capacity(self.artists.len() * 20 + self.name.len());
        for i in 0..self.artists.len() {
            let a = &self.artists[i];
            result.push_str(&a.name);
            if i < self.artists.len() - 1 {
                result.push_str(", ");
            }
        }
        result.push_str(" - ");
        result.push_str(&self.name);
        result
    }
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct ContextObject {
    pub r#type: Option<String>,
    pub uri: Option<String>,
    pub href: Option<String>,
}

// -------------------- GET PLAYLIST --------------------
#[derive(Debug, Deserialize)]
#[allow(unused)]
struct CurrentlyPlayingResponse {
    pub is_playing: bool,
    pub item: Option<TrackObject>,
    pub context: Option<ContextObject>,
    pub progress_ms: Option<u32>,
    pub currently_playing_type: Option<String>,
}

async fn get_currently_playing(http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<Option<CurrentlyPlayingResponse>> {
    let http = http.clone();
    let token = auth.get_access_token().await?;
    let response = http
        .get(GET_CURRENTLY_PLAYING)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .context("Get playing list")?;
    if response.status() == 204 {
        return Ok(None);
    }
    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    response.json().await.context("Parse currently playing response")
}

// -------------------- ADD TRACK --------------------
#[derive(Deserialize)]
struct SnapshotResponse {
    pub snapshot_id: String,
}

async fn add_track_to_playlist(playlist_id: &str, track_uri: &str, http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<String> {
    let http = http.clone();
    let token = auth.get_access_token().await?;

    let response = http.post(format!("{BASE_URL}/playlists/{playlist_id}/tracks"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({
            "uris": [track_uri]
        }))
        .send()
        .await
        .context("Add track to playlist")?;
    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    let result = response.json::<SnapshotResponse>().await?;
    Ok(result.snapshot_id)
}

// -------------------- REMOVE TRACK --------------------
async fn remove_track_from_playlist(playlist_id: &str, track_uri: &str, http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<String> {
    let http = http.clone();
    let token = auth.get_access_token().await?;

    #[derive(Serialize)]
    struct TrackUri<'a> {
        uri: &'a str,
    }

    let response = http.delete(format!("{BASE_URL}/playlists/{playlist_id}/tracks"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({
            "tracks": [TrackUri { uri: track_uri }]
        }))
        .send()
        .await
        .context("Delete track to playlist")?;

    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    let result = response.json::<SnapshotResponse>().await?;
    Ok(result.snapshot_id)
}

static PROCESSING_CURSORS: &str = r#"-\|/"#;
struct PollContext {
    source_playlist_uri: String,
    last_logged_track_uri: Option<String>,
    auth: Authenticator,
    http: reqwest::Client,

    cursor_shape: u8
}

async fn poll(config: &configuration::SpotifyConfig, ctx: &mut PollContext) -> anyhow::Result<()> {
    let cursor = PROCESSING_CURSORS.chars().cycle().nth(ctx.cursor_shape as usize).unwrap();
    ctx.cursor_shape = (ctx.cursor_shape + 1) % PROCESSING_CURSORS.len() as u8;
    print!("{cursor}\x08");
    std::io::stdout().flush()?;

    let playing = get_currently_playing(&ctx.http, &mut ctx.auth).await?;

    let Some(playing) = playing.filter(|p| p.is_playing && p.currently_playing_type.as_deref() == Some("track") && p.item.is_some()) else {
        // Nothing playing or it's a podcast/ad
        ctx.last_logged_track_uri = None;
        return Ok(());
    };

    let track = &playing.item.unwrap();

    if ctx.last_logged_track_uri.as_deref() == Some(&track.uri) {
        // same song
        return Ok(());
    }

    ctx.last_logged_track_uri = Some(track.uri.clone());
    println!("{}: Now playing: {}", Zoned::now(), track.display_name());

    if playing
        .context
        .as_ref()
        .map(|c| c.r#type.as_deref() != Some("playlist") || c.uri.as_deref() != Some(&ctx.source_playlist_uri))
        .unwrap_or(false)
    {
        // not in the source playlist
        return Ok(());
    }

    let add_snapshot = add_track_to_playlist(&config.target_playlist_id.id, &track.uri, &ctx.http, &mut ctx.auth).await?;
    println!("\tAdded track to '{}' with snapshot ID: {}", config.target_playlist_id.name, add_snapshot);

    let remove_snapshot = remove_track_from_playlist(&config.source_playlist_id.id, &track.uri, &ctx.http, &mut ctx.auth).await?;
    println!("\tRemoved track from '{}' with snapshot ID: {}", config.source_playlist_id.name, remove_snapshot);

    return Ok(());
}

pub async fn run(config: configuration::Config) {
    println!(
        "{}: Playlist mover started. Source: {}, Target: {}, Poll: {}",
        Zoned::now(),
        config.spotify.source_playlist_id.name,
        config.spotify.target_playlist_id.name,
        config.spotify.polling_interval
    );

    let period = Duration::try_from(config.spotify.polling_interval).unwrap();
    let mut timer = tokio::time::interval(period);
    let http = reqwest::Client::new();
    let mut ctx = PollContext {
        source_playlist_uri: format!("spotify:playlist:{}", &config.spotify.source_playlist_id.id),
        last_logged_track_uri: None,
        auth: Authenticator::for_spotify(http.clone(), &config.spotify).unwrap(),
        http,

        cursor_shape: 0
    };

    loop {
        timer.tick().await;

        if let Err(e) = poll(&config.spotify, &mut ctx).await {
            println!("failed: {e}");
        }
    }
}
