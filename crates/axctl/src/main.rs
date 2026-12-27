fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && matches!(args[1].as_str(), "--version" | "-v" | "version") {
        let version = option_env!("AXCTL_VERSION").unwrap_or("dev");
        println!("axctl {version}");
        return;
    }
    eprintln!("axctl: Rust binary skeleton; see main dispatch port");
    std::process::exit(2);
}
