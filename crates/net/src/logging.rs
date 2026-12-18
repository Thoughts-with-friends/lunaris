//! The only way this crate logs: `log`'s macros behind the `log` feature.
//!
//! Without the feature a call compiles to nothing. Its arguments are still type
//! checked, but never evaluated.

#![allow(unused_macros, unused_imports)]

macro_rules! define {
    ($d:tt $($name:ident => $level:ident as $alias:ident),*) => { $(
        macro_rules! $name {
            ($d($d arg:tt)*) => {{
                #[cfg(feature = "log")]
                ::log::$level!($d($d arg)*);
                #[cfg(not(feature = "log"))]
                if false {
                    let _ = ::core::format_args!($d($d arg)*);
                }
            }};
        }
        pub(crate) use $name as $alias;
    )* };
}
// `warn` is also a built-in attribute, so the macros need names of their own.
define!($
    log_debug => debug as debug,
    log_info => info as info,
    log_warn => warn as warn,
    log_error => error as error
);
