#![no_std]
#![allow(unused)]
#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(static_mut_refs)]
#![feature(variant_count)]

extern crate alloc;
extern crate paste;

extern "C" {
    static mut fdt_base: usize;
    static _heap_start: u8;
    static _heap_end: u8;

    static _stack_start: u8;
    static _stack_end: u8;

    static _text_start: u8;
    static _text_end: u8;

    static _rodata_start: u8;
    static _rodata_end: u8;

    static _data_start: u8;
    static _data_end: u8;

    static _bss_start: u8;
    static _bss_end: u8;

    static _virtio_start: u8;
    static _virtio_end: u8;

    fn secondary_start();
}

use core::arch::asm;
use core::mem::size_of;
use core::ptr;
use kmem::init;

use spin::Mutex;

use crate::ktask::ktask_idle;
use crate::lock::spin_mutex;
use alloc::vec::Vec;
use cpu::{which_cpu, SATP_mode, TrapFrame};
use error::{KError, KErrorType};
use fdt_parser::Fdt;
use irq::{int_request, soft_irq_buf};
use ksemaphore::kt_semaphore;
use ktask::ktask_extint;
use kthread::{task_flag, task_pool, task_struct};
use nobsp_kfunc::kmain as nobsp_kmain;
use plic::{extint_name, extint_src, plic_controller, plic_ctx};
use ringbuffer::AllocRingBuffer;
use vm::{ident_range_map, virt2phys};
use zone::{kfree_page, kmalloc_page, zone_type};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::fmt::Write;
    cpu::disable_interrupts();
    // A panic may occur while the console lock is held.
    let mut console = uart::Uart::new(0x1000_0000);
    let _ = write!(console, "System Aborting...");
    if let Some(p) = info.location() {
        let _ = write!(
            console,
            "line {}, file {}: {}\r\n",
            p.line(),
            p.file(),
            info.message()
        );
    } else {
        let _ = write!(console, "PanicInfo not available yet\r\n");
    }

    abort();
}

#[no_mangle]
extern "C" fn abort() -> ! {
    loop {
        unsafe {
            asm!("nop");
        }
    }
}

unsafe fn init_hart(hart: usize) {
    assert!(hart < cpu::MAX_HARTS, "unsupported hart {hart}");
    KERNEL_TRAP_FRAME[hart].cpuid = hart;
    riscv::register::sscratch::write(ptr::addr_of_mut!(KERNEL_TRAP_FRAME[hart]) as usize);
}

#[no_mangle]
extern "C" fn eh_func_kinit(hart: usize, fdt: usize) -> ! {
    unsafe {
        init_hart(hart);
        fdt_base = fdt;
    }
    sbi::check_extensions();
    kinit().unwrap_or_else(|error| panic!("kernel init failed: {error}"));
    unsafe {
        asm!("fence rw, rw");
        for secondary in 0..cpu::MAX_HARTS {
            if secondary != hart {
                sbi::start_hart(secondary, secondary_start as usize, fdt);
            }
        }
    }
    kmain(hart).unwrap_or_else(|error| panic!("kernel main failed: {error}"));
    abort()
}

#[no_mangle]
extern "C" fn eh_func_secondary(hart: usize, _opaque: usize) -> ! {
    unsafe {
        init_hart(hart);
        cpu::satp_write(SATP_mode::Sv39, 0, kmem::get_page_table() as usize);
        cpu::flush_tlb();
    }
    nobsp_kmain().unwrap_or_else(|error| panic!("secondary main failed: {error}"));
    abort()
}

//   ____ _     ___  ____    _    _      __     ___    ____  ____
//  / ___| |   / _ \| __ )  / \  | |     \ \   / / \  |  _ \/ ___|
// | |  _| |  | | | |  _ \ / _ \ | |      \ \ / / _ \ | |_) \___ \
// | |_| | |__| |_| | |_) / ___ \| |___    \ V / ___ \|  _ < ___) |
//  \____|_____\___/|____/_/   \_\_____|    \_/_/   \_\_| \_\____/
pub const ZONE_DEFVAL: spin_mutex<zone::mem_zone> = spin_mutex::new(zone::mem_zone::new());

