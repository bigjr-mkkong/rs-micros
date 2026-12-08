use crate::cpu::{which_cpu, MAX_HARTS};
use crate::error::{KError, KErrorType};
use crate::page::PAGE_SIZE;
use crate::zone::{kfree_page, kmalloc_page, zone_type};
use crate::{new_kerror, KTHREAD_POOL};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::mem::{offset_of, size_of};

pub const MAX_KTHREADS: usize = 256;
pub const INVAL_KTHREADS_PID: usize = MAX_KTHREADS + 10;
const KTASK_STACK_SZ: usize = PAGE_SIZE;

#[derive(Clone, Copy, PartialEq)]
pub enum task_state {
    Ready,
    Running,
    Block,
    Zombie,
    Dead,
}

#[derive(Clone, Copy)]
pub enum task_flag {
    CRITICAL,
    NORMAL,
}

// Cooperative switches use the RV64GC call ABI; trap frames save interrupted code separately.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Context {
    pub ra: usize,
    pub sp: usize,
    saved: [usize; 12],
    fsaved: [u64; 12],
    fcsr: usize,
}

impl Context {
    pub const fn new() -> Self {
        Self {
            ra: 0,
            sp: 0,
            saved: [0; 12],
            fsaved: [0; 12],
            fcsr: 0,
        }
    }
}

const _: () = {
    assert!(offset_of!(Context, saved) == 16);
    assert!(offset_of!(Context, fsaved) == 112);
    assert!(offset_of!(Context, fcsr) == 208);
    assert!(size_of::<Context>() == 216);
};

extern "C" {
    pub fn context_switch(old: *mut Context, new: *const Context);
}

pub struct task_struct {
    pub(crate) context: UnsafeCell<Context>,
    pub(crate) state: task_state,
    pub(crate) pc: usize,
    stack_base: usize,
    pub(crate) flag: task_flag,
    pid: usize,
    life_id: usize,
}

impl Drop for task_struct {
    fn drop(&mut self) {
        if self.stack_base != 0 {
            kfree_page(
                zone_type::ZONE_NORMAL,
                (self.stack_base - KTASK_STACK_SZ) as *mut u8,
            )
            .unwrap_or_else(|error| panic!("failed to free task stack: {error}"));
        }
    }
}

impl task_struct {
    pub(crate) fn new(
        func: usize,
        flag: task_flag,
        pid: usize,
        life_id: usize,
    ) -> Result<Self, KError> {
        let stack = kmalloc_page(zone_type::ZONE_NORMAL, KTASK_STACK_SZ / PAGE_SIZE)? as usize;
        let mut context = Context::new();
        context.sp = stack + KTASK_STACK_SZ;
        context.ra = crate::ktask_manager::task_entry as usize;
        Ok(Self {
            context: UnsafeCell::new(context),
            state: task_state::Ready,
            pc: func,
            stack_base: stack + KTASK_STACK_SZ,
            flag,
            pid,
            life_id,
        })
    }
}

pub struct task_pool {
    // Boxes keep contexts stable when a run queue grows or removes another task.
    pub(crate) POOL: [Vec<Box<task_struct>>; MAX_HARTS],
    pub(crate) current_task: [Option<usize>; MAX_HARTS],
    next_task: [usize; MAX_HARTS],
    used_pids: [bool; MAX_KTHREADS],
    life_id: usize,
}

//TODO:
//Restore the previous assign_pid or whatever, remove the pid things in spawn with function
impl task_pool {
    pub const fn new() -> Self {
        Self {
            POOL: [const { Vec::new() }; MAX_HARTS],
            current_task: [None; MAX_HARTS],
            next_task: [0; MAX_HARTS],
            used_pids: [false; MAX_KTHREADS],
            life_id: 1,
        }
    }

    pub fn set_current_state(&mut self, hart: usize, state: task_state) -> Result<(), KError> {
        let index = self.current_task[hart].ok_or(new_kerror!(KErrorType::EINVAL))?;
        self.POOL[hart][index].state = state;
        Ok(())
    }

    pub fn get_current_pid(&self, hart: usize) -> Result<usize, KError> {
        let index = self.current_task[hart].ok_or(new_kerror!(KErrorType::EINVAL))?;
        Ok(self.POOL[hart][index].pid)
    }

    pub fn get_current_lifeid(&self, hart: usize) -> Result<usize, KError> {
        let index = self.current_task[hart].ok_or(new_kerror!(KErrorType::EINVAL))?;
        Ok(self.POOL[hart][index].life_id)
    }

    pub fn spawn(&mut self, func: usize, flag: task_flag, hart: usize) -> Result<(), KError> {
        if hart >= MAX_HARTS || func == 0 {
            return Err(new_kerror!(KErrorType::EINVAL));
        }
        let pid = self
            .used_pids
            .iter()
            .position(|used| !used)
            .ok_or(new_kerror!(KErrorType::ENOMEM))?;
        let task = task_struct::new(func, flag, pid, self.life_id)?;
        self.life_id = self.life_id.checked_add(1).expect("task life id overflow");
        self.used_pids[pid] = true;
        self.POOL[hart].push(Box::new(task));
        Ok(())
    }

    pub(crate) fn next_context(&mut self, hart: usize) -> Option<*const Context> {
        let queue = &mut self.POOL[hart];
        for offset in 0..queue.len() {
            let index = (self.next_task[hart] + offset) % queue.len();
            if queue[index].state == task_state::Ready {
                self.next_task[hart] = (index + 1) % queue.len();
                self.current_task[hart] = Some(index);
                queue[index].state = task_state::Running;
                return Some(queue[index].context.get());
            }
        }
        None
    }

    pub(crate) fn finish_switch(&mut self, hart: usize) {
        let index = self.current_task[hart].take().expect("no outgoing task");
        let state = self.POOL[hart][index].state;
        if state == task_state::Zombie {
            let task = self.POOL[hart].swap_remove(index);
            self.used_pids[task.pid] = false;
            drop(task); // The scheduler is now running on its own stack.
        } else if state == task_state::Running {
            self.POOL[hart][index].state = task_state::Ready;
        }
    }

    pub fn set_state_by_pid(
        &mut self,
        pid: usize,
        life_id: usize,
        state: task_state,
    ) -> Result<(), KError> {
        for queue in &mut self.POOL {
            for task in queue {
                if task.pid == pid {
                    assert_eq!(task.life_id, life_id, "stale semaphore waiter");
                    task.state = state;
                    return Ok(());
                }
            }
        }
        Err(new_kerror!(KErrorType::EFAULT))
    }
}

pub fn get_ktpid_lifeid(hart: usize) -> Result<(usize, usize), KError> {
    let pool = KTHREAD_POOL.lock();
    Ok((pool.get_current_pid(hart)?, pool.get_current_lifeid(hart)?))
}
