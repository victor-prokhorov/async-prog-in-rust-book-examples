# Async Rust, one layer down

Worked examples from *Asynchronous Programming in Rust* (Carl Fredrik Samson).
No crates. No runtime. Just the syscalls tokio stands on.

- **`raw-syscall/`**: `write(2)` without libc, in four registers and one `syscall`. x86_64 Linux.
- **`event-queue/`**: epoll from scratch, shaped like mio. `Poll` wraps `epoll_wait`, `Registry` wraps `epoll_ctl`, and the token travels in `data.u64`.

```sh
cargo run --manifest-path raw-syscall/Cargo.toml
cargo run --manifest-path event-queue/Cargo.toml   # needs delayserver on :8080
```

[`delayserver`](https://github.com/PacktPublishing/Asynchronous-Programming-in-Rust/tree/main/delayserver) lives in the book's repo: `cargo install --path delayserver && delayserver`.

## The epoll contract

mio, and so tokio, registers everything edge-triggered. None of this is optional:
break a clause and you ship a hang, a leak or a heap overflow.

```rust
// unsafe elided
let epfd = epoll_create1(EPOLL_CLOEXEC);                   // just an fd: Drop closes it
sock.set_nonblocking(true)?;                               // §2
let mut ev = epoll_event { events: EPOLLIN | EPOLLET, data: epoll_data { u64: token } };
epoll_ctl(epfd, EPOLL_CTL_ADD, sock.as_raw_fd(), &mut ev); // §3

loop {
    let n = epoll_wait(epfd, evs.as_mut_ptr(), evs.capacity() as i32, -1);
    if n < 0 {
        let e = io::Error::last_os_error();                // §7: errno first
        if e.kind() == Interrupted { continue }            // §4
        return Err(e);
    }
    evs.set_len(n as usize);                               // the kernel filled n slots
    for ev in &evs {
        let conn = &mut conns[ev.data.u64 as usize];       // token → state (§5)
        loop {                                             // §2: drain
            match conn.read(&mut buf) {
                Ok(0) => break,                            // EOF, if buf isn't empty: §6
                Ok(n) => consume(&buf[..n]),
                Err(e) if e.kind() == WouldBlock => break, // drained: back to epoll_wait
                Err(e) if e.kind() == Interrupted => continue, // §4
                Err(e) => return Err(e),
            }
        }
    }
}
```

**§1 Readiness, not completion.** epoll tells you that you *can* read without blocking. The read is still yours. (io_uring and IOCP tell you the read is *done*.) The kernel keeps the interest list, so you pay per ready fd, not per watched fd. Regular files get `EPERM` because disk has no readiness. That's why `tokio::fs` runs on a thread pool, and it's the gap io_uring fills.

**§2 Edge-triggered: drain until `WouldBlock`, on non-blocking fds.** Level reports a state. Edge reports an arrival. Leftover bytes never fire again; only new bytes do. If the peer is waiting for your reply, no new bytes are coming, and you deadlock. A blocking fd hangs on the final read, the one that should have returned `WouldBlock`.

**§3 Registration is race-free.** If you add an fd that is already readable, it fires at once, in edge mode too. Writing the request first and registering after loses nothing.

**§4 `EINTR` is weather, not an error.** A caught signal makes `epoll_wait` fail with `EINTR`, and so does Ctrl-Z followed by `fg`. Loop. `read` has the same contract: on `Interrupted`, retry. In edge mode, a `break` leaves bytes behind until new ones arrive, which may be never.

**§5 Events are hints.** They can be spurious, duplicated or stale. Data and FIN are separate wakeups, so a stream gets one event or two depending on timing, and your handlers must be idempotent. `EPOLLHUP` and `EPOLLERR` arrive whether you asked for them or not. `EPOLLRDHUP` reports the FIN without a read.

**§6 `EPOLL_CTL_DEL`, then `close`.** epoll tracks the open file *description*, not the fd number. While a `dup` or a `fork` child keeps the description alive, `close` deregisters nothing, and events keep arriving for an fd you already closed.

**§7 The ABI is byte-exact.** `epoll_event` is `packed` on x86_64 only: 12 bytes there, 16 on aarch64. Pack it on aarch64 and the kernel writes 16-byte entries into 12-byte slots. You get garbage tokens, and once more than ¾ of the capacity fills, a heap overflow. `data` is 8 bytes the kernel never reads: store a token, not a pointer, and read back the union field you wrote. On a negative return, read errno before anything else runs, `println!` included.

## Known defects

Each one is real. Fix it, then tick it.

- [ ] `event-queue/src/epoll.rs:16`: `packed` is unconditional, so the layout is wrong on aarch64 (§7). The book's repo fixed this ([#5](https://github.com/PacktPublishing/Asynchronous-Programming-in-Rust/issues/5)) with `#[cfg_attr(target_arch = "x86_64", repr(packed))]`.
- [ ] `event-queue/src/epoll.rs:81`: `EINTR` is returned as an error (§4). Ctrl-Z then `fg` kills the program with `Os { code: 4, kind: Interrupted, … }`.
- [ ] `event-queue/src/epoll.rs:80`: `println!` runs between the failed syscall and `last_os_error()` (§7).
- [ ] `event-queue/src/epoll.rs:65`: `epoll_create(1)` has no `CLOEXEC`, so the epfd leaks into every exec'd child. std opens every fd with `CLOEXEC`. Use `epoll_create1(EPOLL_CLOEXEC)`, as mio does.
- [ ] `event-queue/src/main.rs:76`: on `Interrupted` the loop does `break`. The contract says `continue` (§4).
- [ ] `raw-syscall/src/main.rs:34`: `syscall` overwrites `rcx` (with rip) and `r11` (with rflags), and the asm declares neither. That is UB that happens to work. Add `out("rcx") _, out("r11") _`. The book has the same bug.

## In one line

Register non-blocking fds with a token, sleep in `epoll_wait`, retry `EINTR`, map tokens to state and drain to `WouldBlock`. Trust no event: each one is a hint that may come twice, late, or from a ghost.
