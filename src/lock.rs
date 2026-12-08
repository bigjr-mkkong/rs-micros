use crate::cpu::{disable_interrupts, restore_interrupts};
use core::ops::{Deref, DerefMut};
use spin::Mutex;

pub struct spin_mutex<T> {
    inner_lock: Mutex<T>,
}

impl<T> spin_mutex<T> {
    pub const fn new(dat: T) -> Self {
        Self {
            inner_lock: Mutex::new(dat),
        }
    }

    pub fn lock(&self) -> spin_mutex_guard<'_, T> {
        let interrupts_enabled = disable_interrupts();

        spin_mutex_guard {
            dat: Some(self.inner_lock.lock()),
            interrupts_enabled,
        }
    }
}

pub struct spin_mutex_guard<'a, T> {
    dat: Option<spin::MutexGuard<'a, T>>,
    interrupts_enabled: bool,
}

impl<T> Drop for spin_mutex_guard<'_, T> {
    fn drop(&mut self) {
        // Release the lock before an interrupt handler can acquire it again.
        drop(self.dat.take());
        restore_interrupts(self.interrupts_enabled);
    }
}

impl<T> Deref for spin_mutex_guard<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.dat.as_ref().unwrap()
    }
}

impl<T> DerefMut for spin_mutex_guard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.dat.as_mut().unwrap()
    }
}
