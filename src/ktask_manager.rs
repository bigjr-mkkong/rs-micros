use crate::cpu::{disable_interrupts, restore_interrupts, which_cpu, MAX_HARTS};
use crate::kthread::{context_switch, task_flag, task_state, Context};
use crate::KTHREAD_POOL;
use core::ptr::addr_of_mut;

// Each hart alone writes its scheduler context, including while no pool lock is held.
static mut SCHEDULER_CONTEXT: [Context; MAX_HARTS] = [Context::new(); MAX_HARTS];

pub fn yield_now() {
    let hart = which_cpu();
    let interrupts_enabled = disable_interrupts();
    let outgoing = {
        let pool = KTHREAD_POOL.lock();
        let index = pool.current_task[hart].expect("yield outside a kthread");
        pool.POOL[hart][index].context.get()
    };
    unsafe {
        context_switch(outgoing, addr_of_mut!(SCHEDULER_CONTEXT[hart]));
    }
    restore_interrupts(interrupts_enabled);
}

pub fn exit() -> ! {
    disable_interrupts();
    KTHREAD_POOL
        .lock()
        .set_current_state(which_cpu(), task_state::Zombie)
        .unwrap_or_else(|error| panic!("failed to exit task: {error}"));
    yield_now();
    panic!("exited task resumed");
}

pub(crate) extern "C" fn task_entry() -> ! {
    let hart = which_cpu();
    let (entry, interrupts_enabled) = {
        let pool = KTHREAD_POOL.lock();
        let task = &pool.POOL[hart][pool.current_task[hart].expect("missing initial task")];
        (
            task.pc,
            match task.flag {
                task_flag::NORMAL => true,
                task_flag::CRITICAL => false,
            },
        )
    };
    restore_interrupts(interrupts_enabled);
    let function: extern "C" fn() = unsafe { core::mem::transmute(entry) };
    function();
    exit();
}

pub fn run_scheduler(hart: usize) -> ! {
    assert_eq!(hart, which_cpu());
    disable_interrupts();
    crate::clock::init();
    unsafe { riscv::register::sie::set_sext() };
    loop {
        let incoming = KTHREAD_POOL.lock().next_context(hart);
        if let Some(incoming) = incoming {
            unsafe {
                context_switch(addr_of_mut!(SCHEDULER_CONTEXT[hart]), incoming);
            }
            KTHREAD_POOL.lock().finish_switch(hart);
        } else {
            restore_interrupts(true);
            // The periodic SBI timer also wakes a hart after a remote semaphore signal.
            unsafe {
                core::arch::asm!("wfi", options(nomem, nostack));
            }
            disable_interrupts();
        }
    }
}
