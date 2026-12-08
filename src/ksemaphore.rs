use crate::cpu::which_cpu;
use crate::ktask_manager::yield_now;
use crate::kthread::{get_ktpid_lifeid, task_state};
use crate::lock::spin_mutex;
use crate::KTHREAD_POOL;
use alloc::vec::Vec;

struct SemaphoreState {
    count: i32,
    waiters: Vec<(usize, usize)>,
}

pub struct kt_semaphore {
    inner: spin_mutex<SemaphoreState>,
}

impl kt_semaphore {
    pub const fn new(count: i32) -> Self {
        assert!(count >= 0, "Semaphore must be non-negative!");
        Self {
            inner: spin_mutex::new(SemaphoreState {
                count,
                waiters: Vec::new(),
            }),
        }
    }

    pub fn wait(&self) {
        let hart = which_cpu();
        let identity = get_ktpid_lifeid(hart)
            .unwrap_or_else(|error| panic!("semaphore wait outside a task: {error}"));
        let blocked = {
            let mut state = self.inner.lock();
            state.count -= 1;
            if state.count < 0 {
                // Publish the queue entry and blocked state before a signaler can wake us.
                state.waiters.push(identity);
                KTHREAD_POOL
                    .lock()
                    .set_current_state(hart, task_state::Block)
                    .unwrap_or_else(|error| panic!("failed to block task: {error}"));
                true
            } else {
                false
            }
        };
        if blocked {
            yield_now();
        }
    }

    pub fn signal(&self) {
        let mut state = self.inner.lock();
        state.count += 1;
        if state.count <= 0 {
            let (pid, life_id) = state.waiters.pop().expect("missing semaphore waiter");
            KTHREAD_POOL
                .lock()
                .set_state_by_pid(pid, life_id, task_state::Ready)
                .unwrap_or_else(|error| panic!("failed to wake task: {error}"));
        }
    }
}
