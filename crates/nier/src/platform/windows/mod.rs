pub mod dirs;
pub mod files;
mod handle;
pub mod ipc;
pub mod proc;
mod security;
pub mod service;
pub mod shell;
pub mod term;

pub fn not_built(name: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, format!("{name}: not built yet on Windows"))
}
