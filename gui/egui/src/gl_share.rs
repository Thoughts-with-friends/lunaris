//! An OpenGL context for the first console's own thread, sharing eframe's.
//!
//! melonDS's EmuThread draws the OpenGL renderers in a context of its own that
//! shares objects with the screen panel's, so the frame is rendered off the UI
//! thread and the panel samples the very texture it was rendered into. This is
//! that context.
//!
//! ```text
//!  UI thread (eframe's context current)        console thread
//!  ────────────────────────────────────        ──────────────────────────
//!  GlShare::capture   its DC, its context,
//!                     how to make another
//!  GlShare::context ──── ThreadContext ──────→ make_current → glow, gl_load
//!                                              renders into shared textures
//!  paints those textures                       drop → release, delete
//! ```
//!
//! Textures and sync objects are shared between the two; framebuffers and
//! vertex arrays are not, which is why every core call that touches OpenGL
//! runs on the console's thread once it has this context (see
//! `app/console.rs`).
//!
//! Windows (WGL) only for now: elsewhere [`GlShare::capture`] says no and the
//! OpenGL renderers keep running frames on the UI thread.

use std::sync::Arc;

use eframe::glow;
#[cfg(not(windows))]
pub(crate) use other::{GlShare, ThreadContext};
#[cfg(windows)]
pub(crate) use wgl::{GlShare, ThreadContext};

#[cfg(windows)]
mod wgl {
    use std::ffi::{CStr, c_void};

    use windows_sys::Win32::{
        Graphics::{
            Gdi::HDC,
            OpenGL::{
                HGLRC, wglDeleteContext, wglGetCurrentContext, wglGetCurrentDC, wglGetProcAddress,
                wglMakeCurrent,
            },
        },
        System::LibraryLoader::{GetModuleHandleA, GetProcAddress},
    };

    use super::*;

    /// `wglCreateContextAttribsARB`.
    type CreateContextAttribs =
        unsafe extern "system" fn(hdc: HDC, share: HGLRC, attribs: *const i32) -> HGLRC;

    const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
    const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
    const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
    /// `GL_CONTEXT_PROFILE_MASK`, the same value on the GL side.
    const GL_CONTEXT_PROFILE_MASK: u32 = 0x9126;

    /// What it takes to make contexts sharing eframe's: read on the UI
    /// thread while eframe's context is current there.
    pub(crate) struct GlShare {
        hdc: HDC,
        share: HGLRC,
        create: CreateContextAttribs,
        /// The UI context's version and profile, so the new one matches it.
        attribs: [i32; 7],
    }

    impl GlShare {
        /// Read eframe's context, which has to be current on this thread.
        pub(crate) fn capture(gl: &glow::Context) -> Option<Self> {
            use glow::HasContext as _;
            // SAFETY: plain WGL queries; a context is current on this thread.
            let (hdc, share, proc) = unsafe {
                (
                    wglGetCurrentDC(),
                    wglGetCurrentContext(),
                    wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr().cast()),
                )
            };
            if hdc.is_null() || share.is_null() {
                return None;
            }
            // SAFETY: `wglCreateContextAttribsARB` has exactly this signature.
            let create = unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateContextAttribs>(
                    proc?,
                )
            };
            let version = gl.version();
            // SAFETY: a query of the current context.
            let profile = unsafe { gl.get_parameter_i32(GL_CONTEXT_PROFILE_MASK) };
            let major = i32::try_from(version.major).ok()?;
            let minor = i32::try_from(version.minor).ok()?;
            let attribs = [
                WGL_CONTEXT_MAJOR_VERSION_ARB,
                major,
                WGL_CONTEXT_MINOR_VERSION_ARB,
                minor,
                if profile == 0 { 0 } else { WGL_CONTEXT_PROFILE_MASK_ARB },
                profile,
                0,
            ];
            Some(Self { hdc, share, create, attribs })
        }

        /// A new context sharing eframe's, for another thread to make
        /// current. Made here, on the UI thread, where eframe's context is.
        pub(crate) fn context(&self) -> Option<ThreadContext> {
            // SAFETY: the DC and share context are eframe's, alive for the
            // app's lifetime; the attribute list is zero-terminated.
            let hglrc = unsafe { (self.create)(self.hdc, self.share, self.attribs.as_ptr()) };
            if hglrc.is_null() {
                log::warn!("could not make a GL context for the console's thread");
                return None;
            }
            Some(ThreadContext { hdc: self.hdc, hglrc, current: false })
        }
    }

    /// A context sharing eframe's, owned by the thread that makes it current.
    pub(crate) struct ThreadContext {
        hdc: HDC,
        hglrc: HGLRC,
        current: bool,
    }

    // SAFETY: handles only; the context is made current on one thread at a
    // time, the one that owns this.
    unsafe impl Send for ThreadContext {}

    impl ThreadContext {
        /// Make it current on this thread and load its functions.
        pub(crate) fn make_current(&mut self) -> Option<Arc<glow::Context>> {
            // SAFETY: a context this thread owns, on the DC it was made for.
            if unsafe { wglMakeCurrent(self.hdc, self.hglrc) } == 0 {
                log::warn!("could not make the console thread's GL context current");
                return None;
            }
            self.current = true;
            // SAFETY: the context is current; the loader returns null for an
            // entry point it does not have.
            let gl = unsafe { glow::Context::from_loader_function_cstr(load) };
            Some(Arc::new(gl))
        }
    }

    impl Drop for ThreadContext {
        fn drop(&mut self) {
            // SAFETY: released on the thread it is current on, then deleted.
            unsafe {
                if self.current {
                    wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
                }
                wglDeleteContext(self.hglrc);
            }
        }
    }

    /// An entry point: from the driver for anything past OpenGL 1.1, from
    /// `opengl32.dll` itself for 1.1, which `wglGetProcAddress` does not give.
    fn load(name: &CStr) -> *const c_void {
        // SAFETY: lookups by a NUL-terminated name.
        unsafe {
            let proc = wglGetProcAddress(name.as_ptr().cast());
            let address = proc.map_or(0, |proc| proc as usize);
            // Some drivers answer "not mine" with 1, 2, 3 or -1, not null.
            if !matches!(address, 0..=3 | usize::MAX) {
                return address as *const c_void;
            }
            let module = GetModuleHandleA(c"opengl32.dll".as_ptr().cast());
            if module.is_null() {
                return std::ptr::null();
            }
            GetProcAddress(module, name.as_ptr().cast())
                .map_or(std::ptr::null(), |proc| proc as *const c_void)
        }
    }
}

#[cfg(not(windows))]
mod other {
    use super::*;

    /// No shared contexts off Windows yet.
    pub(crate) struct GlShare;

    impl GlShare {
        pub(crate) const fn capture(_gl: &glow::Context) -> Option<Self> {
            None
        }

        pub(crate) const fn context(&self) -> Option<ThreadContext> {
            None
        }
    }

    pub(crate) struct ThreadContext;

    impl ThreadContext {
        pub(crate) const fn make_current(&mut self) -> Option<Arc<glow::Context>> {
            None
        }
    }
}
