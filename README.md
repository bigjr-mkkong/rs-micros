## What is it

A Minix-like `riscv64gc` microkernel running in S-mode on OpenSBI.

## How to run

The build requires:

- a current Rust nightly toolchain with the bare-metal RISC-V target;
- a `riscv64-linux-gnu-` GCC/binutils cross toolchain; and
- `qemu-system-riscv64` with its default OpenSBI firmware (TIME and HSM extensions).

Configure Rust with:

```
rustup default nightly
rustup target add riscv64gc-unknown-none-elf
```

Then build and boot the kernel with:

```
make run
```

OpenSBI enters the kernel in S-mode on the boot hart. The kernel starts the other
three harts through SBI HSM, starts their schedulers, and waits for UART input on
the boot hart. Type a
character to exercise the UART interrupt and semaphore wakeup path. Press
`Ctrl-a`, then `x`, to quit QEMU.

If the cross-toolchain uses a different prefix, override it on the command line,
for example `make PREFIX=riscv64-unknown-elf- run`.

Run `make all` to produce `os.elf`, or `make bitstream` to additionally produce
the raw `os.bin` image.

Runtime exceptions, timer interrupts and UART external interrupts are handled in
S-mode. SBI TIME programs the next timer event; OpenSBI owns all M-mode traps and
machine registers. The kernel is linked at `0x80200000`, leaving the first 2 MiB
of RAM for firmware. The current board layout remains QEMU `virt`, four harts
(IDs 0–3), and 128 MiB RAM.

Early boot keeps supervisor interrupts disabled and enables floating-point
register access before entering Rust. Each hart starts its SBI timer through
`clock.rs` when entering the scheduler. Timer and external interrupt sources are
configured in `sie`; locks and task switches save and restore `sstatus.SIE`.
The single `spin_mutex<T>` masks local supervisor interrupts while held and
releases its lock before restoring the previous interrupt state.

Kthreads yield through `ktask_manager::yield_now()`. The scheduler and the
cooperative switch in `src/asm/switch.S` run entirely in S-mode, without an SBI
call. The switch preserves the RV64GC callee-saved integer and floating-point
registers and `fcsr`. Each task has its own stack; returning from a task exits it,
and its stack is reclaimed after switching back to the scheduler. Timer ticks
do not preempt kthreads. A hart with no ready tasks sleeps until an interrupt;
the timer also lets it notice remote semaphore wakeups.

Future user tasks can reuse this scheduler and kernel context switch. User
entry/return will additionally need a full user trap frame, a kernel stack,
address-space handling, and `sret` with `sstatus.SPP=0`. That user-task path is
not implemented yet. The current trap vector expects kernel mappings and a
kernel hart ID in `tp`; it must be extended before executing user code.

## How to debug

Run:

```
make debug
```

QEMU will wait for a GDB connection on TCP port 1234 before executing the first
instruction.

## Current Progress
  - [x] Kernel Loader
  - [x] Uart (NS16550 compatible)
  - [x] Multi-core safety Page Allocator(naive one)
  - [x] VM under S-mode
  - [x] Trap frame
  - [x] SBI TIME timer
  - [x] PLIC
  - [x] Small-object allocator(freelist version)
  - [x] Kthread
  - [x] Cooperative S-mode kthread switch
  - [x] Task pool & round-robin scheduler & context switch
  - [x] Kthread lifecycle primitives `(spawn(), yield_now(), exit())`
  - [x] soft irq
  - [x] kthread semaphore
  - [Working...] User task
  - [ ] User syscall
  - [ ] User IPC

  **. . .**

## TODO
There are many TODOs in src code, but here are some general things:
  - [x] ISA abstraction(Use `riscv` crate replace most inline asm)
  - [x] Proper logging system for multi-core
  - [x] CPU dumper inside trap code
  - [x] Enable floating-point state and preserve it across switches and traps
  - [x] Slub(or any kinds of small object allocator) allocator for kheap
  - [x] Kernel threads
  - [ ] I am really interested on the idea of embed HW-malloc(like FALAFEL?) into this OS, and I already implemented a really nice-looking FFI between rust and C(which is the main reason of why I use C implemented small object allocator). I think it's not hard to just hookup allocator into this OS, but it may tooks a lot of time to fix compatibility issues depends on different kinds of dev boards.
  - [x] Dev-tree parser
  - [ ] Cross-platform interrupt based on device tree information
  - [x] High-intensity interrupt in a short amount of time will overflow kernel heap and cause UB on whole system. I need to implement kthread semaphore to solve this problem.
