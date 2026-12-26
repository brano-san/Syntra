use std::mem::ManuallyDrop;
use std::thread::ThreadId;
use windows::Win32::Foundation::RPC_E_WRONG_THREAD;
pub(crate) struct ThreadBound<T> {
    owner: ThreadId,
    value: ManuallyDrop<T>,
}

impl<T> ThreadBound<T> {
    pub(crate) fn new(value: T) -> Self {
        Self { owner: std::thread::current().id(), value: ManuallyDrop::new(value) }
    }

    pub(crate) fn get(&self) -> windows_core::Result<&T> {
        if self.on_owner() {
            Ok(&self.value)
        } else {
            Err(RPC_E_WRONG_THREAD.into())
        }
    }

    fn on_owner(&self) -> bool {
        std::thread::current().id() == self.owner
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        if self.on_owner() {
            // SAFETY: Only the creating thread destroys the wrapped COM state, exactly once.
            unsafe { ManuallyDrop::drop(&mut self.value) }
        }
    }
}

// SAFETY: Access and destruction are restricted to the owning thread by ThreadId.
unsafe impl<T> Send for ThreadBound<T> {}
// SAFETY: Access and destruction are restricted to the owning thread by ThreadId.
unsafe impl<T> Sync for ThreadBound<T> {}
