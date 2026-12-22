//! Questions to the THX service, over a connection inside the PC.
//!
//! The service uses the library ZeroMQ, whose protocol for one question and one answer is this short: a greeting, a
//! command that says who is there, and then messages that consist of parts. See https://rfc.zeromq.org/spec/37.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::Result;

/// How long an answer may take. The service needs a few milliseconds.
const PATIENCE: Duration = Duration::from_secs(3);
/// The longest part that makes sense.
const LONGEST: u64 = 1 << 20;

/// There is another part after this one.
const MORE: u8 = 1;
/// The length has eight bytes and not one.
const LONG: u8 = 2;
const COMMAND: u8 = 4;

pub struct Socket(TcpStream);

fn problem(error: std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "The THX service does not answer".into(),
        _ => format!("Lost the THX service: {error}"),
    }
}

impl Socket {
    /// Connects to an address such as `tcp://127.0.0.1:49670`.
    pub fn connect(address: &str) -> Result<Self> {
        let place: SocketAddr = address
            .strip_prefix("tcp://")
            .and_then(|place| place.parse().ok())
            .filter(|place: &SocketAddr| place.ip().is_loopback())
            .ok_or_else(|| format!("\"{address}\" is not an address of this PC"))?;
        let stream = TcpStream::connect_timeout(&place, PATIENCE).map_err(problem)?;
        let set = || {
            stream.set_read_timeout(Some(PATIENCE))?;
            stream.set_write_timeout(Some(PATIENCE))?;
            stream.set_nodelay(true)
        };
        set().map_err(problem)?;
        let mut socket = Self(stream);
        socket.greet()?;
        Ok(socket)
    }

    fn greet(&mut self) -> Result<()> {
        // A signature, version 3.0, and that nobody has to prove who they are.
        let mut greeting = [0; 64];
        (greeting[0], greeting[9], greeting[10]) = (0xff, 0x7f, 3);
        greeting[12..16].copy_from_slice(b"NULL");
        self.write(&greeting)?;
        let mut theirs = [0; 64];
        self.read(&mut theirs)?;
        if theirs[0] != 0xff || theirs[10] < 3 || &theirs[12..17] != b"NULL\0" {
            return Err("The THX service speaks another language".into());
        }
        let mut ready = b"\x05READY".to_vec();
        for (name, value) in [("Socket-Type", "REQ"), ("Identity", "")] {
            ready.push(name.len() as u8);
            ready.extend(name.as_bytes());
            ready.extend((value.len() as u32).to_be_bytes());
            ready.extend(value.as_bytes());
        }
        self.send(COMMAND, &ready)?;
        let (flags, theirs) = self.receive()?;
        if flags & COMMAND == 0 || !theirs.starts_with(b"\x05READY") {
            return Err("The THX service refused the connection".into());
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.write_all(bytes).map_err(problem)
    }

    fn read(&mut self, bytes: &mut [u8]) -> Result<()> {
        self.0.read_exact(bytes).map_err(problem)
    }

    fn send(&mut self, flags: u8, content: &[u8]) -> Result<()> {
        let mut frame = match u8::try_from(content.len()) {
            Ok(length) => vec![flags, length],
            Err(_) => [&[flags | LONG], (content.len() as u64).to_be_bytes().as_slice()].concat(),
        };
        frame.extend(content);
        self.write(&frame)
    }

    fn receive(&mut self) -> Result<(u8, Vec<u8>)> {
        let mut flags = [0];
        self.read(&mut flags)?;
        let length = if flags[0] & LONG != 0 {
            let mut length = [0; 8];
            self.read(&mut length)?;
            u64::from_be_bytes(length)
        } else {
            let mut length = [0];
            self.read(&mut length)?;
            length[0].into()
        };
        if length > LONGEST {
            return Err("The THX service sent something too long".into());
        }
        let mut content = vec![0; length as usize];
        self.read(&mut content)?;
        Ok((flags[0], content))
    }

    /// Sends the parts of a question, and returns those of the answer.
    pub fn ask(&mut self, parts: &[Vec<u8>]) -> Result<Vec<Vec<u8>>> {
        // An empty part comes before the others.
        self.send(MORE, &[])?;
        for (index, part) in parts.iter().enumerate() {
            self.send(if index + 1 < parts.len() { MORE } else { 0 }, part)?;
        }
        let mut answer = Vec::new();
        loop {
            let (flags, content) = self.receive()?;
            if flags & COMMAND != 0 {
                continue;
            }
            answer.push(content);
            if flags & MORE == 0 {
                break;
            }
        }
        if !answer.first().is_some_and(Vec::is_empty) {
            return Err("The THX service answered in another form than expected".into());
        }
        answer.remove(0);
        Ok(answer)
    }
}
