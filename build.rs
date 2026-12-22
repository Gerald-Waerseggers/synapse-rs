//! Puts the icon into both programs.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.rc");
    println!("cargo::rerun-if-changed=assets/synapse-rs.ico");
    let programs = ["synapse-rs", "synapse-rs-settings"];
    embed_resource::compile_for("assets/icon.rc", programs, embed_resource::NONE).manifest_optional().unwrap();
}
