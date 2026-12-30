//! HopRe không cần màn hình, cho máy chủ Linux.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|word| word.to_string_lossy().into_owned()).collect();
    hopre::cli::main(&args).into()
}
