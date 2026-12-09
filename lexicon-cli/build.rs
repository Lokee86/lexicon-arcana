use std::env;

fn main() {
    let version = env::var("LEXICON_VERSION").unwrap_or_else(|_| {
        env::var("CARGO_PKG_VERSION").expect("Cargo must provide CARGO_PKG_VERSION")
    });
    println!("cargo:rustc-env=LEXICON_VERSION={version}");
    println!("cargo:rerun-if-env-changed=LEXICON_VERSION");
}
