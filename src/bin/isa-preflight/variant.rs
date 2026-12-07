// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Freestanding variant initramfs entry point: check CPU features before any
//! ISA-dependent userspace executes, then hand off or diagnose and halt.

use core::ffi::{c_char, CStr};
use core::panic::PanicInfo;

use isa::cpuinfo::{self, Bits, Io, Missing, Model};

use crate::x86_64::{self as sys, Sys};
use crate::NEXT_INIT;

const REQUIRED_FLAGS: &str = isa::preflight_flags!();
/// A set sized at build time for exactly the required features.
type RequiredSet = Bits<{ feature_count(REQUIRED_FLAGS).div_ceil(64) }>;
const PROC_DIR: &CStr = isa::cstr!(isa::proc_dir!());
const PROC_CPUINFO: &CStr = isa::cstr!(isa::proc_dir!(), "/cpuinfo");

const fn feature_count(required: &str) -> usize {
    let bytes = required.as_bytes();
    let mut count = 1;
    let mut i = 0;

    while i < bytes.len() {
        count += (bytes[i] == b',') as usize;
        i += 1;
    }
    count
}

/// Write each of parts to stderr, giving up on a part at its first error.
fn write_all(parts: &[&[u8]]) {
    for &part in parts {
        let mut rest = part;

        while !rest.is_empty() {
            let written = sys::write(2, rest);

            if written <= 0 {
                break;
            }
            rest = &rest[written as usize..];
        }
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
    write_all(&[b"\nisa-preflight: ", message.as_bytes(), b"\nThe system will now halt.\n"]);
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
    match sys::mount_proc(PROC_DIR) {
        result if result == -sys::EBUSY => false,
        result if result < 0 => fail(concat!("could not mount ", isa::proc_dir!())),
        _ => true,
    }
}

fn report_missing(missing: &Missing) -> ! {
    // The name is for information only; an unreadable name is not worth
    // failing the boot over.
    let processor = Model::read(&Sys);
    let processor = processor.as_ref().map_or(&b""[..], Model::as_bytes);

    write_all(&[concat!(
        "\n\n",
        "============================================================\n",
        "ERROR: This installation requires ",
        isa::preflight_variant!(),
        ".\n",
    )
    .as_bytes()]);
    if processor.is_empty() {
        write_all(&[b"The processor lacks required features:\n  "]);
    } else {
        write_all(&[b"The processor ", processor, b" lacks required features:\n  "]);
    }
    write_all(&[missing.as_bytes(), concat!(
        "\n\n",
        "Boot cannot continue. Use an installation that supports this\n",
        "processor, or boot this installation on a processor that supports\n",
        isa::preflight_variant!(),
        ".\n",
        "The system will now halt.\n",
        "============================================================\n",
    )
    .as_bytes()]);
    halt()
}

/// Called from _start with the initial stack: argc, then argv and envp.
pub extern "C" fn preflight_main(stack: *const usize) -> ! {
    let argc = unsafe { *stack };
    let argv = unsafe { stack.add(1) } as *const *const c_char;
    let envp = unsafe { argv.add(argc + 1) };

    let mounted_proc = prepare_proc();

    let missing = cpuinfo::missing_features::<RequiredSet, _>(&Sys, REQUIRED_FLAGS.as_bytes())
        .unwrap_or_else(|error| fail(error.message()));
    if !missing.is_empty() {
        report_missing(&missing);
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
