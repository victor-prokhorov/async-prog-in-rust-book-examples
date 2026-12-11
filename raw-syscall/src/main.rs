use std::arch::asm;

fn main() {
	let message = String::from("hello world from syscall");
	raw_syscall(&message);
}

// https://doc.rust-lang.org/reference/inline-assembly.html#r-asm.operand-type
//
// `in`		content will be in the register when asm starts
// `out`	content will be written to the place expr at the end
// `lateout`	identical to `out`, except register can be used as `in`

#[inline(never)]
fn raw_syscall(message: &str) {
	let ptr: *const u8 = message.as_ptr();
	let len: usize = message.len();

	// https://man7.org/linux/man-pages/man2/write.2.html
	//
	// ssize_t write(int fd, const void buf[.count], size_t count);
	//
	// https://man7.org/linux/man-pages/man2/syscall.2.html
	//
	// Arch/ABI    Instruction           System  Ret  Ret  Error    Notes
	// 				     call #  val  val2
	// x86-64      syscall               eax     rax  rdx  -        5
	//
	// Arch/ABI      arg1  arg2  arg3  arg4  arg5  arg6  arg7  Notes
	// x86-64        rdi   rsi   rdx   r10   r8    r9    -
	//
	// https://github.com/torvalds/linux/blob/master/arch/x86/entry/syscalls/syscall_64.tbl

	unsafe {asm!(
		"mov eax, 1",		// write
		"mov rdi, 1",		// stdout
		"syscall",
		in("rsi") ptr,
		in("rdx") len,
		out("rax") _,
		out("rdi") _,
		lateout("rsi") _,
		lateout("rdx") _,
		out("rcx") _,		// syscall stores rip here
		out("r11") _,		// and rflags here
	)}
}
