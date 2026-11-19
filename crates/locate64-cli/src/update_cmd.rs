use crate::cli::UpdateArgs;
use crate::{Env, Failure, emit};
use locate64_core::{DatabaseDef, UpdateOptions, update_with};
use std::time::Instant;

pub fn run(env: &Env, args: &UpdateArgs) -> Result<u8, Failure> {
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
            }
        }
    }
    Ok(if failed > 0 { 2 } else { 0 })
}
