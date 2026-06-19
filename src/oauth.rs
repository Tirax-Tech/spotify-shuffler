use crate::configuration::SpotifyConfig;
use base64::Engine;
use jiff::Zoned;
use serde::Deserialize;
use std::time::{Duration, Instant};

pub struct Authenticator {
    token_url: String,
    client_id: String,
    client_secret: String,
    refresh_token: String,

    access_token: Option<String>,
    expires_at: Instant,

    semaphore: tokio::sync::Semaphore,

    http: reqwest::Client,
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

#[derive(Debug, Deserialize)]
struct TokenErrorResponse {
    error: String,
    error_description: Option<String>,
}

/// Returned when the refresh token has expired or been revoked (`invalid_grant`).
/// Per Spotify's policy this must NOT be retried — the stored token should be
/// discarded and the user must sign in again.
#[derive(Debug)]
pub struct RefreshTokenExpired;

impl std::fmt::Display for RefreshTokenExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refresh token expired or revoked (invalid_grant)")
    }
}

impl std::error::Error for RefreshTokenExpired {}

impl Authenticator {
    pub fn for_spotify(http: reqwest::Client, config: &SpotifyConfig, refresh_token: String) -> Result<Self, anyhow::Error> {
        if config.client_id.is_empty() || config.client_secret.is_empty() {
            return Err(anyhow::anyhow!("client_id and client_secret are required for authentication"));
        }
        Ok(Authenticator {
            token_url: "https://accounts.spotify.com/api/token".to_string(),
            client_id: config.client_id.clone(),
            client_secret: config.client_secret.clone(),
            refresh_token,
            access_token: None,
            expires_at: std::time::Instant::now(),
            semaphore: tokio::sync::Semaphore::new(1),
            http,
        })
    }

    /// Replace the refresh token (e.g. after re-authorization) and invalidate the
    /// cached access token so the next call fetches a fresh one.
    pub fn set_refresh_token(&mut self, refresh_token: String) {
        self.refresh_token = refresh_token;
        self.access_token = None;
        self.expires_at = Instant::now();
    }

    const EXPIRATION_BUFFER: u64 = 5 * 60; // seconds

    pub async fn get_access_token(&mut self) -> Result<String, anyhow::Error> {
        if let Some(token) = &self.access_token
            && Instant::now() < self.expires_at
        {
            return Ok(token.to_owned());
        }

        let _ = self.semaphore.acquire().await?;

        // Double-check after acquiring semaphore
        if let Some(token) = &self.access_token
            && Instant::now() < self.expires_at
        {
            return Ok(token.to_owned());
        }

        let token_response = self.refresh_token().await?;

        self.access_token = Some(token_response.access_token.clone());
        self.expires_at = Instant::now() + Duration::from_secs(token_response.expires_in - Self::EXPIRATION_BUFFER);

        if let Some(new_refresh) = token_response.refresh_token
            && !new_refresh.is_empty()
        {
            self.refresh_token = new_refresh;
            if let Err(e) = crate::token_store::save(&self.refresh_token) {
                println!("Warning: failed to persist rotated refresh token: {e}");
            }
            println!("Refreshed token was rotated");
        }

        Ok(token_response.access_token)
    }

    async fn refresh_token(&self) -> Result<TokenResponse, anyhow::Error> {
        println!("{}: Refreshing token for Spotify API", Zoned::now());

        let credentials = base64::prelude::BASE64_STANDARD.encode(format!("{}:{}", self.client_id, self.client_secret));
        let content = [("grant_type", "refresh_token"), ("refresh_token", &self.refresh_token)];
        let response = self
            .http
            .post(&self.token_url)
            .header("Authorization", format!("Basic {}", credentials))
            .form(&content)
            .send()
            .await?;
        if !response.status().is_success() {
            let status = response.status();
            let error_text = response.text().await?;

            // A `invalid_grant` error means the refresh token is expired/revoked.
            // Surface it as a distinct error so the caller can stop instead of retrying.
            if let Ok(parsed) = serde_json::from_str::<TokenErrorResponse>(&error_text)
                && parsed.error == "invalid_grant"
            {
                println!(
                    "Refresh token rejected (invalid_grant): {}",
                    parsed.error_description.as_deref().unwrap_or("no description")
                );
                return Err(RefreshTokenExpired.into());
            }

            println!("Token refresh failed {}: {}", status, error_text);
            return Err(anyhow::anyhow!("Failed to refresh token: {} - {}", status, error_text));
        }
        let token_response: TokenResponse = response.json().await?;
        Ok(token_response)
    }
}
