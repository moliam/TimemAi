//! Installed-product entry for the bundled, independently runnable gateway.
use std::{io::ErrorKind, process::Command};

const GATEWAY: &str = include_str!("../../../docs/agent-api/feishu_gateway.py");

pub fn run(args: &[String]) -> i32 {
    let interpreters: &[&str] = if cfg!(windows) {
        &["python", "python3"]
    } else {
        &["python3"]
    };
    for interpreter in interpreters {
        let mut command = Command::new(interpreter);
        command.args(["-I", "-c", GATEWAY]).args(args);
        #[cfg(unix)]
        let result = {
            use std::os::unix::process::CommandExt;
            Err::<std::process::ExitStatus, _>(command.exec())
        };
        #[cfg(not(unix))]
        let result = command.status();
        match result {
            Ok(status) => return status.code().unwrap_or(1),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                eprintln!("Could not start the Feishu gateway: {error}");
                return 1;
            }
        }
    }
    eprintln!("Python 3.9 or later is required to run the Feishu gateway.");
    1
}
