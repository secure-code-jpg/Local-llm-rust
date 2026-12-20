#![forbid(unsafe_code)]
mod worker;

fn main() -> std::process::ExitCode {
    worker::start(sandbox::Role::Gpu)
}
