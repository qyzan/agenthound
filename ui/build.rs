//! Tauri's code generation, only when the shell is being built (`--features desktop`).
//!
//! A default workspace build (tests, clippy) must not need Tauri's build step, which is why it
//! is behind the same feature as the `tauri` dependency.

fn main() {
    #[cfg(feature = "desktop")]
    tauri_build::build();
}
