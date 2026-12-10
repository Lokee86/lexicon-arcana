use std::io::{self, Write};
use std::process::ExitCode;

use pitlord_cli::run_with_writers;

fn main() -> ExitCode {
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match run_with_writers(&cli_args, &mut stdout, &mut stderr) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            let _ = writeln!(stderr, "pitlord: {err}");
            ExitCode::from(2)
        }
    }
}
