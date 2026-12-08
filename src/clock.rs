use crate::cpu::MAX_HARTS;
use core::sync::atomic::{AtomicUsize, Ordering};
use riscv::register::{sie, time};

// shortcut: fixed timer interval in timebase ticks; use the FDT frequency for timed APIs.
const TIMER_INTERVAL: u64 = 0x500_000;
static TIMER_TICKS: [AtomicUsize; MAX_HARTS] = [const { AtomicUsize::new(0) }; MAX_HARTS];

fn arm_timer() {
    crate::sbi::set_timer(time::read() as u64 + TIMER_INTERVAL);
}

pub(crate) fn init() {
    arm_timer();
    unsafe { sie::set_stimer() };
}

pub(crate) fn interrupt(hart: usize) {
    arm_timer();
    TIMER_TICKS[hart].fetch_add(1, Ordering::Release);
}

pub fn ticks(hart: usize) -> usize {
    TIMER_TICKS[hart].load(Ordering::Acquire)
}
