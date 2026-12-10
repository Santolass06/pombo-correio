#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
#[expect(unsafe_code, reason = "set_var is unsafe since edition 2024")]
fn software_compositing_where_the_arm_gpu_blots_the_window() {
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: first thing in main, before any other thread reads the environment.
        unsafe {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }
}

fn main() {
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    software_compositing_where_the_arm_gpu_blots_the_window();

    pombo_app_lib::run();
}
