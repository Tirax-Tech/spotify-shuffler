use std::time::{Duration, Instant};
use base64::Engine;
use jiff::Zoned;
use serde::Deserialize;
use crate::configuration::SpotifyConfig;

pub struct Authenticator {
    token_url: String,
    client_id: String,
    client_secret: String,
    refresh_token: String,

    access_token: Option<String>,
    expires_at: Instant,

    semaphore: tokio::sync::Semaphore,

    http: reqwest::Client
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
    pub scope: Option<String>,
}

impl Authenticator {
    pub fn for_spotify(http: reqwest::Client, config: &SpotifyConfig) -> Result<Self, anyhow::Error> {
        if let Some(refresh_token) = &config.refresh_token && !config.client_id.is_empty() && !config.client_secret.is_empty() {
            Ok(Authenticator {
                token_url: "https://accounts.spotify.com/api/token".to_string(),
                client_id: config.client_id.clone(),
                client_secret: config.client_secret.clone(),
                refresh_token: refresh_token.to_owned(),
                access_token: None,
                expires_at: std::time::Instant::now(),
                semaphore: tokio::sync::Semaphore::new(1),
                http,
            })
        } else {
            Err(anyhow::anyhow!("Refresh token is required for authentication"))
        }
    }

    const EXPIRATION_BUFFER: u64 = 5 * 60; // seconds

    pub async fn get_access_token(&mut self) -> Result<String, anyhow::Error> {
        if let Some(token) = &self.access_token && Instant::now() < self.expires_at {
            return Ok(token.to_owned());
        }

        let _ = self.semaphore.acquire().await?;

        // Double-check after acquiring semaphore
        if let Some(token) = &self.access_token && Instant::now() < self.expires_at {
            return Ok(token.to_owned());
        }

        let token_response = self.refresh_token().await?;

        self.access_token = Some(token_response.access_token.clone());
        self.expires_at = Instant::now() + Duration::from_secs(token_response.expires_in - Self::EXPIRATION_BUFFER);

        if let Some(new_refresh) = token_response.refresh_token && !new_refresh.is_empty() {
            self.refresh_token = new_refresh;
            println!("Refreshed token was rotated");
        }

        Ok(token_response.access_token)
    }

    async fn refresh_token(&self) -> Result<TokenResponse, anyhow::Error> {
        println!("{}: Refreshing token for Spotify API", Zoned::now());

        let credentials = base64::prelude::BASE64_STANDARD.encode(format!("{}:{}", self.client_id, self.client_secret));
        let content = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &self.refresh_token)
        ];
        let response = self.http.post(&self.token_url)
            .header("Authorization", format!("Basic {}", credentials))
            .form(&content)
            .send()
            .await?;
        if !response.status().is_success() {
            let status = response.status();
            let error_text = response.text().await?;
            println!("Token refresh failed {}: {}", status, error_text);
            return Err(anyhow::anyhow!("Failed to refresh token: {} - {}", status, error_text));
        }
        let token_response: TokenResponse = response.json().await?;
        Ok(token_response)
    }
}
