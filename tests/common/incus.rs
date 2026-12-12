//! Incus's socket as devbox's library asks it whether the VM sleeps (`devbox status`'s own call),
//! played from one word: `running` is `Running`, `stopped` is `Stopped` with its memory saved,
//! anything else is that word.

use std::path::Path;
use std::sync::{Arc, Mutex};

use cestmoi::host::{Conn, FixtureHost};

pub const INCUS: &str = "/var/lib/incus/unix.socket";

/// One connection, answering `GET /1.0/instances/devbox` with the VM's state.
#[derive(Debug)]
struct Incus {
    asked: Vec<u8>,
    answer: Option<std::io::Cursor<Vec<u8>>>,
    vm: Arc<Mutex<&'static str>>,
}

impl std::io::Read for Incus {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let vm = Arc::clone(&self.vm);
        let answer = self.answer.get_or_insert_with(|| {
            let word = vm.lock().unwrap().split(' ').next().unwrap().to_string();
            let status = match word.as_str() {
                "running" => "Running".to_string(),
                "stopped" => "Stopped".to_string(),
                other => other.to_string(),
            };
            let body = serde_json::json!({"type": "sync", "status": "Success", "status_code": 200, "metadata": {"name": "devbox", "status": status, "type": "virtual-machine", "stateful": true}}).to_string();
            std::io::Cursor::new(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .into_bytes(),
            )
        });
        answer.read(buffer)
    }
}

impl std::io::Write for Incus {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.asked.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Conn for Incus {
    fn set_timeout(&mut self, _: Option<std::time::Duration>) -> std::io::Result<()> {
        Ok(())
    }
}

/// Answer Incus's socket on `fixture` from `vm`'s word, as it is when asked.
pub fn serve(fixture: &FixtureHost, vm: &Arc<Mutex<&'static str>>) {
    let vm = Arc::clone(vm);
    fixture.set_unix(
        Path::new(INCUS),
        Arc::new(move || Ok(Box::new(Incus { asked: Vec::new(), answer: None, vm: Arc::clone(&vm) }) as Box<dyn Conn>)),
    );
}
