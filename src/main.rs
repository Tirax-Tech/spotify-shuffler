mod configuration;
mod oauth;
mod playlist_worker;
mod spotify_setup;
mod token_store;

fn main() -> anyhow::Result<()> {
    let environment = std::env::var("RUST_ENVIRONMENT").unwrap_or_else(|_| "production".to_string());
    println!("Environment: {}", environment);

    let environment_config_file = format!("appsettings.{}.toml", environment);

    let config_source = config::Config::builder()
        .add_source(config::File::with_name("appsettings.toml"))
        .add_source(config::File::with_name(environment_config_file.as_str()).required(false))
        .build()
        .unwrap();
    let config: configuration::Config = config_source.try_deserialize().unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();

    // The refresh token lives only in token.toml. If it's missing, run the
    // one-time browser authorization, persist it, then continue into the poll loop.
    let refresh_token = match token_store::load() {
        Some(token) => token,
        None => {
            println!("No token.toml found — starting authorization...");
            let token = rt.block_on(spotify_setup::run(&config.spotify.client_id, &config.spotify.client_secret))?;
            token_store::save(&token)?;
            println!("Saved refresh token to token.toml");
            token
        }
    };

    rt.block_on(playlist_worker::run(config, refresh_token));

    println!("Done.");
    Ok(())
}
