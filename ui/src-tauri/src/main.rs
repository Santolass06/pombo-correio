// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // WebKitGTK's DMABUF renderer does not work with the ARM board's GPU
    // (VideoCore VII) and the window comes out covered in white and black
    // blotches. Turning it off goes back to software compositing, which on an
    // ARM board is perfectly acceptable: the interface is static. Only ARM Linux
    // is touched, so as not to penalize x86-64, which does well on the
    // accelerated path. An already set value is respected, for whoever wants to
    // force the opposite.
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: start of main, before there are other threads; no other code can
        // be reading the environment at the same time.
        unsafe {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }

    pombo_app_lib::run();
}