pub static SYS_ZONES: [spin_mutex<zone::mem_zone>; 3] = [ZONE_DEFVAL; zone_type::type_cnt()];

pub static S_UART: spin_mutex<uart::Uart> = spin_mutex::new(uart::Uart::new(0x1000_0000));

pub static mut KERNEL_TRAP_FRAME: [TrapFrame; cpu::MAX_HARTS] = [TrapFrame::new(); cpu::MAX_HARTS];
pub static mut PLIC: plic_controller = plic_controller::new(plic::PLIC_BASE);

pub static mut cust_hmalloc: spin_mutex<allocator::custom_kheap_malloc> =
    spin_mutex::new(allocator::custom_kheap_malloc::new());

pub static mut IRQ_BUFFER: soft_irq_buf = soft_irq_buf::new();

pub static sem_uart: kt_semaphore = kt_semaphore::new(0);

#[global_allocator]
pub static glob_alloc: allocator::kheap_alloc = allocator::kheap_alloc::new();

pub static mut EXTINT_SRCS: [extint_src; plic::MAX_INTCNT] = [extint_src::new(); plic::MAX_INTCNT];

pub static KTHREAD_POOL: spin_mutex<task_pool> = spin_mutex::new(task_pool::new());

fn kinit() -> Result<usize, KError> {
    S_UART.lock().init();
    Sprintln!("\nHello world");

    let current_cpu = which_cpu();
    Sprintln!("Initializer running on CPU#{}", current_cpu);

    /*
     * Setting up new zone
     */
    let (meta_begin, meta_end) = SYS_ZONES[zone_type::ZONE_NORMAL.val()].lock().init(
        ptr::addr_of!(_heap_start),
        unsafe {
            ptr::addr_of!(_heap_end).sub(0x100_0000) //prevent enter fdt area
        },
        zone_type::ZONE_NORMAL,
        zone::AllocatorSelector::NaiveAllocator,
    )?;

    SYS_ZONES[zone_type::ZONE_UNDEF.val()].lock().init(
        0 as *const u8,
        0 as *const u8,
        zone_type::ZONE_UNDEF,
        zone::AllocatorSelector::EmptyAllocator,
    )?;

    kmem::init()?;

    let pageroot_ptr = kmem::get_page_table();
    let mut pageroot = unsafe { pageroot_ptr.as_mut().unwrap() };

    let kheap_begin = kmem::get_kheap_start();
    let kheap_pgcnt = kmem::get_kheap_pgcnt();

    Sprintln!(
        "kheap begin: {:#x} with {} pages",
        kheap_begin as usize,
        kheap_pgcnt
    );

    // Keep allocator metadata, page tables and future task stacks mapped in S-mode.
    ident_range_map(
        pageroot,
        ptr::addr_of!(_heap_start) as usize,
        unsafe { ptr::addr_of!(_heap_end).sub(0x100_0000) as usize },
        vm::EntryBits::ReadWrite.val(),
    )?;

    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_text_start) as usize),
        aligh_4k!(ptr::addr_of!(_text_end) as usize),
        vm::EntryBits::ReadExecute.val(),
    );

    // let usz_heap_start = ptr::addr_of!(_heap_start) as usize;
    // let usz_heap_end = usz_heap_start + SYS_ZONES[zone_type::ZONE_NORMAL.val()].lock().get_size()?;
    // ident_range_map(pageroot,
    //         usz_heap_start,
    //         usz_heap_end,
    //         vm::EntryBits::ReadWrite.val());

    ident_range_map(
        pageroot,
        kheap_begin as usize,
        kheap_begin as usize + page::PAGE_SIZE * kheap_pgcnt,
        vm::EntryBits::ReadWrite.val(),
    );

    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_rodata_start) as usize),
        aligh_4k!(ptr::addr_of!(_rodata_end) as usize),
        vm::EntryBits::ReadExecute.val(),
    );

    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_data_start) as usize),
        aligh_4k!(ptr::addr_of!(_data_end) as usize),
        vm::EntryBits::ReadWrite.val(),
    );

    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_bss_start) as usize),
        aligh_4k!(ptr::addr_of!(_bss_end) as usize),
        vm::EntryBits::ReadWrite.val(),
    );

    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_stack_end) as usize),
        aligh_4k!(ptr::addr_of!(_stack_start) as usize),
        vm::EntryBits::ReadWrite.val(),
    );

    ident_range_map(
        pageroot,
        meta_begin,
        meta_end,
        vm::EntryBits::ReadWrite.val(),
    );

    //uart mmio area
    ident_range_map(
        pageroot,
        aligl_4k!(ptr::addr_of!(_virtio_start) as usize),
        aligh_4k!(ptr::addr_of!(_virtio_end) as usize),
        vm::EntryBits::ReadWrite.val(),
    );

    //qemu mmio memory mapping according to qemu/hw/riscv/virt.c

    // QEMU test finisher, used by the automated multicore test.
    ident_range_map(
        pageroot,
        0x0010_0000,
        0x0010_1000,
        vm::EntryBits::ReadWrite.val(),
    );

    //PLIC
    unsafe {
        ident_range_map(
            pageroot,
            PLIC.base,
            PLIC.base + (plic_ctx::max_ctx() + 2) * 0x1000,
            vm::EntryBits::ReadWrite.val(),
        );

        ident_range_map(
            pageroot,
            PLIC.thres_base,
            PLIC.thres_base + plic_ctx::max_ctx() * 0x1000,
            vm::EntryBits::ReadWrite.val(),
        );
    }

    let paddr = 0x1000_0000 as usize;
    let vaddr = virt2phys(&pageroot, paddr)?.unwrap_or(0);

    Sprintln!("VM Walker test: Paddr: {:#x} -> Vaddr: {:#x}", paddr, vaddr);

    // unsafe {
    //     let mut fdt_addr = ptr::NonNull::new(fdt_base as *mut u8).unwrap();

    //     match Fdt::from_ptr(fdt_addr) {
    //         Ok(fdt_table) => {
    //             Sprintln!("FDT version: {}", fdt_table.version());
    //             for region in fdt_table.memory_reservation_block() {
    //                 Sprintln!("region: {:?}", region);
    //             }

    //             for node in fdt_table.all_nodes() {
    //                 let space = " ".repeat((node.level - 1) * 4);
    //                 Sprintln!("{}{}", space, node.name());

    //                 Sprintln!("{} -compatible: ", space);
    //                 for cap in node.compatibles() {
    //                     Sprintln!("{}     {:?}", space, cap);
    //                 }

    //                 if let Some(reg) = node.reg() {
    //                     Sprintln!("{} - reg: ", space);
    //                     for cell in reg {
    //                         Sprintln!("{}     {:?}", space, cell);
    //                     }
    //                 }

    //                 for prop in node.propertys() {
    //                     Sprintln!(
    //                         "{}   Property: {} = {:?}",
    //                         space,
    //                         prop.name,
    //                         prop.raw_value()
    //                     );
    //                 }
    //             }
    //         }
    //         Err(errmsg) => {
    //             panic!("fdt parser failed: {:?}", errmsg);
    //         }
    //     }
    // }
    /*
     * Memory allocation for trap stack
     */
    unsafe {
        for cpu_cnt in 0..cpu::MAX_HARTS {
            KERNEL_TRAP_FRAME[cpu_cnt].cpuid = cpu_cnt;

            KERNEL_TRAP_FRAME[cpu_cnt].trap_stack =
                kmalloc_page(zone_type::ZONE_NORMAL, 2)?.add(page::PAGE_SIZE * 2);

            ident_range_map(
                pageroot,
                KERNEL_TRAP_FRAME[cpu_cnt]
                    .trap_stack
                    .sub(2 * page::PAGE_SIZE) as usize,
                KERNEL_TRAP_FRAME[cpu_cnt].trap_stack as usize,
                vm::EntryBits::ReadWrite.val(),
            );

            let trapstack_paddr = KERNEL_TRAP_FRAME[cpu_cnt].trap_stack as usize - 1;
            let trapstack_vaddr = virt2phys(&pageroot, trapstack_paddr)?.unwrap_or(0);

            Sprintln!(
                "CPU#{} TrapStack: (vaddr){:#x} -> (paddr){:#x}",
                cpu_cnt,
                trapstack_paddr,
                trapstack_vaddr
            );

            let trapfram_paddr = ptr::addr_of_mut!(KERNEL_TRAP_FRAME[cpu_cnt]) as usize;
            let trapfram_vaddr = virt2phys(&pageroot, trapfram_paddr)?.unwrap_or(0);

            Sprintln!(
                "CPU#{} TrapFrame: (vaddr){:#x} -> (paddr){:#x}",
                cpu_cnt,
                trapfram_paddr,
                trapfram_vaddr
            );
        }
    }

    unsafe {
        EXTINT_SRCS[10].set_name(extint_name::UART0);
        EXTINT_SRCS[10].set_src_id(10);
        PLIC.set_prio(&EXTINT_SRCS[10], 5)?;
        PLIC.set_thres(plic::id2plic_ctx(current_cpu), 0)?;
        IRQ_BUFFER.init();
    }

    /*
     * Set up satp register to provide paging mode and PPN of
     * root page table
     */
    cpu::satp_write(SATP_mode::Sv39, 0, pageroot_ptr as usize);

    kmem::set_ksatp(cpu::satp_read());
    cpu::flush_tlb();

    Ok(0)
}

