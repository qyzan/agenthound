//! IPC socket client for communicating with the agenthound daemon.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

/// Connect to the daemon's IPC socket.
pub fn connect(socket_path: &str) -> std::io::Result<UnixStream> {
    UnixStream::connect(socket_path)
}

/// Send a JSON request and read a JSON response.
pub fn request(socket_path: &str, request_json: &str) -> std::io::Result<String> {
    let mut stream = connect(socket_path)?;
    writeln!(stream, "{}", request_json)?;
    let mut reader = BufReader::new(&stream);
    let mut response = String::new();
    reader.read_line(&mut response)?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ipc_client_module_exists() {
        // Smoke test that the module compiles
    }
}
