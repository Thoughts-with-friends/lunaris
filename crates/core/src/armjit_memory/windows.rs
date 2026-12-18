//! The Windows side of fast memory: the block is a pagefile-backed section,
//! the address spaces are `VirtualAlloc2` placeholders that views of it
//! replace, and a vectored exception handler catches the faults.

use std::{ffi::c_void, ptr, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{CloseHandle, EXCEPTION_ACCESS_VIOLATION, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::Debug::{
            AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
            EXCEPTION_POINTERS,
        },
        LibraryLoader::{GetProcAddress, LoadLibraryA},
        Memory::{
            CreateFileMappingW, MEM_EXTENDED_PARAMETER, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE,
            MEM_REPLACE_PLACEHOLDER, MEM_RESERVE, MEM_RESERVE_PLACEHOLDER,
            MEMORY_MAPPED_VIEW_ADDRESS, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            UnmapViewOfFileEx, VirtualFree, VirtualProtect,
        },
    },
};

use super::{ADDR_SPACE_SIZE, MEMORY_TOTAL_SIZE, VIRTMEM_AREA_SIZE, fault_handler};
use crate::logging::{debug, error};

/// `MEM_COALESCE_PLACEHOLDERS`, which `windows-sys` leaves out.
const MEM_COALESCE_PLACEHOLDERS: u32 = 0x1;

type VirtualAlloc2Type = unsafe extern "system" fn(
    process: HANDLE,
    base_address: *const c_void,
    size: usize,
    allocation_type: u32,
    page_protection: u32,
    extended_parameters: *mut MEM_EXTENDED_PARAMETER,
    parameter_count: u32,
) -> *mut c_void;
type MapViewOfFile3Type = unsafe extern "system" fn(
    file_mapping: HANDLE,
    process: HANDLE,
    base_address: *const c_void,
    offset: u64,
    view_size: usize,
    allocation_type: u32,
    page_protection: u32,
    extended_parameters: *mut MEM_EXTENDED_PARAMETER,
    parameter_count: u32,
) -> MEMORY_MAPPED_VIEW_ADDRESS;

struct Functions {
    virtual_alloc2: VirtualAlloc2Type,
    map_view_of_file3: MapViewOfFile3Type,
}

/// `RegisterFaultHandler`, once for the process: the handler, and the new
/// virtual memory functions, which older Windows lacks.
fn functions() -> Option<&'static Functions> {
    static FUNCTIONS: OnceLock<Option<Functions>> = OnceLock::new();
    FUNCTIONS
        .get_or_init(|| unsafe {
            AddVectoredExceptionHandler(1, Some(exception_handler));

            let kernel_base = LoadLibraryA(c"KernelBase.dll".as_ptr().cast());
            if kernel_base.is_null() {
                error!("Could not load KernelBase.dll, fast memory is disabled.");
                return None;
            }
            let virtual_alloc2 = GetProcAddress(kernel_base, c"VirtualAlloc2".as_ptr().cast());
            let map_view_of_file3 = GetProcAddress(kernel_base, c"MapViewOfFile3".as_ptr().cast());
            if let (Some(virtual_alloc2), Some(map_view_of_file3)) =
                (virtual_alloc2, map_view_of_file3)
            {
                Some(Functions {
                    virtual_alloc2: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        VirtualAlloc2Type,
                    >(virtual_alloc2),
                    map_view_of_file3: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        MapViewOfFile3Type,
                    >(map_view_of_file3),
                })
            } else {
                error!(
                    "Could not load new Windows virtual memory functions, fast memory is disabled."
                );
                None
            }
        })
        .as_ref()
}

/// `ARMJIT_Memory::ExceptionHandler`.
unsafe extern "system" fn exception_handler(exception_info: *mut EXCEPTION_POINTERS) -> i32 {
    let info = unsafe { &mut *exception_info };
    let record = unsafe { &*info.ExceptionRecord };
    if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
        return EXCEPTION_CONTINUE_SEARCH;
    }

    let context = unsafe { &mut *info.ContextRecord };
    let mut pc = context.Rip as usize;
    if fault_handler(record.ExceptionInformation[1], &mut pc) {
        context.Rip = pc as u64;
        return EXCEPTION_CONTINUE_EXECUTION;
    }

    debug!("it all returns to nothing");
    EXCEPTION_CONTINUE_SEARCH
}

/// `VirtmemPlaceholder`.
#[derive(Clone, Copy)]
struct Placeholder {
    start: usize,
    size: usize,
}

pub(super) struct Host {
    /// `MemoryFile`; `INVALID_HANDLE_VALUE` when the block is ordinary memory.
    memory_file: HANDLE,
    placeholders: Vec<Placeholder>,
}

impl Host {
    pub(super) fn create() -> (*mut u8, Self) {
        if let Some(functions) = functions() {
            unsafe {
                let memory_file = CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    MEMORY_TOTAL_SIZE,
                    ptr::null(),
                );

                let memory_base = (functions.virtual_alloc2)(
                    ptr::null_mut(),
                    ptr::null(),
                    VIRTMEM_AREA_SIZE as usize,
                    MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                    PAGE_NOACCESS,
                    ptr::null_mut(),
                    0,
                )
                .cast::<u8>();
                if !memory_file.is_null() && !memory_base.is_null() {
                    // split off placeholder and map base mapping
                    VirtualFree(
                        memory_base.cast(),
                        MEMORY_TOTAL_SIZE as usize,
                        MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
                    );
                    (functions.map_view_of_file3)(
                        memory_file,
                        ptr::null_mut(),
                        memory_base.cast(),
                        0,
                        MEMORY_TOTAL_SIZE as usize,
                        MEM_REPLACE_PLACEHOLDER,
                        PAGE_READWRITE,
                        ptr::null_mut(),
                        0,
                    );

                    let placeholders = vec![Placeholder {
                        start: (memory_base as usize).wrapping_add(MEMORY_TOTAL_SIZE as usize),
                        size: ADDR_SPACE_SIZE.wrapping_mul(2) as usize,
                    }];
                    return (memory_base, Self { memory_file, placeholders });
                }

                error!("Could not reserve the fast memory area, fast memory is disabled.");
                if !memory_file.is_null() {
                    CloseHandle(memory_file);
                }
                if !memory_base.is_null() {
                    VirtualFree(memory_base.cast(), 0, MEM_RELEASE);
                }
            }
        }

