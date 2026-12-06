// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! The C library functions used by the normal userspace executables, and an
//! adapter from them to the negative-errno I/O interface of the cpuinfo parser.
//!
//! These are declarations only. A binary that uses them links libc itself
//! with `#[link(name = "c")]`, so that the freestanding isa-preflight cannot
//! pick up libc by accident.

use core::ffi::{c_char, c_int, c_void, CStr};

use crate::cpuinfo::Io;

#[repr(C)]
pub struct FILE {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub static stdout: *mut FILE;
    pub static stderr: *mut FILE;

    pub fn __errno_location() -> *mut c_int;
    pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    pub fn read(fd: c_int, buffer: *mut c_void, count: usize) -> isize;
    pub fn write(fd: c_int, buffer: *const c_void, count: usize) -> isize;
    pub fn close(fd: c_int) -> c_int;
    pub fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int;
    pub fn getpid() -> c_int;
    pub fn reboot(command: c_int) -> c_int;
    pub fn pause() -> c_int;
    pub fn exit(status: c_int) -> !;
    pub fn abort() -> !;
    pub fn free(pointer: *mut c_void);

    pub fn fopen(path: *const c_char, mode: *const c_char) -> *mut FILE;
    pub fn fclose(file: *mut FILE) -> c_int;
    pub fn popen(command: *const c_char, mode: *const c_char) -> *mut FILE;
    pub fn pclose(file: *mut FILE) -> c_int;
    pub fn getline(line: *mut *mut c_char, capacity: *mut usize, file: *mut FILE) -> isize;
    pub fn fgets(buffer: *mut c_char, size: c_int, file: *mut FILE) -> *mut c_char;
    pub fn fwrite(buffer: *const c_void, size: usize, count: usize, file: *mut FILE) -> usize;
    pub fn fflush(file: *mut FILE) -> c_int;
    pub fn ferror(file: *mut FILE) -> c_int;
}

pub const O_RDONLY: c_int = 0;
pub const RB_HALT_SYSTEM: c_int = 0xcdef0123_u32 as c_int;

#[inline]
fn result(value: isize) -> isize {
    if value < 0 { -(unsafe { *__errno_location() } as isize) } else { value }
}

/// Write all of buffer to fd, giving up on the first error.
#[inline]
pub fn write_all(fd: c_int, mut buffer: &[u8]) {
    while !buffer.is_empty() {
        let written = unsafe { write(fd, buffer.as_ptr().cast(), buffer.len()) };

        if written <= 0 {
            return;
        }
        buffer = &buffer[written as usize..];
    }
}

pub struct Libc;

impl Io for Libc {
    #[inline]
    fn open_readonly(&self, path: &CStr) -> isize {
        result(unsafe { open(path.as_ptr(), O_RDONLY) } as isize)
    }

    #[inline]
    fn read(&self, fd: isize, buffer: &mut [u8]) -> isize {
        result(unsafe { read(fd as c_int, buffer.as_mut_ptr().cast(), buffer.len()) })
    }

    #[inline]
    fn close(&self, fd: isize) -> isize {
        result(unsafe { close(fd as c_int) } as isize)
    }
}
