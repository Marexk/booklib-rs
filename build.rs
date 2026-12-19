fn main() {
    println!("cargo:rerun-if-changed=assets/index.html");
    println!("cargo:rerun-if-changed=assets/portal_bar.js");
    println!("cargo:rerun-if-changed=assets/oauth_bar.js");
}
