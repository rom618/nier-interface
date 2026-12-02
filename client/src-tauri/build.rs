fn main() {
    if std::env::var("PROFILE").as_deref() == Ok("release") && tauri_build::is_dev() {
        panic!("release build without the embedded front-end: it would load devUrl localhost:5173 and show Connection refused. Build from client/ with: npm run tauri build -- --no-bundle");
    }
    tauri_build::build()
}
