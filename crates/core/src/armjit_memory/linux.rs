//! The Linux side of fast memory: the block is POSIX shared memory, the
//! address spaces are `PROT_NONE` reservations that `MAP_FIXED` views of it
//! replace, and a `SIGSEGV` handler catches the faults.

use std::{
    ffi::{CString, c_int, c_void},
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use super::{MEMORY_TOTAL_SIZE, VIRTMEM_AREA_SIZE, fault_handler};
use crate::logging::error;

/// `SEGV_MAPERR` and `SEGV_ACCERR` (`<asm-generic/siginfo.h>`), which `libc`
/// leaves out on Linux.
const SEGV_MAPERR: c_int = 1;
const SEGV_ACCERR: c_int = 2;

/// `OldSaSegv`: the handler before ours, which gets what ours does not take.
static OLD_SA_SEGV: OnceLock<libc::sigaction> = OnceLock::new();

/// `RegisterFaultHandler`, once for the process.
fn register_fault_handler() {
    OLD_SA_SEGV.get_or_init(|| unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = sigsegv_handler as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO;
        libc::sigemptyset(&raw mut sa.sa_mask);
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGSEGV, &raw const sa, &raw mut old);
        old
    });
}

/// `ARMJIT_Memory::SigsegvHandler`.
extern "C" fn sigsegv_handler(sig: c_int, info: *mut libc::siginfo_t, raw_context: *mut c_void) {
    if sig != libc::SIGSEGV && sig != libc::SIGBUS {
        // We are not interested in other signals - handle it as usual.
        return;
    }
    let info_ref = unsafe { &*info };
    if info_ref.si_code != SEGV_MAPERR && info_ref.si_code != SEGV_ACCERR {
        // Huh? Return.
        return;
    }

    let context = unsafe { &mut *raw_context.cast::<libc::ucontext_t>() };
    let rip = libc::REG_RIP as usize;
    let mut pc = context.uc_mcontext.gregs[rip] as usize;
    if fault_handler(unsafe { info_ref.si_addr() } as usize, &mut pc) {
        context.uc_mcontext.gregs[rip] = pc as libc::greg_t;
        return;
    }

    let Some(old_sa) = OLD_SA_SEGV.get() else {
        return;
    };
    unsafe {
        if old_sa.sa_flags & libc::SA_SIGINFO != 0 {
            let handler = std::mem::transmute::<
                usize,
                extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void),
            >(old_sa.sa_sigaction);
            handler(sig, info, raw_context);
            return;
        }
        if old_sa.sa_sigaction == libc::SIG_DFL {
            libc::signal(sig, libc::SIG_DFL);
            return;
        }
        if old_sa.sa_sigaction == libc::SIG_IGN {
            // Ignore signal
            return;
        }
        let handler = std::mem::transmute::<usize, extern "C" fn(c_int)>(old_sa.sa_sigaction);
        handler(sig);
    }
}

pub(super) struct Host {
    /// `MemoryFile`; -1 when the block is ordinary memory.
    memory_file: c_int,
}

impl Host {
    pub(super) fn create() -> (*mut u8, Self) {
        // `IsFastMemSupported`: only for the page size fast memory is made for
        if unsafe { libc::sysconf(libc::_SC_PAGESIZE) } != 0x1000 {
            return (super::ordinary_block(), Self { memory_file: -1 });
        }
        register_fault_handler();

        unsafe {
            let memory_base = libc::mmap(
                ptr::null_mut(),
                VIRTMEM_AREA_SIZE as usize,
                libc::PROT_NONE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            );
            if memory_base == libc::MAP_FAILED {
                let reason = std::io::Error::last_os_error();
                error!("Failed to reserve the fast memory area! ({reason})");
                return (super::ordinary_block(), Self { memory_file: -1 });
            }

            // melonDS names it after the process; each console of a process
            // needs a name of its own
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let name = CString::new(format!(
                "/melondsfastmem{}_{}",
                libc::getpid(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ))
            .unwrap_or_default();
            let memory_file =
                libc::shm_open(name.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600);
            if memory_file == -1 {
                let reason = std::io::Error::last_os_error();
                error!("Failed to open memory using shm_open! ({reason})");
            } else {
                libc::shm_unlink(name.as_ptr());
            }
            if memory_file == -1
                || libc::ftruncate(memory_file, MEMORY_TOTAL_SIZE.into()) < 0
                || libc::mmap(
                    memory_base,
                    MEMORY_TOTAL_SIZE as usize,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    memory_file,
                    0,
                ) == libc::MAP_FAILED
            {
                let reason = std::io::Error::last_os_error();
                error!("Failed to allocate memory using ftruncate! ({reason})");
                if memory_file != -1 {
                    libc::close(memory_file);
                }
                libc::munmap(memory_base, VIRTMEM_AREA_SIZE as usize);
                return (super::ordinary_block(), Self { memory_file: -1 });
            }

            (memory_base.cast(), Self { memory_file })
        }
    }

    pub(super) const fn has_address_spaces(&self) -> bool {
        self.memory_file >= 0
    }

    /// `MapIntoRange`'s host part.
    pub(super) fn map(&mut self, dst: *mut u8, offset: u32, size: u32) -> bool {
        unsafe {
            libc::mmap(
                dst.cast(),
                size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_FIXED,
                self.memory_file,
                offset.into(),
            ) != libc::MAP_FAILED
        }
    }

    /// `UnmapFromRange`'s host part.
    pub(super) fn unmap(&mut self, dst: *mut u8, _offset: u32, size: u32) -> bool {
        unsafe {
            libc::mmap(
                dst.cast(),
                size as usize,
                libc::PROT_NONE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_FIXED,
                -1,
                0,
            ) != libc::MAP_FAILED
        }
    }

    pub(super) fn destroy(&mut self, memory_base: *mut u8) {
        if !self.has_address_spaces() {
            super::free_ordinary_block(memory_base);
            return;
        }
        unsafe {
            libc::munmap(memory_base.cast(), VIRTMEM_AREA_SIZE as usize);
            libc::close(self.memory_file);
        }
        self.memory_file = -1;
    }
}

/// `SetCodeProtectionRange`'s host part: 0 no access, 1 read-only, 2
/// read-write.
pub(super) fn protect(dst: *mut u8, size: u32, protection: u8) {
    let posix_prot = match protection {
        0 => libc::PROT_NONE,
        1 => libc::PROT_READ,
        _ => libc::PROT_READ | libc::PROT_WRITE,
    };
    unsafe { libc::mprotect(dst.cast(), size as usize, posix_prot) };
}
