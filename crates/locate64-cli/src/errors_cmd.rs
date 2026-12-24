//! `errors <database>`: the stored Error list of its last succeeded Update.
use crate::cli::ErrorsArgs;
use crate::{Env, Failure, emit};
use locate64_core::{error_list_path, read_error_list};

pub fn run(env: &Env, args: &ErrorsArgs) -> Result<u8, Failure> {
    let name = &args.database;
    if env.config.database(name).is_none() {
        return Err(Failure(format!("unknown database `{name}`")));
    }
    // not `load_error_list`: an unreadable list must not read as no errors
    let path = error_list_path(&env.data_dir, name);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(Failure(format!("cannot read {}: {e}", path.display()))),
    };
    let list = read_error_list(&bytes)
        .map_err(|e| Failure(format!("cannot read {}: {e}", path.display())))?;
    emit(|o| {
        list.errors
            .iter()
            .try_for_each(|e| writeln!(o, "{}: {}", e.path, e.message))
    })?;
    Ok(0)
}
