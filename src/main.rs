mod configuration;

fn main() {
    let environment = std::env::var("RUST_ENVIRONMENT").unwrap_or_else(|_| "production".to_string());
    println!("Environment: {}", environment);

    let environment_config_file = format!("appsettings.{}.toml", environment);

    let config_source = config::Config::builder()
        .add_source(config::File::with_name("appsettings.toml"))
        .add_source(config::File::with_name(environment_config_file.as_str()).required(false))
        .build()
        .unwrap();
    let config: configuration::Config = config_source.try_deserialize().unwrap();

    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|arg| arg == "--setup") {
        println!("Client ID: {}", config.spotify.client_id);
        println!("Interval: {:?}", config.spotify.polling_interval);
        return;
    }

    println!("Done.");
}
