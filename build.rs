// Embed the icon (MSVC linker). After changing icon.ico, run in src: rc /fo icon.res icon.rc
fn main() {
    println!("cargo:rerun-if-changed=src/icon.res");
    println!("cargo:rustc-link-arg-bins={}/src/icon.res", std::env::var("CARGO_MANIFEST_DIR").unwrap());
}
