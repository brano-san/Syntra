mod bench;
#[cfg(windows)]
mod launch;

use melro_lab::{corpus, fake, procstat, seed::Seed};
use std::io::{self, Write};

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        #[cfg(windows)]
        ["launch", exe, folder] => launch::run(exe.as_ref(), folder.as_ref()),
        ["seed", folder, rest @ ..] => {
            let mut seed = Seed { words: 0, sessions: 0, large: 1 };
            for pair in rest.chunks(2) {
                match pair {
                    ["--words", n] => seed.words = n.parse().map_err(|_| invalid("invalid word count"))?,
                    ["--sessions", n] => seed.sessions = n.parse().map_err(|_| invalid("invalid session count"))?,
                    ["--large", n] => seed.large = n.parse().map_err(|_| invalid("invalid large session count"))?,
                    _ => return Err(invalid("expected --words N --sessions M [--large K]")),
                }
            }
            seed.create(folder.as_ref()).map_err(io::Error::other)?;
            println!("{}", serde_json::to_string(&seed)?);
            Ok(())
        }
        ["fake-claude", rest @ ..] => fake::run(fake::Provider::Claude, rest),
        ["fake-codex", rest @ ..] => fake::run(fake::Provider::Codex, rest),
        ["corpus", rest @ ..] => {
            let mut words = None;
            let mut style = melro_lab::Style::Mixed;
            let mut seed = 0;
            for pair in rest.chunks(2) {
                match pair {
                    ["--words", n] => words = Some(n.parse().map_err(|_| invalid("invalid word count"))?),
                    ["--style", s] => style = s.parse().map_err(invalid)?,
                    ["--seed", s] => seed = s.parse().map_err(|_| invalid("invalid seed"))?,
                    _ => return Err(invalid("expected --words N [--style STYLE] [--seed S]")),
                }
            }
            let mut out = io::BufWriter::new(io::stdout().lock());
            for event in corpus(words.ok_or_else(|| invalid("missing --words"))?, style, seed) {
                serde_json::to_writer(&mut out, &event)?;
                writeln!(out)?;
            }
            out.flush()
        }
        ["bench", suite] => bench::run(suite),
        ["procstat", pid] | ["procstat", pid, "--tree"] => procstat::run(pid.parse().map_err(|_| invalid("invalid pid"))?, args.len() == 3),
        _ => Err(invalid("melro-lab seed DIR --words N --sessions M [--large K] | launch EXE DIR | fake-claude | fake-codex | corpus --words N [--style STYLE] [--seed S] | bench core|layout | procstat PID [--tree]")),
    }
}
