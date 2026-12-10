#[cfg(feature = "tauri-ui")]
fn main() {
    tauri_build::build();
}

#[cfg(not(feature = "tauri-ui"))]
fn main() {}
