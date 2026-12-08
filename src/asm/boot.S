.option norvc
.equ SSTATUS_SIE, (1 << 1)
.equ SSTATUS_FS, (3 << 13)
.section .data
.global fdt_base
fdt_base:
    .dword 0

.section .text.init
.global _start
_start:
    # OpenSBI supplies the boot hart in a0 and the FDT in a1.
.option push
.option norelax
    la gp, _global_pointer
.option pop
    la t0, _bss_start
    la t1, _bss_end
1:
    bgeu t0, t1, 2f
    sd zero, 0(t0)
    addi t0, t0, 8
    j 1b
2:
    la t2, eh_func_kinit
    j setup_hart

.global secondary_start
secondary_start:
    fence r, rw
    la t2, eh_func_secondary

setup_hart:
    csrci sstatus, SSTATUS_SIE
    csrw sie, zero
    csrw sscratch, zero
    csrw satp, zero
    sfence.vma
    # Rust may use FP registers before the scheduler starts.
    li t0, SSTATUS_FS
    csrs sstatus, t0
.option push
.option norelax
    la gp, _global_pointer
.option pop
    mv tp, a0
    la sp, _stack_start
    li t0, 0x10000
    mul t0, t0, a0
    sub sp, sp, t0
    la t0, s_trap_vector
    csrw stvec, t0
    jr t2
