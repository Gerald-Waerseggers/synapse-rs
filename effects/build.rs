//! Makes the library the same each time it is built from the same code.

fn main() {
    // Otherwise the time is in it, and the settings window would offer an update after each build.
    println!("cargo::rustc-cdylib-link-arg=/Brepro");
    println!("cargo::rerun-if-changed=build.rs");
}
