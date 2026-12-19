#[cfg(target_os = "linux")]
mod desktop;
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    desktop::run()
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The native preview currently supports Linux only.");
    std::process::exit(1);
}
