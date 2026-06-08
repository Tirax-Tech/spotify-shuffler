use std::path::PathBuf;
use std::{env, fs};

fn main() {
    // Re-copy only when the source file changes.
    println!("cargo:rerun-if-changed=appsettings.toml");

    // OUT_DIR = target/<profile>/build/<crate>-<hash>/out
    // Walk up 3 levels to reach target/<profile>/, where the binary lands.
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target_dir = out_dir
        .ancestors()
        .nth(3)
        .expect("OUT_DIR should have at least 3 ancestors");

    let dest = target_dir.join("appsettings.toml");
    fs::copy("appsettings.toml", &dest)
        .expect("failed to copy appsettings.toml to output dir");
}