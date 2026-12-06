// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Command-line frontend: read dpkg's variant table and list or probe variants
//! against the CPU features shared by all processors reported by the kernel.
#![no_std]
#![no_main]

use core::ffi::{c_char, c_int, CStr};
use core::panic::PanicInfo;

use isa::cpuinfo::Flags;
use isa::libc::{self, LineBuffer, Libc, Stream};

#[link(name = "c")]
unsafe extern "C" {}

isa::no_unwind!();

const DEFAULT_TABLE: &CStr = c"/usr/share/dpkg/varianttable";
const USAGE: &[u8] = b"Usage: isa-check [--table PATH] [VARIANT]\n";

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { libc::abort() }
}

fn exit(status: c_int) -> ! {
    unsafe { libc::exit(status) }
}

fn fail(message: &str) -> ! {
    Stream::stderr().write(&[b"isa-check: ", message.as_bytes(), b"\n"]);
    exit(2);
}

fn usage_error() -> ! {
    Stream::stderr().write(&[USAGE]);
    exit(2);
}

struct Options<'a> {
    table: &'a CStr,
    /// The variant to probe, or None to list the compatible variants.
    requested: Option<&'a [u8]>,
}

impl<'a> Options<'a> {
    /// Parse the arguments after the program name. --help exits here.
    fn parse(mut arguments: impl Iterator<Item = &'a CStr>) -> Self {
        let mut options = Options { table: DEFAULT_TABLE, requested: None };
        let mut parse_options = true;

        while let Some(argument) = arguments.next() {
            match argument.to_bytes() {
                b"--help" | b"-h" if parse_options => {
                    Stream::stdout().write(&[USAGE]);
                    exit(0);
                }
                b"--table" if parse_options => {
                    options.table = arguments.next().unwrap_or_else(|| fail("--table requires a path"));
                }
                b"--" if parse_options => parse_options = false,
                [b'-', ..] if parse_options => usage_error(),
                _ if options.requested.is_some() => usage_error(),
                variant => options.requested = Some(variant),
            }
        }
        options
    }
}

/// A row of the variant table: "VARIANT ARCH FEATURE,FEATURE,...".
struct Row<'a> {
    variant: &'a [u8],
    arch: &'a [u8],
    required: &'a [u8],
}

impl<'a> Row<'a> {
    /// Parse a line of the table, returning None for a blank or comment line.
    fn parse(line: &'a [u8]) -> Option<Self> {
        let mut fields = line.split(|c| b" \t\r\n".contains(c)).filter(|field| !field.is_empty());
        let variant = fields.next().filter(|variant| variant[0] != b'#')?;

        match (fields.next(), fields.next()) {
            (Some(arch), Some(required)) => Some(Row { variant, arch, required }),
            _ => fail("malformed row in the variant table"),
        }
    }
}

/// Ask dpkg at runtime so variant selection follows the native userspace
/// architecture, including when the binary was cross-built.
fn read_architecture(buffer: &mut [u8; 64]) -> &[u8] {
    const FAILED: &str = "could not determine the native architecture using dpkg";
    let dpkg = Stream::popen(c"dpkg --print-architecture").unwrap_or_else(|| fail(FAILED));
    let line = dpkg.read_line_into(buffer);

    // Only a complete line is a valid answer.
    let architecture = match (line, dpkg.pclose()) {
        (Some(line), 0) => line.strip_suffix(b"\n").unwrap_or_else(|| fail(FAILED)),
        _ => fail(FAILED),
    };
    let architecture = architecture.split(|&c| c == b'\r').next().unwrap();
    let valid = |&c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
    if architecture.is_empty() || !architecture.iter().all(valid) {
        fail("dpkg reported an invalid native architecture");
    }
    architecture
}

#[unsafe(no_mangle)]
extern "C" fn main(argc: c_int, argv: *const *const c_char) -> c_int {
    let arguments = unsafe { core::slice::from_raw_parts(argv, argc as usize) };
    let options = Options::parse(arguments.iter().skip(1).map(|&argument| unsafe { CStr::from_ptr(argument) }));
    let stdout = Stream::stdout();

    let table = Stream::open(options.table).unwrap_or_else(|| fail("could not open the variant table"));
    let mut architecture = [0; 64];
    let architecture = read_architecture(&mut architecture);

    let mut line = LineBuffer::new();
    // Only read cpuinfo once the table has a row to check.
    let mut flags: Option<Flags> = None;
    let mut found = false;
    let mut listed = 0;
    let mut status = 0;

    while let Some(line) = table.read_line(&mut line) {
        let Some(row) = Row::parse(line) else { continue };
        if row.arch != architecture || options.requested.is_some_and(|requested| requested != row.variant) {
            continue;
        }
        found = true;

        let flags = match &flags {
            Some(flags) => flags,
            None => flags.insert(Flags::read(&Libc).unwrap_or_else(|error| fail(error.message()))),
        };
        let missing = flags.missing(row.required).unwrap_or_else(|error| fail(error.message()));

        match options.requested {
            Some(_) if missing.is_empty() => break,
            Some(_) => {
                Stream::stderr().write(&[row.variant, b" is not supported: ", missing.as_bytes(), b"\n"]);
                status = 1;
                break;
            }
            None if missing.is_empty() => {
                stdout.write(&[row.variant, b"\n"]);
                listed += 1;
            }
            None => {}
        }
    }
    if table.has_error() {
        fail("could not read the variant table");
    }
    table.close();

    if !stdout.flush() {
        fail("could not write output");
    }
    match options.requested {
        Some(_) if !found => fail("variant is not present in the table"),
        None if listed == 0 => 1,
        _ => status,
    }
}
