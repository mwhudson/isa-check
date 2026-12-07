// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Raw Linux x86-64 startup and syscall backend for the freestanding early-boot
//! checker. No libc or runtime library is needed before the CPU check completes.
// Test builds exit instead of halting, so do not use every syscall.
#![cfg_attr(test_exit_on_halt, allow(dead_code))]

use core::arch::{asm, global_asm};
use core::ffi::{c_char, CStr};

use isa::cpuinfo::Io;

use crate::variant::preflight_main;

global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    "xor ebp, ebp",
    "mov rdi, rsp",
    "and rsp, -16",
    "call {main}",
    // preflight_main must not return. Avoid a PID 1 exit if it ever does.
    "2:",
    "mov eax, {pause}",
    "syscall",
    "jmp 2b",
    ".size _start, .-_start",
    main = sym preflight_main,
    pause = const NR_PAUSE,
);

// Without libc, the compiler's calls to these need a definition.
global_asm!(
    ".globl memcpy",
    ".type memcpy, @function",
    "memcpy:",
    "mov rax, rdi",
    "mov rcx, rdx",
    "rep movsb",
    "ret",
    ".size memcpy, .-memcpy",
    ".globl memmove",
    ".type memmove, @function",
    "memmove:",
    "mov rax, rdi",
    "mov rcx, rdx",
    "cmp rdi, rsi",
    "jbe 2f",
    "lea rsi, [rsi + rdx - 1]",
    "lea rdi, [rdi + rdx - 1]",
    "std",
    "rep movsb",
    "cld",
    "ret",
    "2:",
    "rep movsb",
    "ret",
    ".size memmove, .-memmove",
    ".globl memset",
    ".type memset, @function",
    "memset:",
    "mov r8, rdi",
    "mov eax, esi",
    "mov rcx, rdx",
    "rep stosb",
    "mov rax, r8",
    "ret",
    ".size memset, .-memset",
    ".globl memcmp",
    ".globl bcmp",
    ".type memcmp, @function",
    ".type bcmp, @function",
    "memcmp:",
    "bcmp:",
    "xor eax, eax",
    "test rdx, rdx",
    "jz 3f",
    "2:",
    "movzx eax, byte ptr [rdi]",
    "movzx ecx, byte ptr [rsi]",
    "sub eax, ecx",
    "jnz 3f",
    "inc rdi",
    "inc rsi",
    "dec rdx",
    "jnz 2b",
    "3:",
    "ret",
    ".size memcmp, .-memcmp",
    ".size bcmp, .-bcmp",
);

const NR_READ: usize = 0;
const NR_WRITE: usize = 1;
const NR_CLOSE: usize = 3;
const NR_PAUSE: usize = 34;
const NR_GETPID: usize = 39;
const NR_EXECVE: usize = 59;
const NR_MKDIR: usize = 83;
const NR_MOUNT: usize = 165;
const NR_UMOUNT2: usize = 166;
const NR_REBOOT: usize = 169;
const NR_EXIT_GROUP: usize = 231;
const NR_OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const MS_NOSUID: usize = 2;
const MS_NODEV: usize = 4;
const MS_NOEXEC: usize = 8;
const LINUX_REBOOT_MAGIC1: usize = 0xfee1dead;
const LINUX_REBOOT_MAGIC2: usize = 672274793;
pub const LINUX_REBOOT_CMD_HALT: usize = 0xcdef0123;

pub const ENOENT: isize = 2;
pub const EBUSY: isize = 16;
pub const EEXIST: isize = 17;

unsafe fn syscall0(number: usize) -> isize {
    let result;

    unsafe { asm!("syscall", inlateout("rax") number as isize => result, lateout("rcx") _, lateout("r11") _, options(nostack)) };
    result
}

unsafe fn syscall1(number: usize, arg1: usize) -> isize {
    let result;

    unsafe {
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") arg1,
             lateout("rcx") _, lateout("r11") _, options(nostack))
    };
    result
}

unsafe fn syscall2(number: usize, arg1: usize, arg2: usize) -> isize {
    let result;

    unsafe {
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") arg1, in("rsi") arg2,
             lateout("rcx") _, lateout("r11") _, options(nostack))
    };
    result
}

unsafe fn syscall3(number: usize, arg1: usize, arg2: usize, arg3: usize) -> isize {
    let result;

    unsafe {
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") arg1, in("rsi") arg2, in("rdx") arg3,
             lateout("rcx") _, lateout("r11") _, options(nostack))
    };
    result
}

unsafe fn syscall4(number: usize, arg1: usize, arg2: usize, arg3: usize, arg4: usize) -> isize {
    let result;

    unsafe {
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") arg1, in("rsi") arg2, in("rdx") arg3,
             in("r10") arg4, lateout("rcx") _, lateout("r11") _, options(nostack))
    };
    result
}

unsafe fn syscall5(number: usize, arg1: usize, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> isize {
    let result;

    unsafe {
        asm!("syscall", inlateout("rax") number as isize => result, in("rdi") arg1, in("rsi") arg2, in("rdx") arg3,
             in("r10") arg4, in("r8") arg5, lateout("rcx") _, lateout("r11") _, options(nostack))
    };
    result
}

pub struct Sys;

impl Io for Sys {
    fn open_readonly(&self, path: &CStr) -> isize {
        unsafe { syscall4(NR_OPENAT, AT_FDCWD as usize, path.as_ptr() as usize, O_RDONLY, 0) }
    }

    fn read(&self, fd: isize, buffer: &mut [u8]) -> isize {
        unsafe { syscall3(NR_READ, fd as usize, buffer.as_mut_ptr() as usize, buffer.len()) }
    }

    fn close(&self, fd: isize) -> isize {
        unsafe { syscall1(NR_CLOSE, fd as usize) }
    }
}

pub fn write(fd: isize, buffer: &[u8]) -> isize {
    unsafe { syscall3(NR_WRITE, fd as usize, buffer.as_ptr() as usize, buffer.len()) }
}

pub fn mkdir(path: &CStr, mode: usize) -> isize {
    unsafe { syscall2(NR_MKDIR, path.as_ptr() as usize, mode) }
}

pub fn mount_proc(target: &CStr) -> isize {
    unsafe {
        syscall5(NR_MOUNT, c"proc".as_ptr() as usize, target.as_ptr() as usize, c"proc".as_ptr() as usize,
                 MS_NOSUID | MS_NODEV | MS_NOEXEC, 0)
    }
}

pub fn umount(target: &CStr) -> isize {
    unsafe { syscall2(NR_UMOUNT2, target.as_ptr() as usize, 0) }
}

/// # Safety
/// argv and envp must be NULL-terminated arrays of NUL-terminated strings.
pub unsafe fn execve(path: &CStr, argv: *const *const c_char, envp: *const *const c_char) -> isize {
    unsafe { syscall3(NR_EXECVE, path.as_ptr() as usize, argv as usize, envp as usize) }
}

pub fn getpid() -> isize {
    unsafe { syscall0(NR_GETPID) }
}

pub fn reboot(command: usize) -> isize {
    unsafe { syscall4(NR_REBOOT, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2, command, 0) }
}

pub fn pause() -> isize {
    unsafe { syscall0(NR_PAUSE) }
}

#[cfg_attr(not(test_exit_on_halt), allow(dead_code))]
pub fn exit(status: i32) -> ! {
    loop {
        unsafe { syscall1(NR_EXIT_GROUP, status as usize) };
    }
}
