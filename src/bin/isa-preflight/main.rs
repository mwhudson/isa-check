// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Initramfs entry point. Variant builds check CPU features before any
//! ISA-dependent userspace executes; non-variant builds just chain-load.
#![no_std]
#![no_main]

use core::ffi::CStr;

#[cfg(not(preflight_variant))]
mod noop;
#[cfg(preflight_variant)]
mod variant;
#[cfg(preflight_variant)]
mod x86_64;

isa::no_unwind!();

const NEXT_INIT: &CStr = isa::cstr!(isa::next_init_path!());
