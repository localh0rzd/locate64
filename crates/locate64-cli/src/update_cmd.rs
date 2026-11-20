use crate::cli::{Cli, UpdateArgs};
use crate::{Env, Failure, emit, load_env};
use locate64_core::{DatabaseDef, UpdateOptions, update_with};
use std::time::Instant;

pub fn run(cli: &Cli, args: &UpdateArgs) -> Result<u8, Failure> {
    let mut failures = Vec::new();
    // loading the config is part of the run: its failure is logged too
    let result = load_env(cli).and_then(|env| run_updates(&env, args, &mut failures));
    if let Some(log) = &args.log {
        let line = match &result {
            Ok(0) => "ok".to_string(),
            Ok(_) => format!("error: {}", failures.join("; ")),
            Err(Failure(message)) => format!("error: {message}"),
        };
        append_log_line(log, &line)?;
    }
    result
}

/// One line `<UTC time> <result>`, newlines in `result` flattened.
fn append_log_line(log: &std::path::Path, result: &str) -> Result<(), Failure> {
    use std::io::Write;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let t = locate64_core::civil_from_unix(secs);
    let line = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z {}\n",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        result.replace(['\n', '\r'], " ")
    );
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?
        .write_all(line.as_bytes())?;
    Ok(())
}

fn run_updates(env: &Env, args: &UpdateArgs, failures: &mut Vec<String>) -> Result<u8, Failure> {
    let all = env.config.databases();
    if all.is_empty() {
        return Err(Failure("the config defines no databases".into()));
    }
    let chosen: Vec<&DatabaseDef> = if args.databases.is_empty() {
        all.iter().collect()
    } else {
        let mut seen = std::collections::HashSet::new();
        args.databases
            .iter()
            .filter(|name| seen.insert(name.as_str()))
            .map(|name| {
                env.config
                    .database(name)
                    .ok_or_else(|| Failure(format!("unknown database `{name}`")))
            })
            .collect::<Result<_, _>>()?
    };
    let options = UpdateOptions::default().wait(args.wait);
    let mut failed = 0;
    for db in chosen {
        emit(|o| writeln!(o, "updating {}...", db.name()))?;
        let started = Instant::now();
        match update_with(db, &env.data_dir, &options) {
            Ok(report) => {
                let errors = report.errors();
                emit(|o| {
                    writeln!(
                        o,
                        "{}: {} entries in {:.2?}, {} errors",
                        db.name(),
                        report.entries(),
                        started.elapsed(),
                        errors.count()
                    )
                })?;
                for e in errors.paths() {
                    eprintln!("  {}: {}", e.path, e.message);
                }
            }
            Err(e) => {
                failed += 1;
                eprintln!("error: {}: {e}", db.name());
                failures.push(format!("{}: {e}", db.name()));
            }
        }
    }
    Ok(if failed > 0 { 2 } else { 0 })
}
