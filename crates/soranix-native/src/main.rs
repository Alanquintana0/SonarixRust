#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
mod desktop;

#[cfg(target_os = "windows")]
fn configure_windows_runtime() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let prefix = if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    // The packaged Fontconfig configuration includes our fallback fonts.
    if prefix.join("etc/fonts/fonts.conf").is_file()
        && std::env::var_os("PANGOCAIRO_BACKEND").is_none()
    {
        // Pango reads UCRT's getenv cache, separate from the Win32 environment.
        #[link(name = "ucrtbase")]
        extern "C" {
            fn _putenv_s(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> i32;
        }
        // Both strings are static and NUL-terminated, before GTK starts threads.
        unsafe { _putenv_s(c"PANGOCAIRO_BACKEND".as_ptr(), c"fc".as_ptr()) };
    }
    for (var, rel, is_dir) in [
        ("GST_PLUGIN_PATH_1_0", "lib/gstreamer-1.0", true),
        ("GIO_EXTRA_MODULES", "lib/gio/modules", true),
        ("GSETTINGS_SCHEMA_DIR", "share/glib-2.0/schemas", true),
        ("SSL_CERT_FILE", "etc/ssl/certs/ca-bundle.crt", false),
    ] {
        if std::env::var_os(var).is_none() {
            let candidate = prefix.join(rel);
            let exists = if is_dir {
                candidate.is_dir()
            } else {
                candidate.is_file()
            };
            if exists {
                std::env::set_var(var, candidate);
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "windows")]
    configure_windows_runtime();
    desktop::run()
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn main() {
    eprintln!("Soranix currently supports Linux, Windows, and macOS.");
    std::process::exit(1);
}
