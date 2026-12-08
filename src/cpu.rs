use core::arch::asm;
use core::ptr::null_mut;
use riscv::register::sstatus;

pub const MAX_HARTS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    pub regs: [usize; 32],
    pub fregs: [usize; 32],
    pub satp: usize,
    pub trap_stack: *mut u8,
    pub cpuid: usize,
    pub fcsr: usize,
}

impl TrapFrame {
    pub const fn new() -> Self {
        TrapFrame {
            regs: [0; 32],
            fregs: [0; 32],
            satp: 0,
            trap_stack: null_mut(),
            cpuid: 0,
            fcsr: 0,
        }
    }

    pub fn copy_from(&mut self, src: &TrapFrame) {
        *self = *src;
    }

    /*
     * refresh_from() will keep origial trap_stack unchange so it only updates
     * register value
     */
    pub fn refresh_from(&mut self, src: &TrapFrame) {
        let self_trap_stack = self.trap_stack;
        *self = *src;
        self.trap_stack = self_trap_stack;
    }
}

#[repr(usize)]
pub enum SATP_mode {
    Bare = 0,
    Sv39 = 8,
    Sv48 = 9,
    Sv57 = 10,
    Sv64 = 11,
}

pub const fn make_satp(satp_mode: SATP_mode, asid_val: usize, root_addr: usize) -> usize {
    ((satp_mode as usize) << 60) | (asid_val << 44) | (root_addr >> 12)
}

pub fn satp_read() -> u64 {
    let satp_val: u64;
    unsafe {
        asm!("csrr {0}, satp", out(reg) satp_val);
    }

    satp_val
}

pub fn satp_write(satp_mode: SATP_mode, asid_val: usize, root_addr: usize) {
    let new_satp_val: usize = make_satp(satp_mode, asid_val, root_addr);
    unsafe {
        asm!("csrw satp, {0}", in(reg) new_satp_val);
    }
}

pub fn flush_tlb() {
    unsafe {
        asm!("sfence.vma");
    }
}

#[no_mangle]
pub extern "C" fn which_cpu() -> usize {
    let hart: usize;
    unsafe {
        asm!("mv {0}, tp", out(reg) hart, options(nomem, nostack));
    }
    hart
}

pub fn disable_interrupts() -> bool {
    let enabled = sstatus::read().sie();
    unsafe {
        sstatus::clear_sie();
    }
    enabled
}

pub fn restore_interrupts(enabled: bool) {
    unsafe {
        if enabled {
            sstatus::set_sie();
        } else {
            sstatus::clear_sie();
        }
    }
}

pub fn busy_delay(i: usize) -> usize {
    let mut ret = i;
    for k in 0..100_000_00 {
        if k % 2 == 0 {
            ret += 3;
        } else {
            ret /= 2;
        }
    }
    ret
}
