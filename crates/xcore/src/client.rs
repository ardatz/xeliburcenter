use crate::proto::{Request, Response};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

/// Windows'ta servis adlandırılmış boruyla konuşur (henüz yazılmadı).
#[cfg(windows)]
pub const WINDOWS_PIPE: &str = r"\\.\pipe\xeliburcenter";

/// Servise tek bir istek gönderir ve yanıtı bekler.
pub fn request(socket: &Path, req: &Request) -> std::io::Result<Response> {
    let mut line = serde_json::to_string(req).map_err(std::io::Error::other)?;
    line.push('\n');
    let mut resp = String::new();

    #[cfg(unix)]
    {
        use std::time::Duration;
        let mut s = std::os::unix::net::UnixStream::connect(socket)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        s.write_all(line.as_bytes())?;
        BufReader::new(s).read_line(&mut resp)?;
    }
    #[cfg(windows)]
    {
        let _ = socket;
        // Tüm boru örnekleri meşgulse (ERROR_PIPE_BUSY = 231) kısa süre yeniden dene.
        let mut tries = 0;
        let mut s = loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(WINDOWS_PIPE) {
                Ok(f) => break f,
                Err(e) if e.raw_os_error() == Some(231) && tries < 40 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => return Err(e),
            }
        };
        s.write_all(line.as_bytes())?;
        s.flush()?;
        BufReader::new(s).read_line(&mut resp)?;
    }

    serde_json::from_str(&resp).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}
