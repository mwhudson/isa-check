// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Shared, libc-independent parsing of cpuinfo and required feature lists.
//! The CLI and early-boot checker supply their own I/O backends.
#![no_std]

// Build-time settings from build.rs, as macros expanding to string literals so
// that they can be used with concat!: cpuinfo_path!(), next_init_path!(),
// proc_dir!(), and for variant builds preflight_variant!() and
// preflight_flags!().
include!(concat!(env!("OUT_DIR"), "/config.rs"));

/// A NUL-terminated string literal, as a `&'static CStr`.
#[macro_export]
macro_rules! cstr {
    ($($string:expr),+) => {
        match ::core::ffi::CStr::from_bytes_with_nul(concat!($($string),+, "\0").as_bytes()) {
            Ok(string) => string,
            Err(_) => panic!("string contains NUL"),
        }
    };
}

/// Define the unwinding personality routine. Nothing unwinds, but unoptimised
/// builds still refer to it from the prebuilt libcore. Each binary needs its
/// own definition, since the reference follows this crate in the link.
#[macro_export]
macro_rules! no_unwind {
    () => {
        #[unsafe(no_mangle)]
        extern "C" fn rust_eh_personality() {}
    };
}

pub mod buf;
pub mod cpuinfo;
pub mod libc;
