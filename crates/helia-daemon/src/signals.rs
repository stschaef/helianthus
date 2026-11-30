//! Graceful shutdown on SIGTERM / SIGINT / SIGHUP.
//!
//! Call [`block_termination_signals`] first thing (before any thread is
//! spawned, so every thread inherits the mask), then, once the daemon is
//! running, [`wait_termination_signal`] on the main thread; clean up (close
//! the listener, which removes the socket) and exit.

use std::io;

fn term_set() -> libc::sigset_t {
    // SAFETY: sigset_t is plain data; sigemptyset initializes it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        set
    }
}

/// Block SIGTERM, SIGINT and SIGHUP in the calling thread (and every thread
/// it spawns afterwards), so they can be received with
/// [`wait_termination_signal`].
pub fn block_termination_signals() -> io::Result<()> {
    let set = term_set();
    // SAFETY: valid set pointer; a null old-set pointer is allowed.
    let r = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) };
    if r == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(r)) }
}

/// Wait until SIGTERM, SIGINT or SIGHUP arrives; returns the signal number.
/// The signals must have been blocked with [`block_termination_signals`].
pub fn wait_termination_signal() -> i32 {
    let set = term_set();
    loop {
        let mut sig: libc::c_int = 0;
        // SAFETY: valid pointers.
        let r = unsafe { libc::sigwait(&set, &mut sig) };
        if r == 0 {
            return sig;
        }
    }
}
