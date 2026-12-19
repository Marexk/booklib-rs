fn main() {
    // Emit Windows subsystem pragma only in release builds if desired;
    // keep console hidden on Windows GUI release builds via #![cfg_attr] in main.rs.
    println!("cargo:rerun-if-changed=assets/index.html");
    println!("cargo:rerun-if-changed=assets/portal_bar.js");
}
