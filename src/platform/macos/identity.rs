//! Mach audit tokens: a task-name port per PID gives a token that the kernel
//! validates again when `proc_signal_with_audittoken` delivers the signal.

use crate::platform::termination::{Identities, ProcessIdentity, unsupported};
use std::{io, mem, ptr, sync::OnceLock};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token([u32; 8]);

impl Token {
    #[cfg(test)]
    pub fn fixture(pid: i32, generation: u32) -> Self {
        Self([0, 0, 0, 0, 0, pid as u32, 0, generation])
    }
}

const TASK_AUDIT_TOKEN: libc::task_flavor_t = 15;
type SignalWithToken = unsafe extern "C" fn(*mut Token, libc::c_int) -> libc::c_int;

unsafe extern "C" {
    fn task_name_for_pid(
        caller: libc::mach_port_t,
        pid: libc::pid_t,
        name: *mut libc::mach_port_t,
    ) -> libc::kern_return_t;
    fn mach_port_deallocate(
        task: libc::mach_port_t,
        name: libc::mach_port_t,
    ) -> libc::kern_return_t;
}

#[link(name = "bsm")]
unsafe extern "C" {
    fn audit_token_to_pid(token: Token) -> libc::pid_t;
}

pub fn capture_identities() -> Identities {
    // A null buffer asks libproc how much PID storage to allocate.
    let capacity = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    if capacity <= 0 {
        return Identities::new();
    }
    let mut pids = vec![0i32; capacity as usize];
    let size = mem::size_of_val(pids.as_slice()) as libc::c_int;
    // The buffer has space for size bytes. libproc returns the count written.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter()
        .filter_map(|pid| process_identity(pid).map(|identity| (pid, identity)))
        .collect()
}

pub fn process_identity(pid: i32) -> Option<ProcessIdentity> {
    if pid <= 0 {
        return None;
    }
    let mut port = 0;
    // The returned task-name send right identifies a task even if its PID is reused.
    #[allow(deprecated)]
    let caller = unsafe { libc::mach_task_self() };
    let result = unsafe { task_name_for_pid(caller, pid, &mut port) };
    if result != libc::KERN_SUCCESS || port == 0 {
        return None;
    }

    let mut token = Token([0; 8]);
    let mut count = token.0.len() as libc::mach_msg_type_number_t;
    // TASK_AUDIT_TOKEN writes count Mach words. Release the send right regardless of status.
    let result = unsafe {
        let result = libc::task_info(
            port,
            TASK_AUDIT_TOKEN,
            token.0.as_mut_ptr().cast(),
            &mut count,
        );
        mach_port_deallocate(caller, port);
        result
    };
    if result != libc::KERN_SUCCESS || count as usize != token.0.len() {
        return None;
    }
    (unsafe { audit_token_to_pid(token) } == pid).then_some(ProcessIdentity::new(pid, token))
}

pub fn send_sigkill(identity: ProcessIdentity) -> io::Result<()> {
    static SENDER: OnceLock<Option<SignalWithToken>> = OnceLock::new();
    let send = SENDER
        .get_or_init(|| {
            // Older macOS versions lack this symbol. Keep the rest of Memo loadable.
            let symbol =
                unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr()) };
            if symbol.is_null() {
                None
            } else {
                // libproc.h declares this symbol with the SignalWithToken ABI.
                Some(unsafe { mem::transmute::<*mut libc::c_void, SignalWithToken>(symbol) })
            }
        })
        .ok_or_else(unsupported)?;
    // XNU validates the token and signals the resulting process reference.
    // libproc returns errno directly.
    let mut token = identity.token();
    let error = unsafe { send(&mut token, libc::SIGKILL) };
    if error == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error))
    }
}
