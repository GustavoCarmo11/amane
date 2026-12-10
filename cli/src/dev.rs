use std::fs::{self, File, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cargo;
use crate::{paths, project, watch};

pub fn run() -> ExitCode {
    let project = project::prepare();

    let source = paths::config().join("src");

    let restart = match RestartGate::new(&project) {
        Ok(gate) => gate,
        Err(error) => {
            eprintln!("failed to create the development restart guard: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut shell = None;

    loop {
        // taken before building, so a save during the build still starts another one
        let before = watch::snapshot(&source);

        // a failed build keeps the old shell on screen while the error is fixed
        if cargo::build(&project) {
            if let Err(error) = stop(&mut shell, &restart.file) {
                eprintln!("failed to safely restart amane: {error}");
                return ExitCode::FAILURE;
            }

            shell = start(&project, &restart.path);
        }

        watch::wait_for_change(&source, before);

        println!("change found, rebuilding");
    }
}

fn start(project: &Path, restart_path: &Path) -> Option<Child> {
    let binary = cargo::binary(project);

    let Ok(child) = Command::new(&binary)
        .env("AMANE_DEV_RESTART_GUARD", restart_path)
        .spawn()
    else {
        eprintln!("failed to start {}", binary.display());

        return None;
    };

    Some(child)
}

fn stop(shell: &mut Option<Child>, restart: &File) -> io::Result<()> {
    let Some(child) = shell else {
        return Ok(());
    };

    // Both this supervisor and the Wayland session-lock client take this guard.
    // Hold it until the old process is gone so it cannot start a lock mid-restart.
    match restart.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            println!("session locked, waiting to restart after unlock");
            restart.lock()?;
        }
        Err(TryLockError::Error(error)) => return Err(error),
    }

    let result = (|| {
        if child.try_wait()?.is_none() {
            child.kill()?;
            child.wait()?;
        }
        Ok(())
    })();
    let released = restart.unlock();
    result.and(released)?;
    *shell = None;
    Ok(())
}

struct RestartGate {
    path: PathBuf,
    file: File,
}

impl RestartGate {
    fn new(project: &Path) -> io::Result<Self> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = project.join(format!("dev-{}-{timestamp}.lock", process::id()));
        let file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        Ok(Self { path, file })
    }
}

impl Drop for RestartGate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_waits_for_the_lock_owner() {
        let gate = RestartGate::new(&std::env::temp_dir()).unwrap();
        let locker = File::options().write(true).open(&gate.path).unwrap();
        locker.try_lock().unwrap();
        assert!(matches!(
            gate.file.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
        locker.unlock().unwrap();
        gate.file.try_lock().unwrap();
        assert!(matches!(locker.try_lock(), Err(TryLockError::WouldBlock)));
    }
}