fn kmain(current_cpu: usize) -> Result<(), KError> {
    Sprintln!("CPU#{} Switched to S mode", current_cpu);

    unsafe {
        asm!("ebreak");

        Sprintln!("CPU{} Back from trap\n", current_cpu);
        PLIC.enable(plic::id2plic_ctx(current_cpu), &EXTINT_SRCS[10])?;
    }

    let k = alloc::vec![1, 2, 3, 4, 5];
    for i in k.iter() {
        Sprintln!("{}", i);
    }

    Sprintln!("---------->>Start Ktask<<----------");
    unsafe {
        // let mut pcb_khello: task_struct = task_struct::new();
        // let mut pcb_second: task_struct = task_struct::new();
        let sched_cpu = which_cpu();

        #[cfg(feature = "multicore-test")]
        multicore_test::start(sched_cpu, true)?;

        #[cfg(not(feature = "multicore-test"))]
        {
            KTHREAD_POOL
                .lock()
                .spawn(ktask_extint as usize, task_flag::CRITICAL, sched_cpu)?;
            ktask_manager::run_scheduler(sched_cpu);
        }
    }

    loop {
        //Not suppose to reach here
        cpu::busy_delay(1);
    }

    Ok(())
}

#[macro_use]
pub mod allocator;
pub mod clock;
pub mod cpu;
pub mod error;
pub mod irq;
pub mod kmem;
pub mod ksemaphore;
pub mod ktask;
pub mod ktask_manager;
pub mod kthread;
pub mod lock;
pub mod macros;
#[cfg(feature = "multicore-test")]
#[path = "../tests/multicore.rs"]
mod multicore_test;
pub mod nobsp_kfunc;
pub mod page;
pub mod plic;
pub mod sbi;
pub mod task;
pub mod trap;
pub mod uart;
pub mod vm;
pub mod zone;
