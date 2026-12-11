mod epoll;

use std::collections::HashSet;
use std::io::{self, Read, Result, Write};
use std::net::TcpStream;
use epoll::*;

fn main() -> Result<()> {
	let mut poll = Poll::new()?;
	let mut streams = Vec::new();
	let base_url = String::from("localhost");
	let addr = format!("{base_url}:8080");

	for i in 0..5 {
		let delay = (5 - i) * 1000;
		let url_path = format!("/{delay}/request-{i}");
		let request = get_request(&url_path);
		let mut stream = TcpStream::connect(&addr)?;
		stream.set_nonblocking(true)?;
		stream.write_all(request.as_bytes())?;
		// notify when fd is readable in edge-triggered mode (default is level-triggered)
		let flag = EPOLLIN | EPOLLET;
		poll.registry().register(&stream, i, flag)?;
		streams.push(stream);
	}
	
	let mut handled_ids = HashSet::new();
	let mut handled_events = 0;
	while handled_events < 5 {
		let mut events = Vec::with_capacity(10);
		match poll.poll(&mut events, None) {
			// a caught signal, or a stop and resume (ctrl-z, fg), fails epoll_wait with EINTR
			Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
			result => result?,
		}
		if events.is_empty() {
			println!("TIMEOUT");
			continue;
		}
		handled_events += handle_events(&events, &mut streams, &mut handled_ids)?;
	}
	Ok(())
}

fn get_request(path: &str) -> String {
	format!("GET {path} HTTP/1.1\r\n\
			HOST: localhost\r\n\
			Connection: close\r\n\
			\r\n"
	)
}

fn handle_events(
	events: &[epoll_event],
	streams: &mut [TcpStream],
	handled: &mut HashSet<usize>,
) -> Result<usize> {
	let mut handled_events = 0;
	for event in events {
		let index = unsafe { event.data.u64 } as usize;
		let mut data = vec![0u8; 4096];

		loop {
			match streams[index].read(&mut data) {
				Ok(n) if n == 0 => {
					if !handled.insert(index) {
						println!("DUP CLOSE: {index}");
						break;
					}
					handled_events += 1;
					println!("CLOSED: {index}");
					break;
				}
				Ok(n) => {
					let txt = String::from_utf8_lossy(&data[..n]);
					println!("RECEIVED: {index}");
					println!("{txt}\n------\n");
				}
				Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
				// interrupted before reading anything: retry, a break strands the data in ET mode
				Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
				Err(e) => return Err(e),
			}
		}
	}

	Ok(handled_events)
}
