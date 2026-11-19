//! Seed validation and the file side of seeding.
use crate::{Seed, StartError};
use std::path::Path;

fn invalid(entity: String, problem: &str) -> StartError {
    StartError::Seed {
        entity,
        problem: problem.into(),
    }
}

/// Rejects names that core does not accept (they become file names in the
/// data directory) and index sources that are not files.
pub fn validate(seed: &Seed) -> Result<(), StartError> {
    for db in &seed.databases {
        let entity = format!("database `{}`", db.name);
        if !locate64_core::valid_database_name(&db.name) {
            return Err(invalid(
                entity,
                "the name must be letters, digits, `_`, `-` or `.`, and not start with `.`",
            ));
        }
        if let Some(src) = &db.index_source
            && !src.is_file()
        {
            return Err(invalid(entity, "the index source is not a file"));
        }
    }
    Ok(())
}

/// Installs a Database's seeded Index where the Server reads it, only when
/// the Database has no Index yet: a restart must never replace an Index that
/// an Update has since made newer.
pub fn install_indexes(seed: &Seed, data_dir: &Path) -> Result<(), StartError> {
    for db in &seed.databases {
        let Some(src) = &db.index_source else {
            continue;
        };
        let dest = locate64_core::index_path(data_dir, &db.name);
        if dest.exists() {
            continue;
        }
        let tmp = dest.with_extension("l64.tmp");
        std::fs::copy(src, &tmp)?;
        std::fs::rename(&tmp, &dest)?;
    }
    Ok(())
}
