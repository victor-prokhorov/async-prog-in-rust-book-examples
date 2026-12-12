# Async Rust, one layer down

<details>
<summary><h2>Intro</h2></summary>

Worked examples from *Asynchronous Programming in Rust* (Carl Fredrik Samson).
No crates. No runtime. Just the syscalls tokio stands on.

- **`raw-syscall/`**: `write(2)` without libc, in four registers and one `syscall`. x86_64 Linux.
- **`event-queue/`**: epoll from scratch, shaped like mio. `Poll` wraps `epoll_wait`, `Registry` wraps `epoll_ctl`, and the token travels in `data.u64`.
- **`stack-switch/`**: the seed of a green thread. Point `rsp` at a heap buffer, `ret` into a function nobody called. x86_64 System V.
- **`go-style-green-threads/`**: the runtime around that switch. `spawn`, yield and a round-robin scheduler, all on one OS thread. x86_64 System V.

```sh
cargo run --manifest-path raw-syscall/Cargo.toml
cargo run --manifest-path event-queue/Cargo.toml   # needs delayserver on :8080
cargo run --manifest-path stack-switch/Cargo.toml  # spins forever: Ctrl-C
cargo run --manifest-path go-style-green-threads/Cargo.toml
```

[`delayserver`](https://github.com/PacktPublishing/Asynchronous-Programming-in-Rust/tree/main/delayserver) lives in the book's repo: `cargo install --path delayserver && delayserver`.

</details>

<details>
<summary><h2>The epoll contract</h2></summary>

mio, and so tokio, registers everything edge-triggered. Every clause is there for a reason:
break one without knowing why and you ship a hang, a leak or a heap overflow.

```rust
// unsafe elided
let epfd = epoll_create1(EPOLL_CLOEXEC);                   // just an fd: yours to close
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

**§2 Edge-triggered: drain until `WouldBlock`, on non-blocking fds.** Level reports a state. Edge reports an arrival. Leftover bytes don't fire again on their own: it takes a new arrival, bytes or a FIN, or an `EPOLL_CTL_MOD`, which checks readiness again. If the peer is waiting for your reply, no new bytes are coming, and you deadlock. A blocking fd hangs on the final read, the one that should have returned `WouldBlock`. On a stream, a short read also means drained, and tokio stops there. But it can hide a FIN that was already queued, so ask for `EPOLLRDHUP` too, as mio does.

**§3 Registration is race-free.** If you add an fd that is already readable, it fires at once, in edge mode too. Writing the request first and registering after loses nothing.

**§4 `EINTR` is weather, not an error.** A caught signal makes `epoll_wait` fail with `EINTR`, and so does Ctrl-Z followed by `fg`. Loop. `read` has the same contract: on `Interrupted`, retry. In edge mode, a `break` leaves bytes behind until new ones arrive, which may be never.

**§5 Events are hints.** They can be spurious, duplicated or stale. Each arrival, data or FIN, is its own wakeup, and arrivals merge if you are slow to wait. The number of events depends on timing, so your handlers must be idempotent. `EPOLLHUP` and `EPOLLERR` arrive whether you asked for them or not. `EPOLLRDHUP` reports the FIN without a read.

**§6 `EPOLL_CTL_DEL`, then `close`.** epoll keys a registration on the pair: fd number and open file *description*. Without a `DEL`, it lives as long as the description. While a `dup` or a `fork` child keeps that alive, `close` deregisters nothing, and events keep arriving for an fd you already closed. Too late for `DEL` then: the closed number gets `EBADF`.

**§7 The ABI is byte-exact.** `epoll_event` is `packed` on x86_64 only: 12 bytes there, 16 on aarch64. Pack it on aarch64 and the kernel writes 16-byte entries into 12-byte slots. You get garbage tokens, and once more than ¾ of the capacity fills, a heap overflow. `data` is 8 bytes the kernel hands back untouched: store a token, and read back the union field you wrote. A pointer works too, and tokio's token is one, but then the state must outlive every pending event. On a negative return, read errno before anything else runs, `println!` included.

**In one line:** register non-blocking fds with a token, sleep in `epoll_wait`, retry `EINTR`, map tokens to state and drain to `WouldBlock`. Trust no event: each one is a hint that may come twice, late, or from a ghost.

</details>

<details>
<summary><h2>The stack switch: what gets you fired for not knowing</h2></summary>

Two instructions, and you have the core of every green thread runtime. This is what you're expected to know
before anyone lets you touch one.

```rust
// unsafe elided
#[repr(C)] struct ThreadContext { rsp: *const u8 }                       // §1, §7

let mut stack = vec![0_u8; STACK_SIZE];                                  // §5, §6
let top_aligned = stack.as_mut_ptr_range().end.map_addr(|a| a & !15);    // §2, §3
let entry_ptr = top_aligned.sub(16);                                     // §3
entry_ptr.cast::<extern "C" fn() -> !>().write(hello);                   // §2, §7
let ctx = ThreadContext { rsp: entry_ptr };
asm!("mov rsp, [{0}]", "ret", in(reg) &ctx, options(noreturn));          // §2, §4, §7
```

**§1 A thread is a stack and a set of registers.** That's all a switch has to swap. `rip` says what runs next, `rsp` says where its stack is. Save them and the thread is paused; load them and it resumes. `ThreadContext` only needs `rsp`, because the next `rip` is waiting on the stack. The kernel does the same thing to switch OS threads. Doing it yourself skips the syscall and the scheduler. But an OS thread also has an ID, a signal mask and thread-local storage, and your switch swaps none of them. Green threads on one OS thread share every `thread_local!`, and a lock that checks the thread ID, like the one on `stderr`, lets them all in.

**§2 The stack grows down, `call` pushes, `ret` pops.** `push` subtracts 8 from `rsp`, then writes. `call` pushes the return address and jumps. `ret` is the reverse: `rip = [rsp]`, then `rsp += 8`. It never checks that a `call` happened, so plant an address and `ret` takes you there. That's how you start a thread. It's also how return-oriented exploits work, and why CPUs grew shadow stacks.

**§3 The ABI is a contract between functions, not a CPU rule.** On x86_64 System V, `rsp` is a multiple of 16 before a `call`, so `rsp % 16 == 8` on function entry. The compiler relies on it to place SSE values with `movaps`, which faults on a misaligned address. The CPU itself doesn't mind a misaligned `push` or `ret`, so a broken stack can run for a long time before it crashes.

**§4 Caller-saved, callee-saved.** A function may trash `rax`, `rcx`, `rdx`, `rsi`, `rdi`, `r8` to `r11` and every `xmm`. It must give back `rbx`, `rbp`, `r12` to `r15`, `rsp`, and the one everybody forgets: the floating-point control state, meaning the `MXCSR` control bits and the x87 control word. A cooperative switch looks like a function call, so the compiler has already moved what it still needs out of the first group, to the stack or into the second, and you save only the second. That's why a green thread switch is cheap. Preemption can strike between any two instructions, so it must save everything. This example never comes back, so it saves nothing.

**§5 A stack is just memory; the safety around it is the OS's.** OS thread stacks are `mmap`ed, get physical pages only when touched, and end in a guard page that turns overflow into a fault. A `Vec` has no guard page: overflow runs into whatever sits below it, in silence. Size is the classic trade-off. Rust threads get 2 MiB by default, goroutines start at 2 KiB, more once the GC has seen bigger stacks, and grow.

**§6 A live stack can't move.** It's full of absolute addresses into itself: saved frame pointers, references to locals. Go can copy a stack because its compiler tracks every pointer into it. rustc doesn't, so the buffer stays put until the thread is done. `Pin` exists for the same reason: a future can hold references into itself.

**§7 The compiler can't see inside `asm!`.** It believes what you declare. `noreturn` promises that control never comes back. `extern "C"` fixes the calling convention, because Rust's own is unspecified. `repr(C)` fixes the field order, because the assembly reads `[ctx + offset]`. `-> !` says `hello` has no caller to return to: its `ret` would pop zeros and jump to address 0.

**§8 Stackful or stackless, and why Rust chose the second.** This is stackful: each task owns a stack and can suspend at any call depth. An `async fn` is stackless: it compiles to a state machine that holds only what lives across an `.await`, and it can suspend only there. Stackful gives you ordinary-looking code and no function colouring, but costs a stack per task and needs a runtime. Rust had green threads and removed them before 1.0 for that reason. Here and in Rust async, one blocking call stalls every task on that OS thread. Go moves the others to another OS thread. Either way, a runtime needs both halves: a way to pause a task, and epoll to know when to wake it.

**In one line:** a thread is a stack plus registers, so switching means saving the callee-saved ones, swapping `rsp` and letting `ret` pick up where the other thread left off. Rust async gets the same pause from a state machine, without the stack.

</details>

<details>
<summary><h2>Switching green threads: worked example</h2></summary>

`thread_yield` passes two pointers to `switch`: the old context in `rdi`, the new one in `rsi`. `switch` saves the CPU's registers through the first, loads them through the second, and `ret` lands in the other thread.

It handles only seven registers, because the ABI splits the work. `clobber_abi("C")` tells the compiler which ones the call destroys, and `ThreadContext` holds the general-purpose ones `switch` must give back. The floating-point control state is callee-saved too. `switch` skips it, which is safe only while no thread changes it.

![thread_yield passes the old context in rdi and the new one in rsi. switch saves the registers, loads the new ones and returns into the new thread.](go-style-green-threads/switch.svg)

</details>

<details>
<summary><h2>Green threads: ours and Go's</h2></summary>

Both are stackful: each task owns a stack and can pause at any call depth. The difference is who decides when.

```rust
// ours: cooperative
runtime.spawn(|| loop {});          // never yields: every other thread starves
runtime.spawn(|| loop {
    work();
    yield_thread();                 // the only way to let others run
});
```

```go
// Go: preemptive
runtime.GOMAXPROCS(1)               // one OS thread running Go code, like ours
go func() { for {} }()              // never yields: interrupted anyway
time.Sleep(time.Millisecond)        // parks main, no explicit yield
fmt.Println("still alive")          // prints
```

A goroutine stops running in three ways:

1. **It stops itself.** It blocks on a channel, a mutex, a sleep or network I/O, and the runtime parks it and runs another. Same idea as `yield_thread()`, hidden in the standard library. Or it calls `runtime.Gosched()`, which is `yield_thread()` in the open.
2. **It blocks in a syscall**, such as a file read. Its OS thread blocks with it, and the runtime moves the other goroutines to another thread.
3. **The runtime stops it**, after about 10 ms or when the GC needs a pause. One request, two deliveries. The compiler puts a stack check at the start of most functions, and the runtime rigs it so the next call switches instead. Since Go 1.14, it also sends a signal to the OS thread (`SIGURG` on Unix), and the handler forces the switch. Before that, a loop with no calls could hang the program.

The signal has a price. Our yield is a function call, so `switch` saves only the callee-saved registers. A signal can land between almost any two instructions, so Go has to save them all.

Rust async is cooperative too: a task can pause only at an `.await`, so a long loop without one blocks its OS thread.

<details>
<summary><h3>Ours to Go, side by side</h3></summary>

Links are pinned: ours to a commit, Go to 1.24.3, amd64.

| Ours | Go | What it is |
|---|---|---|
| [`Thread`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L184) | [`g`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L396) | A task: its stack, saved registers and state |
| [`ThreadContext`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L204) | [`gobuf`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L298) | Saved registers. Go needs fewer: its callers save the rest |
| [`State`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L177) | [`_Grunnable`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L42), [`_Grunning`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L47), [`_Gdead`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L74) | `Ready`, `Running`, `Available` |
| none | [`_Gwaiting`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L62) | Parked until an event. We can only be `Ready` again at once |
| [`Runtime::current`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L29) | [`m.curg`](https://github.com/golang/go/blob/go1.24.3/src/runtime/runtime2.go#L541) | The running task. Go has one per OS thread (`m`) |
| [`spawn`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L107) | [`newproc1`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L5038) | Behind the `go` statement. Fakes a parked task, entry address included |
| [`guard`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L135) | [`goexit`](https://github.com/golang/go/blob/go1.24.3/src/runtime/asm_amd64.s#L1699) | Planted return address: where a finished task lands |
| [`thread_return`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L61) | [`gdestroy`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L4316) | Marks the task dead and frees it for reuse |
| [`yield_thread`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L146) | [`Gosched`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L362) | Explicit yield: still runnable |
| none | [`gopark`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L418) | The hidden yield in channels, mutexes, sleep and network I/O |
| [`thread_yield`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L70) | [`schedule`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L3991), [`findRunnable`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L3274) | Picks the next task |
| [`switch`](https://github.com/victor-prokhorov/async-prog-in-rust-book-examples/blob/d6ee90bcc14b37ac39b2a860eac1842e050b5fb5/go-style-green-threads/src/main.rs#L156) | [`mcall`](https://github.com/golang/go/blob/go1.24.3/src/runtime/asm_amd64.s#L429), [`gogo`](https://github.com/golang/go/blob/go1.24.3/src/runtime/asm_amd64.s#L410) | Saves, then loads. Go goes through a scheduler stack in between |
| none | [`sysmon`](https://github.com/golang/go/blob/go1.24.3/src/runtime/proc.go#L6092), [`asyncPreempt`](https://github.com/golang/go/blob/go1.24.3/src/runtime/preempt_amd64.s#L7) | Spots tasks that run too long; saves all registers |

Docs worth reading:

- [`runtime/HACKING.md`](https://github.com/golang/go/blob/go1.24.3/src/runtime/HACKING.md): the Go team's own tour of `g`, `m`, `p` and the scheduler. Start here.
- [`preempt.go`](https://github.com/golang/go/blob/go1.24.3/src/runtime/preempt.go): the opening comment explains how preemption works.
- [`runtime` package](https://pkg.go.dev/runtime): [`Gosched`](https://pkg.go.dev/runtime#Gosched), [`Goexit`](https://pkg.go.dev/runtime#Goexit), [`GOMAXPROCS`](https://pkg.go.dev/runtime#GOMAXPROCS).
- [Language spec, `go` statements](https://go.dev/ref/spec#Go_statements).
- [Go 1.14 release notes](https://go.dev/doc/go1.14#runtime): the arrival of asynchronous preemption.

</details>

</details>

<details>
<summary><h2>A mental model of an async runtime</h2></summary>

![The executor thread polls a future. When its IO would block, a waker is registered with the reactor thread. The reactor is polled, and when the event occurs it wakes the future, which is polled again.](https://media.tweedegolf.nl/images/executor-reactor-schematic.png)

Source: [Building an async runtime with mio](https://tweedegolf.nl/en/blog/114/building-an-async-runtime-with-mio/), Tweede golf.

**Worked example.** `sock` is already connected, non-blocking and registered with epoll under token 7. `poll` is the executor asking a future; `epoll_wait` is the reactor asking the kernel.

![One task reads one socket. On the first poll the read returns WouldBlock, the future stores its waker in the reactor and returns Pending. The reactor waits in epoll_wait, and when the bytes arrive it calls wake, which queues the task again. On the second poll the read returns 5 bytes and the task returns Ready.](async-runtime.svg)

**In the real code.** The reactor is a job, not necessarily a thread. In tokio, one idle worker at a time becomes the reactor and sleeps in `epoll_wait` itself. Links are pinned to tokio 1.54.1 and mio 1.2.5.

| Step | Code |
|---|---|
| Executor: take the next task and run it | [`worker.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/scheduler/multi_thread/worker.rs#L593-L600) |
| Nothing to run, nothing to steal: park | [`worker.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/scheduler/multi_thread/worker.rs#L614-L620) |
| Same thread, if it gets the lock, drives the reactor. The other idle workers just sleep | [`park.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/scheduler/multi_thread/park.rs#L143-L148) |
| Reactor: wait for events | [`driver.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/io/driver.rs#L199), down to [`epoll_wait` in mio](https://github.com/tokio-rs/mio/blob/v1.2.5/src/sys/unix/selector/epoll.rs#L63) |
| From token to waker: `io.wake(ready)` | [`driver.rs`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/io/driver.rs#L353-L361) |

The single-threaded runtime does it all in one loop: [`block_on`](https://github.com/tokio-rs/tokio/blob/tokio-1.54.1/tokio/src/runtime/scheduler/current_thread/mod.rs#L825-L882).

</details>