        // old Windows version
        let host = Self { memory_file: INVALID_HANDLE_VALUE, placeholders: Vec::new() };
        (super::ordinary_block(), host)
    }

    pub(super) fn has_address_spaces(&self) -> bool {
        self.memory_file != INVALID_HANDLE_VALUE
    }

    /// `MapIntoRange`'s host part.
    pub(super) fn map(&mut self, dst: *mut u8, offset: u32, size: u32) -> bool {
        let Some(functions) = functions() else {
            return false;
        };
        let dst_addr = dst as usize;
        let size = size as usize;
        let Some(index) = self.placeholders.iter().position(|it| {
            dst_addr >= it.start && dst_addr.wrapping_add(size) <= it.start.wrapping_add(it.size)
        }) else {
            debug!("no mapping at all found??? {dst:p} {size:x}");
            return false;
        };

        let split = self.placeholders[index];
        // we split this place holder so that we have a fitting place holder for the mapping
        if (dst_addr != split.start || size != split.size)
            && unsafe { VirtualFree(dst.cast(), size, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) } == 0
        {
            debug!("VirtualFree failed with {}", std::io::Error::last_os_error());
            return false;
        }

        self.placeholders.swap_remove(index);
        if dst_addr > split.start {
            let size = dst_addr.wrapping_sub(split.start);
            self.placeholders.push(Placeholder { start: split.start, size });
        }
        let split_end = split.start.wrapping_add(split.size);
        let dst_end = dst_addr.wrapping_add(size);
        if dst_end < split_end {
            self.placeholders
                .push(Placeholder { start: dst_end, size: split_end.wrapping_sub(dst_end) });
        }

        let view = unsafe {
            (functions.map_view_of_file3)(
                self.memory_file,
                ptr::null_mut(),
                dst.cast(),
                offset.into(),
                size,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                ptr::null_mut(),
                0,
            )
        };
        if view.Value.is_null() {
            debug!("MapViewOfFile3 failed with {}", std::io::Error::last_os_error());
            return false;
        }
        true
    }

    /// `UnmapFromRange`'s host part.
    pub(super) fn unmap(&mut self, dst: *mut u8, _offset: u32, size: u32) -> bool {
        let view = MEMORY_MAPPED_VIEW_ADDRESS { Value: dst.cast() };
        if unsafe { UnmapViewOfFileEx(view, MEM_PRESERVE_PLACEHOLDER) } == 0 {
            debug!("UnmapViewOfFileEx failed {}", std::io::Error::last_os_error());
            return false;
        }

        let dst_addr = dst as usize;
        let size = size as usize;
        let mut coalesce_start = dst_addr;
        let mut coalesce_size = size;

        let mut i = 0;
        while i < self.placeholders.len() {
            let it = self.placeholders[i];
            if it.start.wrapping_add(it.size) == dst_addr {
                coalesce_start = it.start;
                coalesce_size = coalesce_size.wrapping_add(it.size);
                self.placeholders.swap_remove(i);
            } else if it.start == dst_addr.wrapping_add(size) {
                coalesce_size = coalesce_size.wrapping_add(it.size);
                self.placeholders.swap_remove(i);
            } else {
                i = i.wrapping_add(1);
            }
        }

        if (coalesce_start != dst_addr || coalesce_size != size)
            && unsafe {
                VirtualFree(
                    coalesce_start as *mut c_void,
                    coalesce_size,
                    MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS,
                )
            } == 0
        {
            return false;
        }
        self.placeholders.push(Placeholder { start: coalesce_start, size: coalesce_size });

        true
    }

    pub(super) fn destroy(&mut self, memory_base: *mut u8) {
        if !self.has_address_spaces() {
            super::free_ordinary_block(memory_base);
            return;
        }
        unsafe {
            let view = MEMORY_MAPPED_VIEW_ADDRESS { Value: memory_base.cast() };
            let view_unmapped = UnmapViewOfFileEx(view, MEM_PRESERVE_PLACEHOLDER);
            debug_assert!(view_unmapped != 0);
            let view_coalesced = VirtualFree(
                memory_base.cast(),
                VIRTMEM_AREA_SIZE as usize,
                MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS,
            );
            debug_assert!(view_coalesced != 0);
            let free_everything = VirtualFree(memory_base.cast(), 0, MEM_RELEASE);
            debug_assert!(free_everything != 0);

            CloseHandle(self.memory_file);
        }
        self.memory_file = INVALID_HANDLE_VALUE;
    }
}

/// `SetCodeProtectionRange`'s host part: 0 no access, 1 read-only, 2
/// read-write.
pub(super) fn protect(dst: *mut u8, size: u32, protection: u8) {
    let win_protection = match protection {
        0 => PAGE_NOACCESS,
        1 => PAGE_READONLY,
        _ => PAGE_READWRITE,
    };
    let mut old_protection = 0;
    let success = unsafe {
        VirtualProtect(dst.cast(), size as usize, win_protection, &raw mut old_protection)
    };
    if success == 0 {
        debug!("VirtualProtect failed with {}", std::io::Error::last_os_error());
    }
    debug_assert!(success != 0);
}
