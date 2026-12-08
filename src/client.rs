//! The `mdv` binary. `mdv FILE` is a thin client: it hands the path to the resident server (starting it if needed) and exits,
//! without ever initialising GTK or WebKit. Wire format: kind byte (`O` open, `B` open + reply when loaded),
//! path bytes, NUL, activation token bytes.
use std::io::{Read, Write};
use std::os::unix::{ffi::OsStrExt, net::UnixStream, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};
use std::time::{Duration, Instant};

#[allow(dead_code)] // the server binary includes this file only for socket_path/parse
fn main() {
    let t0 = Instant::now();
    match std::env::args_os().nth(1) {
        Some(a) if a == "--server" => {
            let e = Command::new(server_exe()).exec(); // autostart entry point; exec only returns on error
            eprintln!("mdv: {e}");
            exit(1)
        }
        Some(a) if a != "-h" && a != "--help" => {
            let path = std::fs::canonicalize(&a).unwrap_or_else(|e| {
                eprintln!("mdv: {}: {e}", Path::new(&a).display());
                exit(1)
            });
            run(&path, t0)
        }
        _ => {
            eprintln!(
                "usage: mdv FILE.md      open (starts the resident server if needed)\n       mdv --server     run the server in the foreground\n\
                 keys: j/k d/u g/G scroll · o outline · t/T favourite themes · +/-/0 zoom · r reload · q close"
            );
            exit(2)
        }
    }
}

/// `mdv-server` next to this binary.
#[allow(dead_code)]
fn server_exe() -> PathBuf {
    std::env::current_exe().map(|p| p.with_file_name("mdv-server")).unwrap_or_else(|_| "mdv-server".into())
}

pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("MDV_SOCKET") {
        return p.into();
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("mdv.sock"),
        None => std::env::temp_dir().join(format!("mdv-{}.sock", std::env::var("USER").unwrap_or_default())),
    }
}

#[allow(dead_code)]
fn run(path: &Path, t0: Instant) -> ! {
    let bench = std::env::var_os("MDV_BENCH").is_some();
    // Wayland/X11 focus handoff: the launcher (Files, a terminal) gave *us* the token; the server's window needs it.
    let token = std::env::var("XDG_ACTIVATION_TOKEN").or_else(|_| std::env::var("DESKTOP_STARTUP_ID")).unwrap_or_default();
    let sock = socket_path();
    let mut s = UnixStream::connect(&sock)
        .or_else(|_| {
            start_server()?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match UnixStream::connect(&sock) {
                    Ok(s) => return Ok(s),
                    Err(e) if Instant::now() > deadline => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        })
        .unwrap_or_else(|e| {
            eprintln!("mdv: cannot reach server at {}: {e}", sock.display());
            exit(1)
        });
    let mut msg = vec![if bench { b'B' } else { b'O' }];
    msg.extend(path.as_os_str().as_bytes());
    msg.push(0);
    msg.extend(token.as_bytes());
    if let Err(e) = s.write_all(&msg).and_then(|_| s.shutdown(std::net::Shutdown::Write)) {
        eprintln!("mdv: {e}");
        exit(1)
    }
    if bench {
        let _ = s.read(&mut [0u8; 1]);
        println!("loaded in {:?}", t0.elapsed());
    }
    exit(0)
}

/// Detached: own process group (survives the terminal), no stdio, cwd `/` (doesn't pin a mount).
#[allow(dead_code)]
fn start_server() -> std::io::Result<()> {
    Command::new(server_exe())
        .env_remove("XDG_ACTIVATION_TOKEN") // forwarded per window instead; GTK would spend it on the hidden spare
        .env_remove("DESKTOP_STARTUP_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir("/")
        .process_group(0)
        .spawn()
        .map(drop)
}

/// Parse one client message: (bench, path, token).
pub fn parse(msg: &[u8]) -> Option<(bool, PathBuf, String)> {
    let (&kind, rest) = msg.split_first()?;
    let nul = rest.iter().position(|&b| b == 0)?;
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(&rest[..nul]));
    Some((kind == b'B', path, String::from_utf8_lossy(&rest[nul + 1..]).into_owned()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_messages() {
        let (b, p, t) = super::parse(b"B/a b/c.md\0tok").unwrap();
        assert!(b && p == std::path::Path::new("/a b/c.md") && t == "tok");
        assert!(super::parse(b"O/x.md").is_none());
    }
}
