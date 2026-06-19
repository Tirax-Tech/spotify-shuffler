//! Persistent storage for the Spotify refresh token in `token.toml`.
//!
//! This file is the sole source of the refresh token at runtime. It is written
//! by the initial authorization flow and updated when Spotify rotates the token.

const TOKEN_FILE: &str = "token.toml";

/// Load the stored refresh token, or `None` if `token.toml` is missing/empty.
pub fn load() -> Option<String> {
    let cfg = config::Config::builder()
        .add_source(config::File::with_name(TOKEN_FILE).required(false))
        .build()
        .ok()?;
    cfg.get_string("refresh_token").ok().filter(|t| !t.is_empty())
}

/// Persist the refresh token to `token.toml`, overwriting any existing value.
pub fn save(token: &str) -> anyhow::Result<()> {
    std::fs::write(TOKEN_FILE, format!("refresh_token = \"{token}\"\n"))?;
    Ok(())
}

/// Delete `token.toml`. Used when the token has expired and must be discarded.
pub fn clear() {
    if let Err(e) = std::fs::remove_file(TOKEN_FILE)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        println!("Warning: failed to remove {TOKEN_FILE}: {e}");
    }
}
