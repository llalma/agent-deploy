use std::io::{BufRead, BufReader};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;

/// Runs a command, captures its stdout/stderr, and prefixes every line
/// before printing it to the console.
pub fn run_with_prefix(cmd: &mut Command, prefix: &str) -> std::io::Result<ExitStatus> {
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    // cmd.env("TF_LOG", "DEBUG");

    let mut child = cmd.spawn()?;

    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        // Don't leave an orphaned process behind if the pipes are unavailable
        let _ = child.kill();
        let _ = child.wait();
        return Err(std::io::Error::other(
            "Failed to capture child stdout/stderr",
        ));
    };

    let prefix_out = prefix.to_string();
    let stdout_thread = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            println!("{} {}", prefix_out, line);
        }
    });

    let prefix_err = prefix.to_string();
    let stderr_thread = thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            eprintln!("{} {}", prefix_err, line);
        }
    });

    let status = child.wait()?;

    // Ensure threads finish cleaning up their output buffers
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();

    Ok(status)
}
