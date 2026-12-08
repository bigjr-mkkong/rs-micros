use crate::cpu::which_cpu;
use crate::error::KError;
use crate::ktask::ktask_idle;
use crate::kthread::task_flag;
use crate::{Sprintln, KTHREAD_POOL, S_UART};

pub fn kmain() -> Result<(), KError> {
    let hart = which_cpu();
    Sprintln!("CPU#{} Switched to S mode", hart);
    unsafe {
        core::arch::asm!("ebreak");
    }
    Sprintln!("CPU{} Back from trap", hart);

    #[cfg(feature = "multicore-test")]
    unsafe {
        crate::multicore_test::start(hart, false)?;
    }

    #[cfg(not(feature = "multicore-test"))]
    {
        KTHREAD_POOL
            .lock()
            .spawn(ktask_idle as usize, task_flag::NORMAL, hart)?;
        crate::ktask_manager::run_scheduler(hart);
    }
    Ok(())
}
