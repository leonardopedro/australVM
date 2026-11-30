// A one-shot loopback server for NetProbe.aum. It binds 127.0.0.1:39517,
// writes `ready` once the port is bound, accepts one connection, expects
// `PING` and answers `PONG`. Nothing here is privileged: it is the external
// peer the capability grants, not part of the module under test.

use std::io::{Read, Write};
use std::net::TcpListener;

fn main() {
    let ready = std::env::args().nth(1).expect("usage: loopback <ready-file>");
    let listener = TcpListener::bind(("127.0.0.1", 39517)).expect("bind 127.0.0.1:39517");
    std::fs::write(&ready, b"ready\n").expect("write ready marker");
    let (mut stream, _) = listener.accept().expect("accept one connection");
    let mut request = [0u8; 4];
    stream.read_exact(&mut request).expect("read request");
    assert_eq!(&request, b"PING", "unexpected request");
    stream.write_all(b"PONG").expect("write reply");
}
