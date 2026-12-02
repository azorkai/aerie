#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

const HELP: &str = "aerie - a lightweight native Bluesky desktop client

USAGE:
  aerie              start the app
  aerie --version    print the version
  aerie --help       print this help

Settings live in the platform config directory (override with AERIE_CONFIG_DIR).
Session tokens are kept in the operating system's credential store.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_console();
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("aerie=info,warn"))
        .format_timestamp_millis()
        .init();

    let result = match args.first().map(String::as_str) {
        None => aerie::app::run(),
        Some("--version" | "-V") => {
            println!("aerie {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some(other) => {
            eprintln!("unknown option: {other}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("aerie: {e:#}");
        std::process::exit(1);
    }
}

/// Release builds use the GUI subsystem; reattach to the parent console so `--help` prints.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
