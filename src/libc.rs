// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! The C library functions used by the normal userspace executables, safe
//! wrappers for stdio streams, and an adapter to the negative-errno I/O
//! interface of the cpuinfo parser.
//!
//! These are declarations only. A binary that uses them links libc itself
//! with `#[link(name = "c")]`, so that the freestanding isa-preflight cannot
//! pick up libc by accident.

use core::ffi::{c_char, c_int, c_void, CStr};
use core::ptr;

use crate::cpuinfo::{FeatureSet, Io};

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
    pub fn calloc(count: usize, size: usize) -> *mut c_void;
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

/// A C stdio stream. Streams are closed explicitly, since the standard ones
/// must not be.
pub struct Stream(*mut FILE);

impl Stream {
    #[inline]
    pub fn stdout() -> Self {
        Stream(unsafe { stdout })
    }

    #[inline]
    pub fn stderr() -> Self {
        Stream(unsafe { stderr })
    }

    #[inline]
    fn new(file: *mut FILE) -> Option<Self> {
        if file.is_null() { None } else { Some(Stream(file)) }
    }

    /// Open a file for reading.
    #[inline]
    pub fn open(path: &CStr) -> Option<Self> {
        Self::new(unsafe { fopen(path.as_ptr(), c"r".as_ptr()) })
    }

    /// Run a shell command and read its output. Close it with pclose.
    #[inline]
    pub fn popen(command: &CStr) -> Option<Self> {
        Self::new(unsafe { popen(command.as_ptr(), c"r".as_ptr()) })
    }

    /// Write each of parts in turn. Errors are reported by has_error.
    #[inline]
    pub fn write(&self, parts: &[&[u8]]) {
        for part in parts {
            unsafe { fwrite(part.as_ptr().cast(), 1, part.len(), self.0) };
        }
    }

    /// Read a line of any length, including its newline, or return None at
    /// the end of the stream or on an error.
    #[inline]
    pub fn read_line<'a>(&self, buffer: &'a mut LineBuffer) -> Option<&'a [u8]> {
        let length = unsafe { getline(&mut buffer.line, &mut buffer.capacity, self.0) };
        let length = usize::try_from(length).ok()?;
        Some(unsafe { core::slice::from_raw_parts(buffer.line.cast(), length) })
    }

    /// Read a line, including its newline, into buffer, or return None at
    /// the end of the stream or on an error. A longer line is split.
    #[inline]
    pub fn read_line_into<'a>(&self, buffer: &'a mut [u8]) -> Option<&'a [u8]> {
        let size = c_int::try_from(buffer.len()).unwrap_or(c_int::MAX);
        if unsafe { fgets(buffer.as_mut_ptr().cast(), size, self.0) }.is_null() {
            return None;
        }
        CStr::from_bytes_until_nul(buffer).ok().map(CStr::to_bytes)
    }

    /// Flush output, and return true if no error has occurred on the stream.
    #[inline]
    pub fn flush(&self) -> bool {
        unsafe { fflush(self.0) == 0 && ferror(self.0) == 0 }
    }

    #[inline]
    pub fn has_error(&self) -> bool {
        unsafe { ferror(self.0) != 0 }
    }

    #[inline]
    pub fn close(self) {
        unsafe { fclose(self.0) };
    }

    /// Close a stream from popen, and return the command's wait status.
    #[inline]
    pub fn pclose(self) -> c_int {
        unsafe { pclose(self.0) }
    }
}

/// A buffer for Stream::read_line, which grows to fit each line.
pub struct LineBuffer {
    line: *mut c_char,
    capacity: usize,
}

impl LineBuffer {
    #[inline]
    pub const fn new() -> Self {
        LineBuffer { line: ptr::null_mut(), capacity: 0 }
    }
}

impl Default for LineBuffer {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LineBuffer {
    #[inline]
    fn drop(&mut self) {
        unsafe { free(self.line.cast()) };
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

/// A feature set sized to any number of requirements, allocated with calloc.
pub struct HeapBits {
    words: *mut u64,
    len: usize,
}

impl HeapBits {
    #[inline]
    fn words(&self) -> &[u64] {
        unsafe { core::slice::from_raw_parts(self.words, self.len) }
    }

    #[inline]
    fn words_mut(&mut self) -> &mut [u64] {
        unsafe { core::slice::from_raw_parts_mut(self.words, self.len) }
    }
}

impl FeatureSet for HeapBits {
    /// Abort if the memory cannot be allocated, as Rust's allocator does.
    #[inline]
    fn empty(count: usize) -> Option<Self> {
        let len = count.div_ceil(64).max(1);
        let words = unsafe { calloc(len, size_of::<u64>()) }.cast::<u64>();

        if words.is_null() {
            unsafe { abort() };
        }
        Some(HeapBits { words, len })
    }

    #[inline]
    fn clear(&mut self) {
        self.words_mut().fill(0);
    }

    #[inline]
    fn insert(&mut self, index: usize) {
        self.words_mut()[index / 64] |= 1 << (index % 64);
    }

    #[inline]
    fn contains(&self, index: usize) -> bool {
        self.words()[index / 64] & (1 << (index % 64)) != 0
    }

    #[inline]
    fn retain(&mut self, other: &Self) {
        for (word, other) in self.words_mut().iter_mut().zip(other.words()) {
            *word &= other;
        }
    }
}

impl Drop for HeapBits {
    #[inline]
    fn drop(&mut self) {
        unsafe { free(self.words.cast()) };
    }
}
