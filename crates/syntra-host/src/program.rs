use crate::server;
use std::io;
use std::process::ExitCode;

pub fn run_if_asked() -> Option<ExitCode> {
    let outcome = match std::env::args().nth(1).as_deref()? {
        "serve" => server::serve(io::stdin(), io::stdout()).map_err(|error| error.to_string()),
        #[cfg(unix)]
        "reap" => server::reap().map_err(|error| error.to_string()),
        "probe" => serde_json::to_writer(io::stdout().lock(), &server::facts()).map_err(|error| error.to_string()),
        _ => return None,
    };
    Some(match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("syntra host: {error}");
            ExitCode::FAILURE
        }
    })
}
