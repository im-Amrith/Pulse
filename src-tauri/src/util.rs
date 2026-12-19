//! Small helpers shared by the modules.
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Last part of a path, splitting on both / and \ (Claude Code may report Windows or POSIX paths on any OS).
pub fn base_name(p: &str) -> String {
    p.split(['/', '\\']).rfind(|x| !x.is_empty()).unwrap_or("").to_string()
}

/// Shortens to at most `n` characters, ending with "…" when cut.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

/// The last `n` non-empty lines, each clipped to `w` characters.
pub fn lines(s: &str, n: usize, w: usize) -> Vec<String> {
    let all: Vec<String> = s.split('\n').map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect();
    all[all.len().saturating_sub(n)..].iter().map(|l| clip(l, w)).collect()
}

/// Runs a command without flashing a console window on Windows.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Runs a command and returns its stdout, or None if it failed or took longer than `timeout_ms`.
pub fn run_output(mut cmd: std::process::Command, timeout_ms: u64) -> Option<String> {
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut s);
        s
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().ok()?;
                return status.success().then(|| String::from_utf8_lossy(&out).into_owned());
            }
            Ok(None) if start.elapsed().as_millis() as u64 > timeout_ms => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers() {
        assert_eq!(base_name("C:\\Users\\me\\aurora-web\\"), "aurora-web");
        assert_eq!(base_name("/a/b/Navbar.tsx"), "Navbar.tsx");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abc", 4), "abc");
        assert_eq!(lines("a\n\nb  \r\nc\nd", 2, 10), vec!["c", "d"]);
    }
}
