// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Non-variant initramfs entry point: chain-load the original init without
//! inspecting CPU features.

use core::ffi::{c_char, c_int};
use core::panic::PanicInfo;

use isa::libc;

use crate::NEXT_INIT;

#[link(name = "c")]
unsafe extern "C" {}

fn halt() -> ! {
    #[cfg(test_exit_on_halt)]
    unsafe {
        libc::exit(1)
    }
    #[cfg(not(test_exit_on_halt))]
    unsafe {
        if libc::getpid() == 1 {
            libc::reboot(libc::RB_HALT_SYSTEM);
        }
        loop {
            libc::pause();
        }
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    halt()
}

#[unsafe(no_mangle)]
extern "C" fn main(_argc: c_int, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    unsafe { libc::execve(NEXT_INIT.as_ptr(), argv, envp) };
    libc::write_all(
        2,
        concat!("\nisa-preflight: executing ", isa::next_init_path!(), " failed\nThe system will now halt.\n")
            .as_bytes(),
    );
    halt()
}
