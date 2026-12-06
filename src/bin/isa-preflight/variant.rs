// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Freestanding variant initramfs entry point: check CPU features before any
//! ISA-dependent userspace executes, then hand off or diagnose and halt.

use core::ffi::{c_char, CStr};
use core::panic::PanicInfo;

use isa::cpuinfo::{self, Flags, Io, Missing, Model};

use crate::x86_64::{self as sys, Sys};
use crate::NEXT_INIT;

const REQUIRED_FLAGS: &str = isa::preflight_flags!();
const PROC_DIR: &CStr = isa::cstr!(isa::proc_dir!());
const PROC_CPUINFO: &CStr = isa::cstr!(isa::proc_dir!(), "/cpuinfo");

fn write_string(mut string: &[u8]) {
    while !string.is_empty() {
        let written = sys::write(2, string);

        if written <= 0 {
            return;
        }
        string = &string[written as usize..];
    }
}

fn halt() -> ! {
    #[cfg(test_exit_on_halt)]
    sys::exit(1);
    #[cfg(not(test_exit_on_halt))]
    {
        if sys::getpid() == 1 {
            sys::reboot(sys::LINUX_REBOOT_CMD_HALT);
        }
        // Stay alive if not running as init, or if reboot(2) fails.
        loop {
            sys::pause();
        }
    }
}

fn fail(message: &str) -> ! {
    write_string(b"\nisa-preflight: ");
    write_string(message.as_bytes());
    write_string(b"\nThe system will now halt.\n");
    halt()
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    fail("internal error")
}

/// Mount proc if it is not already available. Returns true if it was mounted here.
fn prepare_proc() -> bool {
    let fd = Sys.open_readonly(PROC_CPUINFO);

    if fd >= 0 {
        Sys.close(fd);
        return false;
    }
    if fd != -sys::ENOENT {
        fail(concat!("could not open ", isa::proc_dir!(), "/cpuinfo"));
    }

    let result = sys::mkdir(PROC_DIR, 0o755);
    if result < 0 && result != -sys::EEXIST {
        fail(concat!("could not create ", isa::proc_dir!()));
    }
    let result = sys::mount_proc(PROC_DIR);
    if result == -sys::EBUSY {
        return false;
    }
    if result < 0 {
        fail(concat!("could not mount ", isa::proc_dir!()));
    }
    true
}

fn report_missing(missing: &Missing) -> ! {
    // The name is for information only; an unreadable name is not worth
    // failing the boot over.
    let mut processor = Model::new();
    if cpuinfo::read_model(&Sys, &mut processor).is_err() {
        processor.clear();
    }

    write_string(concat!(
        "\n\n",
        "============================================================\n",
        "ERROR: This installation requires ",
        isa::preflight_variant!(),
        ".\n",
    ).as_bytes());
    if processor.is_empty() {
        write_string(b"The processor lacks required features:\n  ");
    } else {
        write_string(b"The processor ");
        write_string(processor.as_bytes());
        write_string(b" lacks required features:\n  ");
    }
    write_string(missing.as_bytes());
    write_string(concat!(
        "\n\n",
        "Boot cannot continue. Use an installation that supports this\n",
        "processor, or boot this installation on a processor that supports\n",
        isa::preflight_variant!(),
        ".\n",
        "The system will now halt.\n",
        "============================================================\n",
    ).as_bytes());
    halt()
}

/// Called from _start with the initial stack: argc, then argv and envp.
pub extern "C" fn preflight_main(stack: *const usize) -> ! {
    let argc = unsafe { *stack };
    let argv = unsafe { stack.add(1) } as *const *const c_char;
    let envp = unsafe { argv.add(argc + 1) };
    let mut flags = Flags::new();
    let mut missing = Missing::new();

    let mounted_proc = prepare_proc();

    if let Err(error) = cpuinfo::read_flags(&Sys, &mut flags) {
        fail(error.message());
    }
    match cpuinfo::missing_features(flags.as_bytes(), REQUIRED_FLAGS.as_bytes(), &mut missing) {
        Err(error) => fail(error.message()),
        Ok(0) => {}
        Ok(_) => report_missing(&missing),
    }

    // Hand off the same environment as the no-op build. Failing to unmount
    // leaves an extra proc mount, which is not worth halting the boot for.
    if mounted_proc {
        sys::umount(PROC_DIR);
    }

    unsafe { sys::execve(NEXT_INIT, argv, envp) };

    // execve only returns on failure.
    fail(concat!("the CPU check passed, but executing ", isa::next_init_path!(), " failed"))
}
