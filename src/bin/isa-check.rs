// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Command-line frontend: read dpkg's variant table and list or probe variants
//! against the CPU features shared by all processors reported by the kernel.
#![no_std]
#![no_main]

use core::ffi::{c_char, c_int, CStr};
use core::panic::PanicInfo;
use core::ptr;

use isa::cpuinfo::{self, Flags, Missing};
use isa::libc::{self, Libc, FILE};

#[link(name = "c")]
unsafe extern "C" {}

const DEFAULT_TABLE: &CStr = c"/usr/share/dpkg/varianttable";
const USAGE: &[u8] = b"Usage: isa-check [--table PATH] [VARIANT]\n";

isa::no_unwind!();

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { libc::abort() }
}

fn put(file: *mut FILE, string: &[u8]) {
    unsafe { libc::fwrite(string.as_ptr().cast(), 1, string.len(), file) };
}

fn exit(status: c_int) -> ! {
    unsafe { libc::exit(status) }
}

fn fail(message: &str) -> ! {
    let stderr = unsafe { libc::stderr };

    put(stderr, b"isa-check: ");
    put(stderr, message.as_bytes());
    put(stderr, b"\n");
    exit(2);
}

/// Ask dpkg at runtime so variant selection follows the native userspace
/// architecture, including when the binary was cross-built.
fn read_architecture(architecture: &mut [u8; 64]) -> &[u8] {
    let file = unsafe { libc::popen(c"dpkg --print-architecture".as_ptr(), c"r".as_ptr()) };

    if file.is_null() {
        fail("could not determine the native architecture using dpkg");
    }
    let have_line =
        !unsafe { libc::fgets(architecture.as_mut_ptr().cast(), architecture.len() as c_int, file) }.is_null();
    let status = unsafe { libc::pclose(file) };
    let line = CStr::from_bytes_until_nul(architecture).map_or(&[][..], CStr::to_bytes);

    if !have_line || status != 0 || !line.contains(&b'\n') {
        fail("could not determine the native architecture using dpkg");
    }
    let end = line.iter().position(|&c| c == b'\r' || c == b'\n').unwrap();
    let architecture = &line[..end];
    if architecture.is_empty()
        || !architecture.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        fail("dpkg reported an invalid native architecture");
    }
    architecture
}

#[unsafe(no_mangle)]
extern "C" fn main(argc: c_int, argv: *const *const c_char) -> c_int {
    let stdout = unsafe { libc::stdout };
    let arguments = unsafe { core::slice::from_raw_parts(argv, argc as usize) };
    let mut table = DEFAULT_TABLE;
    let mut requested: Option<&[u8]> = None;
    let mut options = true;
    let mut i = 1;

    while i < arguments.len() {
        let argument = unsafe { CStr::from_ptr(arguments[i]) };
        let bytes = argument.to_bytes();

        i += 1;
        if options && (bytes == b"--help" || bytes == b"-h") {
            put(stdout, USAGE);
            return 0;
        }
        if options && bytes == b"--table" {
            if i == arguments.len() {
                fail("--table requires a path");
            }
            table = unsafe { CStr::from_ptr(arguments[i]) };
            i += 1;
            continue;
        }
        if options && bytes == b"--" {
            options = false;
            continue;
        }
        if (options && bytes.first() == Some(&b'-')) || requested.is_some() {
            put(unsafe { libc::stderr }, USAGE);
            exit(2);
        }
        requested = Some(bytes);
    }

    let file = unsafe { libc::fopen(table.as_ptr(), c"r".as_ptr()) };
    if file.is_null() {
        fail("could not open the variant table");
    }
    let mut architecture = [0; 64];
    let architecture = read_architecture(&mut architecture);

    let mut line: *mut c_char = ptr::null_mut();
    let mut line_capacity = 0;
    let mut flags = Flags::new();
    let mut have_flags = false;
    let mut found = false;
    let mut listed = 0;
    let mut status = 0;

    loop {
        let length = unsafe { libc::getline(&mut line, &mut line_capacity, file) };
        if length < 0 {
            break;
        }
        let row = unsafe { core::slice::from_raw_parts(line as *const u8, length as usize) };
        let mut fields = row.split(|c| b" \t\r\n".contains(c)).filter(|field| !field.is_empty());

        let Some(variant) = fields.next() else { continue };
        if variant[0] == b'#' {
            continue;
        }
        let (Some(arch), Some(required)) = (fields.next(), fields.next()) else {
            fail("malformed row in the variant table");
        };
        if arch != architecture || requested.is_some_and(|requested| requested != variant) {
            continue;
        }

        if !have_flags {
            if let Err(error) = cpuinfo::read_flags(&Libc, &mut flags) {
                fail(error.message());
            }
            have_flags = true;
        }

        found = true;
        let mut missing = Missing::new();
        match cpuinfo::missing_features(flags.as_bytes(), required, &mut missing) {
            Err(error) => fail(error.message()),
            Ok(0) => {}
            Ok(_) if requested.is_some() => {
                let stderr = unsafe { libc::stderr };

                put(stderr, variant);
                put(stderr, b" is not supported: ");
                put(stderr, missing.as_bytes());
                put(stderr, b"\n");
                status = 1;
                break;
            }
            Ok(_) => continue,
        }

        if requested.is_some() {
            break;
        }
        put(stdout, variant);
        put(stdout, b"\n");
        listed += 1;
    }
    if unsafe { libc::ferror(file) } != 0 {
        fail("could not read the variant table");
    }
    unsafe {
        libc::free(line.cast());
        libc::fclose(file);
    }

    if unsafe { libc::fflush(stdout) } != 0 || unsafe { libc::ferror(stdout) } != 0 {
        fail("could not write output");
    }
    if requested.is_some() && !found {
        fail("variant is not present in the table");
    }
    if requested.is_none() && listed == 0 {
        return 1;
    }
    status
}
