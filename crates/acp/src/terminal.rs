//! Minimal terminal manager backing the ACP `terminal/*` client methods.
//!
//! Processes are spawned without a PTY (stdin is closed) and their stdout and
//! stderr are captured into a bounded buffer. This is enough for the embedded
//! terminal tool cards used by the presenter and avoids a native PTY
//! dependency. Long-running commands are supported; `terminal/wait_for_exit`
//! polls the child without blocking the ACP dispatch loop.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Default cap on retained output per terminal (1 MiB).
pub const DEFAULT_OUTPUT_LIMIT: usize = 1024 * 1024;

/// Exit information reported to the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalExit {
    pub exit_code: Option<u32>,
    pub signal: Option<String>,
}

#[derive(Debug, Default)]
struct OutputBuffer {
    text: String,
    truncated: bool,
}

#[derive(Debug)]
struct TerminalHandle {
    child: Mutex<Child>,
    output: Mutex<OutputBuffer>,
    exit: Mutex<Option<TerminalExit>>,
    limit: usize,
}

impl TerminalHandle {
    fn append(&self, bytes: &[u8]) {
        let mut output = self.output.lock().unwrap();
        output.text.push_str(&String::from_utf8_lossy(bytes));
        if output.text.len() > self.limit {
            let excess = output.text.len() - self.limit;
            let mut cut = excess;
            while cut < output.text.len() && !output.text.is_char_boundary(cut) {
                cut += 1;
            }
            output.text.drain(..cut);
            output.truncated = true;
        }
    }
}

/// Thread-safe registry of child processes.
#[derive(Debug, Default)]
pub struct TerminalManager {
    next_id: AtomicU64,
    terminals: Mutex<HashMap<String, Arc<TerminalHandle>>>,
}

impl TerminalManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Spawn a command and return its terminal id.
    pub fn create(
        &self,
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<PathBuf>,
        output_byte_limit: Option<u64>,
    ) -> Result<String, String> {
        let mut process = Command::new(command);
        process
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            process.env(key, value);
        }
        if let Some(cwd) = cwd {
            process.current_dir(cwd);
        }

        let mut child = process
            .spawn()
            .map_err(|error| format!("failed to spawn `{command}`: {error}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "child stdout was not captured".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "child stderr was not captured".to_string())?;

        let id = format!("term-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let limit = output_byte_limit
            .map(|value| value as usize)
            .unwrap_or(DEFAULT_OUTPUT_LIMIT)
            .max(1);

        let handle = Arc::new(TerminalHandle {
            child: Mutex::new(child),
            output: Mutex::new(OutputBuffer::default()),
            exit: Mutex::new(None),
            limit,
        });

        let pipes: [Box<dyn Read + Send>; 2] = [Box::new(stdout), Box::new(stderr)];
        for mut pipe in pipes {
            let handle = Arc::clone(&handle);
            thread::Builder::new()
                .name(format!("{id}-reader"))
                .spawn(move || {
                    let mut buffer = [0_u8; 8192];
                    loop {
                        match pipe.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(read) => handle.append(&buffer[..read]),
                        }
                    }
                })
                .map_err(|error| format!("failed to start output reader: {error}"))?;
        }

        {
            let handle = Arc::clone(&handle);
            thread::Builder::new()
                .name(format!("{id}-waiter"))
                .spawn(move || {
                    loop {
                        let result = {
                            let mut child = handle.child.lock().unwrap();
                            child.try_wait()
                        };
                        match result {
                            Ok(Some(status)) => {
                                let mut exit = handle.exit.lock().unwrap();
                                *exit = Some(exit_from_status(status));
                                break;
                            }
                            Ok(None) => {}
                            Err(_) => {
                                let mut exit = handle.exit.lock().unwrap();
                                *exit = Some(TerminalExit {
                                    exit_code: None,
                                    signal: Some("wait failed".to_string()),
                                });
                                break;
                            }
                        }
                        thread::sleep(Duration::from_millis(60));
                    }
                })
                .map_err(|error| format!("failed to start terminal waiter: {error}"))?;
        }

        self.terminals.lock().unwrap().insert(id.clone(), handle);
        Ok(id)
    }

    /// Current output and exit status.
    pub fn output(&self, id: &str) -> Result<(String, bool, Option<TerminalExit>), String> {
        let handle = self.get(id)?;
        let output = handle.output.lock().unwrap();
        let exit = handle.exit.lock().unwrap().clone();
        Ok((output.text.clone(), output.truncated, exit))
    }

    /// Exit status if the process has completed.
    pub fn exit_status(&self, id: &str) -> Result<Option<TerminalExit>, String> {
        let handle = self.get(id)?;
        Ok(handle.exit.lock().unwrap().clone())
    }

    /// Kill the process without removing the terminal.
    pub fn kill(&self, id: &str) -> Result<(), String> {
        let handle = self.get(id)?;
        let mut child = handle.child.lock().unwrap();
        let _ = child.kill();
        Ok(())
    }

    /// Kill and remove the terminal.
    pub fn release(&self, id: &str) -> Result<(), String> {
        {
            let handle = self.get(id)?;
            let mut child = handle.child.lock().unwrap();
            let _ = child.kill();
        }
        self.terminals.lock().unwrap().remove(id);
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Arc<TerminalHandle>, String> {
        self.terminals
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown terminal: {id}"))
    }
}

fn exit_from_status(status: std::process::ExitStatus) -> TerminalExit {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        TerminalExit {
            exit_code: status.code().and_then(|code| u32::try_from(code).ok()),
            signal: status.signal().map(|signal| signal.to_string()),
        }
    }
    #[cfg(not(unix))]
    {
        TerminalExit {
            exit_code: status.code().and_then(|code| u32::try_from(code).ok()),
            signal: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_exit() {
        let manager = TerminalManager::new();
        let id = manager
            .create("sh", &["-c".into(), "printf hello".into()], &[], None, None)
            .unwrap();
        for _ in 0..100 {
            if manager.exit_status(&id).unwrap().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let (output, truncated, exit) = manager.output(&id).unwrap();
        assert_eq!(output, "hello");
        assert!(!truncated);
        assert_eq!(exit.unwrap().exit_code, Some(0));
        manager.release(&id).unwrap();
        assert!(manager.output(&id).is_err());
    }

    #[test]
    fn truncates_from_the_front() {
        let manager = TerminalManager::new();
        let id = manager
            .create(
                "sh",
                &["-c".into(), "printf 'abcdefghij'".into()],
                &[],
                None,
                Some(5),
            )
            .unwrap();
        for _ in 0..100 {
            if manager.exit_status(&id).unwrap().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let (output, truncated, _) = manager.output(&id).unwrap();
        assert!(truncated);
        assert!(output.len() <= 5);
        manager.release(&id).unwrap();
    }
}
